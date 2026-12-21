use aurtrack_core::{
    AutomationLaneId, AutomationPointId, BusId, DEFAULT_BLOCK_SIZE, Frame, Gain, GroupId, Latency,
    NodeId, StereoSliceMut, Tick,
};
use aurtrack_doc::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, Bus, BusSend, DeviceSlot,
    MixerChannel, Project, master_bus_id,
};
use aurtrack_graph::PRESET_FX_GAIN;

use super::{
    TestLatencyPluginFactory, TestResult, assert_close, make_audio_track, register_stereo_asset,
    render_frames,
};
use crate::{
    LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair, render_offline,
};

#[test]
fn master_devices_dsp_is_bit_exact_and_preserves_state_on_swap() -> TestResult {
    let master_gain_id = NodeId::new("nde-master-gain")?;
    let master_delay_id = NodeId::new("nde-master-delay")?;

    let build_project =
        |gain_val: f64| -> Result<(Project, LoadedMediaBank), Box<dyn std::error::Error>> {
            let mut project = Project::new("master-dsp-test");
            let mut media = LoadedMediaBank::new(project.sample_rate);
            // 第 0 帧 0.8 脉冲，随后每帧持续 0.4 直流，便于同时检验延迟尾音与实时增益变化。
            let mut wave = vec![0.4_f32; 6144];
            wave[0] = 0.8;
            let asset =
                register_stereo_asset(&mut project, &mut media, "ast-m", wave.clone(), wave)?;
            let track = make_audio_track("trk-m", "clp-m", asset, Tick::ZERO, Tick(960))?;
            project = project
                .with_track(track)
                .with_master_device(
                    DeviceSlot::node_group(master_gain_id.clone(), GroupId::new(PRESET_FX_GAIN)?)
                        .with_node_param("gain", gain_val),
                )
                .with_master_device(DeviceSlot::clap_plugin(
                    master_delay_id.clone(),
                    "test.delay.6",
                    "virtual://master-delay6",
                    "MasterDelay6",
                ));
            Ok((project, media))
        };

    // 1. 验证主总线设备链实时与离线渲染逐位一致（含 6 帧主总线延迟）。
    let (proj_v1, media) = build_project(0.5)?;
    let session = PreparedSession::compile(&proj_v1, &media, &TestLatencyPluginFactory)?;
    assert_eq!(session.total_pdc_latency(), Latency(6));

    let total_frames = 256;
    let (mut ctrl, mut renderer) = create_engine_pair(session, proj_v1.sample_rate);
    ctrl.play()?;
    let (rt_l, rt_r) = render_frames(&mut renderer, total_frames);

    let offline = render_offline(
        &proj_v1,
        &media,
        &TestLatencyPluginFactory,
        Frame::ZERO,
        total_frames as u64,
    )?;
    for idx in 0..total_frames {
        assert_eq!(rt_l[idx].to_bits(), offline.left[idx].to_bits());
        assert_eq!(rt_r[idx].to_bits(), offline.right[idx].to_bits());
    }
    for &sample in &rt_l[..6] {
        assert_close(sample, 0.0, 1e-6, "主总线延迟前导零帧");
    }
    assert_close(rt_l[6], 0.4, 1e-5, "主总线 0.5x 增益 + 6 帧延迟后首脉冲");
    assert_close(rt_l[7], 0.2, 1e-5, "主总线 0.5x 增益后直流稳态");

    // 2. 验证 SetDeviceParam 实时控制主总线设备与 SwapSession 保活主总线延迟线状态（不断音）。
    let session_live = PreparedSession::compile(&proj_v1, &media, &TestLatencyPluginFactory)?;
    let gain_param = session_live
        .device_parameters(&master_gain_id)
        .and_then(|list| list.iter().find(|p| p.key == "gain"))
        .map_or(0, |p| p.id);
    let (mut ctrl_live, mut rend_live) = create_engine_pair(session_live, proj_v1.sample_rate);
    ctrl_live.play()?;
    let _ = render_frames(&mut rend_live, 64);

    // 实时手势将主总线增益改为 0.25（0.4 * 0.25 = 0.10）；等待节点组 5 ms 指数平滑器充分收敛。
    ctrl_live.set_device_param(&master_gain_id, gain_param, 0.25)?;
    let (gest_l, _) = render_frames(&mut rend_live, 2048);
    assert_close(gest_l[2047], 0.1, 1e-3, "主总线设备实时手势调参");

    // 热替换会话（将增益改为 0.75），由于 6 帧延迟线应被迁移保活，替换后的第 0 帧不得掉零！
    let (proj_v2, _) = build_project(0.75)?;
    let session_v2 = PreparedSession::compile(&proj_v2, &media, &TestLatencyPluginFactory)?;
    ctrl_live.swap_session(session_v2)?;
    let (after_l, _) = render_frames(&mut rend_live, 2048);
    assert_close(
        after_l[0],
        0.1,
        1e-3,
        "SwapSession 保活主总线延迟线首帧不得归零",
    );
    assert_close(
        after_l[2047],
        0.3,
        1e-3,
        "SwapSession 后新主总线增益 0.75 生效",
    );
    assert_eq!(ctrl_live.drain_retired(), 1);
    Ok(())
}

