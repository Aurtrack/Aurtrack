use aurtrack_core::{
    AssetId, AutomationLaneId, AutomationPointId, BusId, ClipId, EventBuffer, Frame, Gain, GroupId,
    MidiPitch, NodeId, NoteId, Pan, SampleRate, Tempo, Tick, TrackId,
};
use aurtrack_doc::{
    AutomationCurve::{self, Linear, Smooth, Step},
    AutomationLane, AutomationPoint, AutomationTarget, Bus, BusSend, Clip, DeviceSlot,
    MixerChannel, Note, Project, Track, TrackKind,
};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SYNTH_BASIC};

use super::{
    TestLatencyPluginFactory, TestResult, assert_close, make_audio_track, register_stereo_asset,
    render_frames,
};
use crate::{
    CompiledAutomationLane, CompiledAutomationPoint, LoadedMediaBank, NoopPluginFactory,
    PreparedSession, create_engine_pair, render_offline,
};

type PointSpec = (i64, f64, AutomationCurve);

fn mk_lane(
    id: &str,
    target: AutomationTarget,
    points: &[PointSpec],
) -> Result<AutomationLane, Box<dyn std::error::Error>> {
    let mut built = Vec::with_capacity(points.len());
    for (idx, &(tick, value, curve)) in points.iter().enumerate() {
        let pid = AutomationPointId::new(format!("apt-{id}-{idx}"))?;
        built.push(AutomationPoint::new(pid, Tick(tick), value).with_curve(curve));
    }
    Ok(AutomationLane::new(AutomationLaneId::new(format!("aut-{id}"))?, target).with_points(built))
}

fn assert_bits_eq(actual: Option<f64>, expected: f64, label: &str) {
    let Some(val) = actual else {
        panic!("{label}: 期望 Some({expected})，实际为 None");
    };
    assert_eq!(
        val.to_bits(),
        expected.to_bits(),
        "{label}: 期望 {expected}，实际 {val}"
    );
}

fn assert_slice_bit_exact(actual: &[f32], expected: &[f32], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}: 切片长度不一致");
    for idx in 0..actual.len() {
        assert_eq!(
            actual[idx].to_bits(),
            expected[idx].to_bits(),
            "{label}[{idx}]: 实际 {} 与期望 {} 不逐位一致",
            actual[idx],
            expected[idx]
        );
    }
}

fn dc_project(
    name: &str,
    asset_id: &str,
    left: f32,
    right: f32,
    frames: usize,
) -> Result<(Project, LoadedMediaBank, AssetId), Box<dyn std::error::Error>> {
    let mut project = Project::new(name);
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let asset = register_stereo_asset(
        &mut project,
        &mut media,
        asset_id,
        vec![left; frames],
        vec![right; frames],
    )?;
    Ok((project, media, asset))
}

fn compile_and_swap(
    ctrl: &mut crate::EngineControl,
    project: &Project,
    media: &LoadedMediaBank,
) -> TestResult {
    ctrl.swap_session(PreparedSession::compile(
        project,
        media,
        &NoopPluginFactory,
    )?)?;
    Ok(())
}

