use aurtrack_core::{BusId, ClipId, Gain, GroupId, Latency, NodeId, Pan, Tick, TrackId};
use aurtrack_doc::{
    Bus, BusSend, Clip, ClipContent, DeviceSlot, MixerChannel, Project, Track, TrackKind,
};
use aurtrack_graph::PRESET_FX_GAIN;

use super::{
    TestLatencyPluginFactory, TestResult, assert_close, make_audio_track, register_stereo_asset,
    render_frames,
};
use crate::{
    LoadedMediaBank, NoopPluginFactory, PdcDelayLine, PreparedSession, create_engine_pair,
};

#[test]
fn stereo_mix_pan_mute_solo_and_master_gain() -> TestResult {
    let mut project = Project::new("mix-test");
    let mut media = LoadedMediaBank::new(project.sample_rate);

    let asset_a = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-a",
        vec![0.4; 2048],
        vec![0.2; 2048],
    )?;
    let asset_b = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-b",
        vec![0.3; 2048],
        vec![0.5; 2048],
    )?;

    // 轨 A 极左声像（等功率极左 L = sqrt(2), R = 0），轨 B 居中（L=1, R=1）增益 0.5。
    let track_a = make_audio_track("trk-a", "clp-a", asset_a, Tick::ZERO, Tick(960))?
        .with_mixer(MixerChannel::new().with_pan(Pan::LEFT));
    let track_b = make_audio_track("trk-b", "clp-b", asset_b, Tick::ZERO, Tick(960))?
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)));

    project = project
        .with_master(MixerChannel::new().with_gain(Gain::new(0.5)))
        .with_track(track_a)
        .with_track(track_b);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let (left, right) = render_frames(&mut renderer, 64);
    let expected_l = f32::midpoint(0.4 * std::f32::consts::SQRT_2, 0.3 * 0.5);
    let expected_r = f32::midpoint(0.0, 0.5 * 0.5);
    assert_close(left[0], expected_l, 1e-5, "混音左声道");
    assert_close(right[0], expected_r, 1e-5, "混音右声道");

    // 启用轨 B Solo 后待平滑斜坡（5 ms = 240 帧）完成，应仅剩轨 B 输出。
    ctrl.set_track_mixer(
        &TrackId::new("trk-b")?,
        Gain::new(0.5),
        Pan::CENTER,
        false,
        true,
    )?;
    let (l_solo, r_solo) = render_frames(&mut renderer, 384);
    let last = l_solo.len() - 1;
    assert_close(l_solo[last], 0.3 * 0.5 * 0.5, 1e-4, "Solo 后左声道");
    assert_close(r_solo[last], 0.5 * 0.5 * 0.5, 1e-4, "Solo 后右声道");

    // 静音轨 B 后应完全归零。
    ctrl.set_track_mixer(
        &TrackId::new("trk-b")?,
        Gain::new(0.5),
        Pan::CENTER,
        true,
        true,
    )?;
    let (l_mute, r_mute) = render_frames(&mut renderer, 384);
    let last_m = l_mute.len() - 1;
    assert_close(l_mute[last_m], 0.0, 1e-5, "Mute 后左声道");
    assert_close(r_mute[last_m], 0.0, 1e-5, "Mute 后右声道");
    Ok(())
}

#[test]
fn audio_clip_respects_source_offset_and_clip_gain() -> TestResult {
    let mut project = Project::new("clip-offset-test");
    let mut media = LoadedMediaBank::new(project.sample_rate);

    let wave_l: Vec<f32> = (0..128).map(|i| i as f32 * 0.01).collect();
    let wave_r: Vec<f32> = (0..128).map(|i| -(i as f32) * 0.01).collect();
    let asset = register_stereo_asset(&mut project, &mut media, "ast-ramp", wave_l, wave_r)?;

    let clip = Clip::new(
        ClipId::new("clp-ramp")?,
        "offset-clip",
        Tick::ZERO,
        Tick(960),
        ClipContent::audio(asset)
            .with_source_offset_frames(10)
            .with_gain(Gain::new(0.5)),
    );
    let track = Track::new(TrackId::new("trk-audio")?, "Audio", TrackKind::Audio).with_clip(clip);
    project = project.with_track(track);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let (left, right) = render_frames(&mut renderer, 64);
    // 第 0 帧应读取素材第 10 帧（0.10）并乘以片段增益 0.5 -> 0.05。
    assert_close(left[0], 0.05, 1e-6, "偏移左声道[0]");
    assert_close(right[0], -0.05, 1e-6, "偏移右声道[0]");
    assert_close(left[5], 0.075, 1e-6, "偏移左声道[5]");
    Ok(())
}

#[test]
fn pre_fader_and_post_fader_bus_sends_with_bus_fx() -> TestResult {
    let mut project = Project::new("bus-send-test");
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let asset = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-dc",
        vec![0.5; 256],
        vec![0.5; 256],
    )?;

    let fx_bus_id = BusId::new("bus-fx")?;
    let bus_gain_dev =
        DeviceSlot::node_group(NodeId::new("nde-bus-gain")?, GroupId::new(PRESET_FX_GAIN)?)
            .with_node_param("gain", 2.0);
    let fx_bus = Bus::new(fx_bus_id.clone(), "FX Bus").with_device(bus_gain_dev);

    // 轨道推子归零（SILENT），但带有一条增益 0.5 的推子前发送 -> 经 2x 总线增益应输出 0.5。
    let track = make_audio_track("trk-pre", "clp-pre", asset, Tick::ZERO, Tick(960))?
        .with_mixer(MixerChannel::new().with_gain(Gain::SILENT))
        .with_send(BusSend::new(fx_bus_id, Gain::new(0.5)).with_pre_fader(true));

    project = project.with_bus(fx_bus).with_track(track);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let (left, right) = render_frames(&mut renderer, 64);
    assert_close(left[0], 0.5, 1e-5, "推子前发送经总线增益左声道");
    assert_close(right[0], 0.5, 1e-5, "推子前发送经总线增益右声道");
    Ok(())
}