#[test]
fn multi_hop_bus_submix_sends_and_bus_send_gain_automation() -> TestResult {
    let mut project = Project::new("bus-submix-send-auto");
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let asset = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-dc",
        vec![0.8; 2048],
        vec![0.8; 2048],
    )?;

    let parent_id = BusId::new("bus-parent")?;
    let sub_id = BusId::new("bus-sub")?;
    let aux_id = BusId::new("bus-aux")?;

    // 刻意逆序声明总线：下游 parent、aux 在前，上游 sub 在后，验证拓扑排序生效。
    let parent_bus = Bus::new(parent_id.clone(), "Parent")
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)));
    let aux_bus = Bus::new(aux_id.clone(), "Aux");
    let sub_bus = Bus::new(sub_id.clone(), "Sub")
        .with_output_bus(parent_id)
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)))
        // 推子后发送至 Aux，静态增益 0.25，后半段由自动化阶跃至 1.0。
        .with_send(BusSend::new(aux_id.clone(), Gain::new(0.25)).with_pre_fader(false));

    let track = make_audio_track("trk-1", "clp-1", asset, Tick::ZERO, Tick(960))?
        .with_output_bus(sub_id.clone());

    let send_auto = AutomationLane::new(
        AutomationLaneId::new("aml-bus-send")?,
        AutomationTarget::BusSendGain {
            bus_id: sub_id,
            target_bus_id: aux_id,
        },
    )
    .with_points(vec![
        AutomationPoint::new(AutomationPointId::new("amp-1")?, Tick::ZERO, 0.25)
            .with_curve(AutomationCurve::Step),
        // 120 BPM / 48 kHz 下 1 Tick = 25 帧，Tick(4) = 100 帧。
        AutomationPoint::new(AutomationPointId::new("amp-2")?, Tick(4), 1.0)
            .with_curve(AutomationCurve::Step),
    ]);

    project = project
        .with_bus(parent_bus)
        .with_bus(aux_bus)
        .with_bus(sub_bus)
        .with_track(track)
        .with_automation_lane(send_auto);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let (left, right) = render_frames(&mut renderer, 192);
    // Sub 后推子 = 0.8 * 0.5 = 0.4
    // Parent 路径 = 0.4 * 0.5 = 0.2
    // frame < 100：Aux 路径 = 0.4 * 0.25 = 0.1 -> 合计 0.3
    // frame >= 100：Aux 路径 = 0.4 * 1.0 = 0.4 -> 合计 0.6
    assert_close(left[0], 0.3, 1e-5, "阶跃前多跳总线与发送输出 L");
    assert_close(right[99], 0.3, 1e-5, "阶跃边界前一帧 R");
    assert_close(left[100], 0.6, 1e-5, "阶跃后 BusSendGain 自动化输出 L");
    assert_close(right[150], 0.6, 1e-5, "阶跃后 BusSendGain 自动化输出 R");
    Ok(())
}