#[test]
fn evaluate_at_frame_handles_empty_clamp_curves_dedup_and_events() -> TestResult {
    let empty = CompiledAutomationLane::default();
    assert!(empty.is_empty());
    assert!(empty.evaluate_at_frame(0).is_none());
    assert!(!empty.has_points_in_range(0, 64));

    let single =
        CompiledAutomationLane::from_points(vec![CompiledAutomationPoint::new(50, 0.75, Linear)]);
    assert_bits_eq(single.evaluate_at_frame(-10), 0.75, "单点左钳制");
    assert_bits_eq(single.evaluate_at_frame(50), 0.75, "单点精确命中");
    assert_bits_eq(single.evaluate_at_frame(500), 0.75, "单点右钳制");

    let lane = CompiledAutomationLane::from_points(vec![
        CompiledAutomationPoint::new(10, 0.0, Linear),
        CompiledAutomationPoint::new(50, 1.0, Step),
        CompiledAutomationPoint::new(70, 0.2, Smooth),
        CompiledAutomationPoint::new(100, 0.8, Linear),
    ]);
    assert_bits_eq(lane.evaluate_at_frame(0), 0.0, "首点前钳制");
    assert_bits_eq(lane.evaluate_at_frame(10), 0.0, "首点精确");
    assert_bits_eq(lane.evaluate_at_frame(20), 0.25, "Linear 1/4");
    assert_bits_eq(lane.evaluate_at_frame(30), 0.5, "Linear 中点");
    assert_bits_eq(lane.evaluate_at_frame(50), 1.0, "Step 起点");
    assert_bits_eq(lane.evaluate_at_frame(69), 1.0, "Step 跳变前一帧保持");
    assert_bits_eq(lane.evaluate_at_frame(70), 0.2, "Step 右连续跳变");
    assert_bits_eq(lane.evaluate_at_frame(100), 0.8, "末点精确");
    assert_bits_eq(lane.evaluate_at_frame(999), 0.8, "末点后钳制");

    // 验证 Smooth 与前端 `automationMath.ts` 的多项式 smoothstep 逐位一致。
    for frame in [75_i64, 80, 85, 92] {
        let t = (frame - 70) as f64 / 30.0;
        let expected = 0.2 + (0.8 - 0.2) * (t * t * (3.0 - 2.0 * t));
        assert_bits_eq(lane.evaluate_at_frame(frame), expected, "Smooth 逐位匹配");
    }

    assert!(lane.has_points_in_range(10, 11));
    assert!(!lane.has_points_in_range(11, 50));
    assert!(lane.has_points_in_range(40, 60));
    assert!(!lane.has_points_in_range(50, 50));

    // 同帧舍入去重：8 kHz / 999 BPM 下每刻约 0.5005 帧，Tick(1) 与 Tick(2) 均舍入至 frame 1，须保留后者。
    let doc_lane = mk_lane(
        "dedup",
        AutomationTarget::MasterGain,
        &[
            (0, 0.1, Step),
            (1, 0.4, Step),
            (2, 0.9, Linear),
            (20, 1.9, Linear),
        ],
    )?;
    let Some(compiled) =
        CompiledAutomationLane::compile(&doc_lane, Tempo::new(999.0)?, SampleRate::new(8_000)?)
    else {
        panic!("非空启用通道应成功编译");
    };
    assert_eq!(
        (
            compiled.points.len(),
            compiled.points[1].frame,
            compiled.points[1].curve
        ),
        (3, 1, Linear)
    );
    assert_bits_eq(compiled.evaluate_at_frame(1), 0.9, "同帧去重右连续求值");

    // 设备参数事件收集：始终写 offset 0，并精确收集严格内部控制点，且不突破预分配容量。
    let mut events = EventBuffer::with_capacity(0, 8);
    lane.collect_device_param_events(7, 40, 64, &mut events);
    let offsets: Vec<u32> = events.params().iter().map(|e| e.sample_offset).collect();
    assert_eq!(offsets, vec![0, 10, 30, 60]);
    assert_eq!(events.params()[0].param_id, 7);
    assert_bits_eq(Some(events.params()[0].value), 0.75, "段首 offset 0 求值");

    let mut tiny = EventBuffer::with_capacity(0, 2);
    lane.collect_device_param_events(7, 40, 64, &mut tiny);
    assert_eq!(tiny.params().len(), 2);
    Ok(())
}