#[test]
fn pdc_aligns_4_frame_latency_track_with_0_frame_dry_track_impulse() -> TestResult {
    let mut project = Project::new("pdc-impulse-test");
    let mut media = LoadedMediaBank::new(project.sample_rate);

    let mut imp_a = vec![0.0_f32; 64];
    imp_a[0] = 0.6;
    let mut imp_b = vec![0.0_f32; 64];
    imp_b[0] = 0.3;

    let asset_delayed =
        register_stereo_asset(&mut project, &mut media, "ast-imp-a", imp_a.clone(), imp_a)?;
    let asset_dry =
        register_stereo_asset(&mut project, &mut media, "ast-imp-b", imp_b.clone(), imp_b)?;

    let delayed_dev = DeviceSlot::clap_plugin(
        NodeId::new("nde-clap-4")?,
        "test.delay.4",
        "virtual://delay4",
        "Delay4",
    );
    let track_delayed =
        make_audio_track("trk-delayed", "clp-d", asset_delayed, Tick::ZERO, Tick(960))?
            .with_device(delayed_dev);
    let track_dry = make_audio_track("trk-dry", "clp-dry", asset_dry, Tick::ZERO, Tick(960))?;

    project = project.with_track(track_delayed).with_track(track_dry);

    let session = PreparedSession::compile(&project, &media, &TestLatencyPluginFactory)?;
    assert_eq!(session.total_pdc_latency(), Latency(4));

    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let (left, right) = render_frames(&mut renderer, 64);
    // 前 4 帧全零，第 4 帧两条轨道脉冲（0.6 + 0.3 = 0.9）严格同相叠加，之后全零。
    for frame in 0..4 {
        assert_close(left[frame], 0.0, 1e-6, "PDC 前导静音帧");
        assert_close(right[frame], 0.0, 1e-6, "PDC 前导静音帧");
    }
    assert_close(left[4], 0.9, 1e-5, "PDC 对齐脉冲左声道");
    assert_close(right[4], 0.9, 1e-5, "PDC 对齐脉冲右声道");
    for &sample in &left[5..64] {
        assert_close(sample, 0.0, 1e-6, "PDC 尾部静音帧");
    }
    Ok(())
}

#[test]
fn pdc_aligns_bus_chain_latency_with_direct_master_track() -> TestResult {
    let mut project = Project::new("pdc-bus-test");
    let mut media = LoadedMediaBank::new(project.sample_rate);

    let mut imp = vec![0.0_f32; 64];
    imp[0] = 0.4;
    let asset = register_stereo_asset(&mut project, &mut media, "ast-bus-imp", imp.clone(), imp)?;

    // 轨 1（2 帧延迟）-> Bus（3 帧延迟）= 总延迟 5 帧；轨 2（0 帧）直通 Master 应自动补 5 帧。
    let sub_bus_id = BusId::new("bus-sub")?;
    let sub_bus = Bus::new(sub_bus_id.clone(), "Sub").with_device(DeviceSlot::clap_plugin(
        NodeId::new("nde-bus-3")?,
        "test.delay.3",
        "virtual://delay3",
        "Delay3",
    ));
    let track_via_bus =
        make_audio_track("trk-sub", "clp-sub", asset.clone(), Tick::ZERO, Tick(960))?
            .with_output_bus(sub_bus_id)
            .with_device(DeviceSlot::clap_plugin(
                NodeId::new("nde-trk-2")?,
                "test.delay.2",
                "virtual://delay2",
                "Delay2",
            ));
    let track_direct = make_audio_track("trk-dir", "clp-dir", asset, Tick::ZERO, Tick(960))?;

    project = project
        .with_bus(sub_bus)
        .with_track(track_via_bus)
        .with_track(track_direct);

    let session = PreparedSession::compile(&project, &media, &TestLatencyPluginFactory)?;
    assert_eq!(session.total_pdc_latency(), Latency(5));

    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let (left, _) = render_frames(&mut renderer, 64);
    for (idx, &sample) in left.iter().enumerate() {
        let expected = if idx == 5 { 0.8 } else { 0.0 };
        assert_close(sample, expected, 1e-5, "总线级联 PDC 对齐");
    }
    Ok(())
}

#[test]
fn pdc_delay_line_unit_behavior() {
    let mut zero = PdcDelayLine::new(0);
    let mut l0 = [1.0_f32, 2.0, 3.0, 4.0];
    let mut r0 = [-1.0_f32, -2.0, -3.0, -4.0];
    if let Ok(slice) = aurtrack_core::StereoSliceMut::new(&mut l0, &mut r0) {
        zero.process_block(slice);
    }
    assert_eq!(l0, [1.0, 2.0, 3.0, 4.0]);

    let mut d4 = PdcDelayLine::new(4);
    let mut left = [1.0_f32, 0.0, 0.0, 0.0, 0.0, 0.0];
    let mut right = [0.5_f32, 0.0, 0.0, 0.0, 0.0, 0.0];
    if let Ok(slice) = aurtrack_core::StereoSliceMut::new(&mut left, &mut right) {
        d4.process_block(slice);
    }
    assert_eq!(left, [0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    assert_eq!(right, [0.0, 0.0, 0.0, 0.0, 0.5, 0.0]);
}