#[test]
fn multi_hop_bus_pdc_aligns_all_paths_and_master_devices() -> TestResult {
    let mut project = Project::new("multi-hop-pdc");
    let mut media = LoadedMediaBank::new(project.sample_rate);

    let mut imp_a = vec![0.0_f32; 128];
    imp_a[0] = 0.2;
    let mut imp_b = vec![0.0_f32; 128];
    imp_b[0] = 0.15;
    let mut imp_c = vec![0.0_f32; 128];
    imp_c[0] = 0.25;

    let ast_a = register_stereo_asset(&mut project, &mut media, "ast-pa", imp_a.clone(), imp_a)?;
    let ast_b = register_stereo_asset(&mut project, &mut media, "ast-pb", imp_b.clone(), imp_b)?;
    let ast_c = register_stereo_asset(&mut project, &mut media, "ast-pc", imp_c.clone(), imp_c)?;

    let bus1_id = BusId::new("bus-1")?;
    let bus2_id = BusId::new("bus-2")?;

    // DAG：
    // - Track A (2) -> Bus 1 (3) -> Bus 2 (5) -> Master  （总 10）
    // - Bus 1 推子前发送 (0.5x) -> Master                （须补 5 帧，在 10 帧同相到达 Master）
    // - Track C (1) -> Bus 2 (5) -> Master               （须补 4 帧，在 5 帧同相到达 Bus 2，10 帧到达 Master）
    // - Track B (0) -> Master                            （须补 10 帧，在 10 帧到达 Master）
    // - Master device (4)                                （总延迟 = 10 + 4 = 14 帧）
    // 合计第 14 帧脉冲 = 0.2 (A->B1->B2) + 0.1 (A->B1->Send->M) + 0.25 (C->B2) + 0.15 (B->M) = 0.70。
    let bus2 = Bus::new(bus2_id.clone(), "Bus2").with_device(DeviceSlot::clap_plugin(
        NodeId::new("nde-b2-5")?,
        "test.delay.5",
        "virtual://b2",
        "B2Delay5",
    ));
    let bus1 = Bus::new(bus1_id.clone(), "Bus1")
        .with_output_bus(bus2_id.clone())
        .with_send(BusSend::new(master_bus_id(), Gain::new(0.5)).with_pre_fader(true))
        .with_device(DeviceSlot::clap_plugin(
            NodeId::new("nde-b1-3")?,
            "test.delay.3",
            "virtual://b1",
            "B1Delay3",
        ));

    let trk_a = make_audio_track("trk-a", "clp-a", ast_a, Tick::ZERO, Tick(960))?
        .with_output_bus(bus1_id)
        .with_device(DeviceSlot::clap_plugin(
            NodeId::new("nde-ta-2")?,
            "test.delay.2",
            "virtual://ta",
            "TADelay2",
        ));
    let trk_c = make_audio_track("trk-c", "clp-c", ast_c, Tick::ZERO, Tick(960))?
        .with_output_bus(bus2_id)
        .with_device(DeviceSlot::clap_plugin(
            NodeId::new("nde-tc-1")?,
            "test.delay.1",
            "virtual://tc",
            "TCDelay1",
        ));
    let trk_b = make_audio_track("trk-b", "clp-b", ast_b, Tick::ZERO, Tick(960))?;

    // 逆序加入 bus2 与 bus1 验证拓扑排序后 PDC 依然精确对齐。
    project = project
        .with_bus(bus2)
        .with_bus(bus1)
        .with_track(trk_a)
        .with_track(trk_c)
        .with_track(trk_b)
        .with_master_device(DeviceSlot::clap_plugin(
            NodeId::new("nde-m-4")?,
            "test.delay.4",
            "virtual://m4",
            "MasterDelay4",
        ));

    let session = PreparedSession::compile(&project, &media, &TestLatencyPluginFactory)?;
    assert_eq!(session.total_pdc_latency(), Latency(14));

    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;
    let (left, right) = render_frames(&mut renderer, 64);

    for idx in 0..64 {
        let expected = if idx == 14 { 0.7 } else { 0.0 };
        assert_close(
            left[idx],
            expected,
            1e-5,
            "多跳 DAG + 主总线设备 PDC 对齐 L",
        );
        assert_close(
            right[idx],
            expected,
            1e-5,
            "多跳 DAG + 主总线设备 PDC 对齐 R",
        );
    }
    Ok(())
}