#[test]
fn realtime_and_offline_are_bit_exact_with_track_master_and_device_automation() -> TestResult {
    let total_frames = 4_096_usize;
    let (mut project, media, asset) =
        dc_project("auto-bit-exact", "ast-dc", 0.5, 0.5, total_frames)?;
    let track_id = TrackId::new("trk-1")?;
    let gain_dev_id = NodeId::new("nde-gain")?;
    let track = make_audio_track("trk-1", "clp-1", asset, Tick::ZERO, Tick(960))?.with_device(
        DeviceSlot::node_group(gain_dev_id.clone(), GroupId::new(PRESET_FX_GAIN)?)
            .with_node_param("gain", 0.5),
    );

    // 120 BPM / 48 kHz 下 1 Tick = 25 帧：Tick(29) = 725 帧（刻意不对齐 64 帧块边界）。
    project = project
        .with_track(track)
        .with_automation_lane(mk_lane(
            "g",
            AutomationTarget::TrackGain {
                track_id: track_id.clone(),
            },
            &[(0, 0.2, Linear), (80, 1.0, Linear)],
        )?)
        .with_automation_lane(mk_lane(
            "p",
            AutomationTarget::TrackPan { track_id },
            &[(0, -1.0, Smooth), (80, 1.0, Linear)],
        )?)
        .with_automation_lane(mk_lane(
            "m",
            AutomationTarget::MasterGain,
            &[(0, 0.5, Step), (29, 1.0, Linear)],
        )?)
        .with_automation_lane(mk_lane(
            "d",
            AutomationTarget::DeviceParam {
                device_id: gain_dev_id,
                param_key: "gain".to_owned(),
            },
            &[(0, 0.5, Linear), (60, 1.5, Linear)],
        )?);

    let offline = render_offline(
        &project,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total_frames as u64,
    )?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;
    let (rt_left, rt_right) = render_frames(&mut renderer, total_frames);

    assert_slice_bit_exact(&rt_left, &offline.left, "实时/离线左声道");
    assert_slice_bit_exact(&rt_right, &offline.right, "实时/离线右声道");

    assert!(rt_left[0] > 0.02, "起点极左应有左声道信号");
    assert_close(rt_right[0], 0.0, 1e-6, "起点极左右声道归零");
    assert_close(rt_left[2500], 0.0, 1e-5, "终点极右左声道归零");
    let step_ratio = rt_left[725] / rt_left[724];
    assert!(
        (1.95..2.05).contains(&step_ratio),
        "MasterGain 在非对齐帧 725 应阶跃翻倍，实际比值 {step_ratio}"
    );
    let expected_end = 0.5 * 1.5 * std::f32::consts::SQRT_2;
    assert_close(rt_right[total_frames - 1], expected_end, 1e-3, "终点总增益");
    Ok(())
}

#[test]
fn seek_determinism_mute_solo_bus_and_send_automation() -> TestResult {
    let (mut project, media, asset) = dc_project("auto-mixer-routing", "ast-one", 1.0, 1.0, 1_024)?;

    let bus_fx_id = BusId::new("bus-fx")?;
    let bus_other_id = BusId::new("bus-other")?;
    let trk_main_id = TrackId::new("trk-main")?;
    let trk_silent_id = TrackId::new("trk-solo-dummy")?;

    // 轨道静态静音且静态推子前发送为 0，由自动化通道驱动解静音、发送增益与声像。
    let trk_main = make_audio_track("trk-main", "clp-m", asset, Tick::ZERO, Tick(960))?
        .with_mixer(MixerChannel::new().with_gain(Gain::SILENT).with_muted(true))
        .with_send(BusSend::new(bus_fx_id.clone(), Gain::SILENT).with_pre_fader(true));

    project = project
        .with_bus(Bus::new(bus_fx_id.clone(), "FX"))
        .with_bus(Bus::new(bus_other_id.clone(), "Other"))
        .with_track(trk_main)
        .with_track(Track::new(trk_silent_id.clone(), "Dummy", TrackKind::Audio))
        .with_automation_lane(mk_lane(
            "send",
            AutomationTarget::TrackSendGain {
                track_id: trk_main_id.clone(),
                target_bus_id: bus_fx_id.clone(),
            },
            &[(0, 0.25, Linear), (40, 1.0, Linear)],
        )?)
        .with_automation_lane(mk_lane(
            "mute",
            AutomationTarget::TrackMute {
                track_id: trk_main_id,
            },
            &[(0, 0.0, Step), (10, 0.5, Step), (20, 0.2, Step)],
        )?)
        .with_automation_lane(mk_lane(
            "bg",
            AutomationTarget::BusGain {
                bus_id: bus_fx_id.clone(),
            },
            &[(0, 0.5, Linear)],
        )?)
        .with_automation_lane(mk_lane(
            "bm",
            AutomationTarget::BusMute { bus_id: bus_fx_id },
            &[(0, 0.0, Step), (30, 1.0, Step)],
        )?)
        .with_automation_lane(mk_lane(
            "mp",
            AutomationTarget::MasterPan,
            &[(0, -1.0, Linear), (40, 1.0, Linear)],
        )?);

    let full = render_offline(&project, &media, &NoopPluginFactory, Frame::ZERO, 1_000)?;
    assert!(full.left[249] > 0.05, "frame 249 推子前发送应可听");
    assert_close(full.left[250], 0.0, 1e-7, "frame 250 TrackMute 立即静音");
    assert_close(full.right[250], 0.0, 1e-7, "frame 250 右声道静音");
    assert!(full.left[500] > 0.05, "frame 500 TrackMute 解除后立即恢复");
    assert!(full.right[749] > 0.05, "frame 749 BusMute 前应可听");
    assert_close(full.left[750], 0.0, 1e-7, "frame 750 BusMute 立即静音");

    // 直接 seek 到 frame 512 渲染 128 帧，须与从 frame 0 连续渲染的 [512..640] 逐位一致。
    let sought = render_offline(&project, &media, &NoopPluginFactory, Frame(512), 128)?;
    assert_slice_bit_exact(&sought.left, &full.left[512..640], "Seek 确定性左声道");
    assert_slice_bit_exact(&sought.right, &full.right[512..640], "Seek 确定性右声道");

    // 另一条总线/轨道 Solo 时，带自动化的非 Solo 通道必须静音。
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.set_bus_mixer(&bus_other_id, Gain::UNITY, Pan::CENTER, false, true)?;
    ctrl.play()?;
    let (solo_bus_l, _) = render_frames(&mut renderer, 64);
    assert!(solo_bus_l.iter().all(|&s| s.to_bits() == 0));

    ctrl.set_bus_mixer(&bus_other_id, Gain::UNITY, Pan::CENTER, false, false)?;
    ctrl.set_track_mixer(&trk_silent_id, Gain::UNITY, Pan::CENTER, false, true)?;
    let (solo_trk_l, _) = render_frames(&mut renderer, 64);
    assert!(solo_trk_l.iter().all(|&s| s.to_bits() == 0));
    Ok(())
}