#[test]
fn telemetry_bus_peaks_align_with_project_buses_order_despite_toposort() -> TestResult {
    let mut project = Project::new("bus-telemetry-order");
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let asset = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-tel",
        vec![0.8; 256],
        vec![0.4; 256],
    )?;

    let parent_id = BusId::new("bus-parent")?;
    let sub_id = BusId::new("bus-sub")?;

    // 工程中索引 0 为下游 parent（增益 0.5），索引 1 为上游 sub（增益 0.25，输出至 parent）。
    // 拓扑排序后执行顺序为 [sub, parent]，但遥测 bus_peaks 必须保持 [parent, sub] 对应索引 [0, 1]。
    let parent_bus = Bus::new(parent_id.clone(), "Parent")
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)));
    let sub_bus = Bus::new(sub_id.clone(), "Sub")
        .with_output_bus(parent_id)
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.25)));
    let track = make_audio_track("trk-tel", "clp-tel", asset, Tick::ZERO, Tick(960))?
        .with_output_bus(sub_id);

    project = project
        .with_bus(parent_bus)
        .with_bus(sub_bus)
        .with_track(track);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    assert_eq!(session.bus_count(), 2);
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let mut out_l = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut out_r = [0.0_f32; DEFAULT_BLOCK_SIZE];
    renderer.process_block(StereoSliceMut::new(&mut out_l, &mut out_r)?);

    let telemetry = ctrl.poll_telemetry().ok_or("应产出遥测帧")?;
    assert_eq!(telemetry.bus_count, 2);

    // 索引 0 = Parent：输入 (0.2, 0.1)，经 0.5 增益 -> 峰值 (0.1, 0.05)。
    let parent_peak = telemetry.bus_peak(0).ok_or("缺少索引 0 总线峰值")?;
    assert_close(parent_peak.0, 0.1, 1e-5, "Parent 总线 L 峰值");
    assert_close(parent_peak.1, 0.05, 1e-5, "Parent 总线 R 峰值");

    // 索引 1 = Sub：输入 (0.8, 0.4)，经 0.25 增益 -> 峰值 (0.2, 0.1)。
    let sub_peak = telemetry.bus_peak(1).ok_or("缺少索引 1 总线峰值")?;
    assert_close(sub_peak.0, 0.2, 1e-5, "Sub 总线 L 峰值");
    assert_close(sub_peak.1, 0.1, 1e-5, "Sub 总线 R 峰值");

    assert!(telemetry.bus_peak(2).is_none());
    Ok(())
}

#[test]
fn master_device_param_automation_drives_master_fx() -> TestResult {
    let mut project = Project::new("master-dev-auto");
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let asset = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-ma",
        vec![0.5; 6144],
        vec![0.5; 6144],
    )?;

    let master_gain_id = NodeId::new("nde-master-auto-gain")?;
    let track = make_audio_track("trk-ma", "clp-ma", asset, Tick::ZERO, Tick(960))?;
    let lane = AutomationLane::new(
        AutomationLaneId::new("aml-master-dev")?,
        AutomationTarget::DeviceParam {
            device_id: master_gain_id.clone(),
            param_key: "gain".to_owned(),
        },
    )
    .with_points(vec![
        AutomationPoint::new(AutomationPointId::new("amp-ma1")?, Tick::ZERO, 0.2)
            .with_curve(AutomationCurve::Step),
        // Tick(96) = 2400 帧，留足节点组 5 ms 指数平滑收敛时间。
        AutomationPoint::new(AutomationPointId::new("amp-ma2")?, Tick(96), 1.0)
            .with_curve(AutomationCurve::Step),
    ]);

    project = project
        .with_track(track)
        .with_master_device(
            DeviceSlot::node_group(master_gain_id, GroupId::new(PRESET_FX_GAIN)?)
                .with_node_param("gain", 0.5),
        )
        .with_automation_lane(lane);

    let rendered = render_offline(&project, &media, &NoopPluginFactory, Frame::ZERO, 5_120)?;
    // 前半段自动化增益 0.2 -> 0.5 * 0.2 = 0.1；后半段自动化阶跃至 1.0 -> 0.5 * 1.0 = 0.5。
    assert_close(rendered.left[2_200], 0.1, 1e-3, "主总线设备自动化前半段");
    assert_close(rendered.left[5_000], 0.5, 1e-3, "主总线设备自动化后半段");
    Ok(())
}