#[test]
fn swap_session_preserves_live_processor_and_clap_param_automation() -> TestResult {
    let synth_id = NodeId::new("nde-synth")?;
    let fx_gain_id = NodeId::new("nde-fx-gain")?;
    let build = |auto_gain: Option<f64>| -> Result<Project, Box<dyn std::error::Error>> {
        let note = Note::new(NoteId::new("nte-1")?, MidiPitch::A4, Tick::ZERO, Tick(960));
        let clip = Clip::new_midi(
            ClipId::new("clp-1")?,
            "Hold",
            Tick::ZERO,
            Tick(960),
            vec![note],
        );
        let track = Track::new(TrackId::new("trk-s")?, "Synth", TrackKind::Midi)
            .with_device(DeviceSlot::node_group(
                synth_id.clone(),
                GroupId::new(PRESET_SYNTH_BASIC)?,
            ))
            .with_device(
                DeviceSlot::node_group(fx_gain_id.clone(), GroupId::new(PRESET_FX_GAIN)?)
                    .with_node_param("gain", 0.5),
            )
            .with_clip(clip);
        let mut proj = Project::new("swap-auto").with_track(track);
        if let Some(val) = auto_gain {
            proj = proj.with_automation_lane(mk_lane(
                "fx",
                AutomationTarget::DeviceParam {
                    device_id: fx_gain_id.clone(),
                    param_key: "gain".to_owned(),
                },
                &[(0, val, Linear)],
            )?);
        }
        Ok(proj)
    };

    let media = LoadedMediaBank::new(SampleRate::DEFAULT);
    let s1 = PreparedSession::compile(&build(Some(0.25))?, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(s1, SampleRate::DEFAULT);
    ctrl.play()?;
    let peak = |s: &[f32]| s.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    let (low_l, _) = render_frames(&mut renderer, 1_024);
    let peak_low = peak(&low_l[512..]);
    assert!(peak_low > 0.02, "初始 0.25 自动化应有可闻发声：{peak_low}");

    // 仅改动自动化曲线，热替换必须保留活跃合成器声部并立即切换至新曲线 1.5。
    compile_and_swap(&mut ctrl, &build(Some(1.5))?, &media)?;
    let (high_l, _) = render_frames(&mut renderer, 1_024);
    assert!(
        peak(&high_l[..64]) > 0.01,
        "SwapSession 须迁移活跃合成器而非重建静音"
    );
    let peak_high = peak(&high_l[512..]);
    assert!(
        peak_high > peak_low * 3.0,
        "新曲线 1.5 应显著提升电平：{peak_high} vs {peak_low}"
    );
    assert_eq!(ctrl.drain_retired(), 1);

    // 移除自动化通道后，热替换应将设备参数恢复为文档静态值 0.5。
    compile_and_swap(&mut ctrl, &build(None)?, &media)?;
    let (restored_l, _) = render_frames(&mut renderer, 1_024);
    assert!(peak(&restored_l[512..]) < peak_high * 0.6);

    // 验证 CLAP 插件 `u32` 字符串参数键解析与自动化覆盖。
    let (mut clap_proj, clap_media, asset) = dc_project("clap-auto", "ast-c", 0.5, 0.5, 256)?;
    let clap_id = NodeId::new("nde-clap")?;
    let clap_dev =
        DeviceSlot::clap_plugin(clap_id.clone(), "test.delay.0", "virtual://delay0", "G");
    clap_proj = clap_proj
        .with_track(
            make_audio_track("trk-c", "clp-c", asset, Tick::ZERO, Tick(960))?.with_device(clap_dev),
        )
        .with_automation_lane(mk_lane(
            "clap",
            AutomationTarget::DeviceParam {
                device_id: clap_id,
                param_key: "0".to_owned(),
            },
            &[(0, 2.0, Linear)],
        )?);
    let clap_out = render_offline(
        &clap_proj,
        &clap_media,
        &TestLatencyPluginFactory,
        Frame::ZERO,
        64,
    )?;
    assert_close(clap_out.left[0], 1.0, 1e-6, "CLAP 参数 0 自动化首帧生效");
    Ok(())
}

#[test]
fn disabled_or_empty_automation_lane_is_completely_ignored() -> TestResult {
    let empty_doc = AutomationLane::new(
        AutomationLaneId::new("aut-empty")?,
        AutomationTarget::MasterGain,
    );
    assert!(
        CompiledAutomationLane::compile(&empty_doc, Tempo::DEFAULT, SampleRate::DEFAULT).is_none()
    );

    let (mut base, media, asset) = dc_project("disabled-base", "ast-dis", 0.8, 0.4, 256)?;
    let track_id = TrackId::new("trk-d")?;
    let dev_id = NodeId::new("nde-d")?;
    base = base.with_track(
        make_audio_track("trk-d", "clp-d", asset, Tick::ZERO, Tick(960))?
            .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)))
            .with_device(
                DeviceSlot::node_group(dev_id.clone(), GroupId::new(PRESET_FX_GAIN)?)
                    .with_node_param("gain", 1.0),
            ),
    );

    let with_disabled = base
        .clone()
        .with_automation_lane(
            mk_lane(
                "dg",
                AutomationTarget::TrackGain { track_id },
                &[(0, 3.0, Linear)],
            )?
            .with_enabled(false),
        )
        .with_automation_lane(
            mk_lane("dm", AutomationTarget::MasterGain, &[(0, 0.0, Linear)])?.with_enabled(false),
        )
        .with_automation_lane(
            mk_lane(
                "dv",
                AutomationTarget::DeviceParam {
                    device_id: dev_id,
                    param_key: "gain".to_owned(),
                },
                &[(0, 0.0, Linear)],
            )?
            .with_enabled(false),
        );

    let out_base = render_offline(&base, &media, &NoopPluginFactory, Frame::ZERO, 128)?;
    let out_dis = render_offline(&with_disabled, &media, &NoopPluginFactory, Frame::ZERO, 128)?;
    assert_slice_bit_exact(&out_dis.left, &out_base.left, "禁用通道左声道无影响");
    assert_slice_bit_exact(&out_dis.right, &out_base.right, "禁用通道右声道无影响");
    assert_close(out_dis.left[0], 0.4, 1e-6, "保持静态轨道增益 0.5");
    Ok(())
}
