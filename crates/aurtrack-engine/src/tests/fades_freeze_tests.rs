use aurtrack_core::{
    AssetId, AutomationLaneId, AutomationPointId, ClipId, Frame, Gain, MidiPitch, NodeId, NoteId,
    Pan, SampleRate, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, Clip, DeviceSlot,
    FadeCurve, MediaAsset, MixerChannel, Note, Project, Track, TrackFreezeState, TrackKind,
};

use super::{
    TestLatencyPluginFactory as DelayFactory, TestResult, assert_close as close, make_audio_track,
    register_stereo_asset as reg, render_frames,
};
use crate::{
    EngineError, LoadedMediaBank, NoopPluginFactory as Noop, PreparedSession, create_engine_pair,
    render_offline, render_track_pre_fader as render_trk,
};

type DynErr = Box<dyn std::error::Error>;

fn fade_project(
    ticks: i64,
    in_f: u64,
    out_f: u64,
    curve: FadeCurve,
    left: f32,
    right: f32,
) -> Result<(Project, LoadedMediaBank), DynErr> {
    let mut proj = Project::new("fade");
    let mut media = LoadedMediaBank::new(proj.sample_rate);
    let len = Tick(ticks).to_frame(proj.tempo, proj.sample_rate).as_i64() as usize;
    let ast = reg(
        &mut proj,
        &mut media,
        "ast-dc",
        vec![left; len],
        vec![right; len],
    )?;
    let clip = Clip::new_audio(ClipId::new("clp-f")?, "F", Tick::ZERO, Tick(ticks), ast)
        .with_fades(in_f, out_f, curve, curve);
    let trk = Track::new(TrackId::new("trk-f")?, "F", TrackKind::Audio).with_clip(clip);
    Ok((proj.with_track(trk), media))
}

fn clap(node: &str, plugin: &str) -> Result<DeviceSlot, DynErr> {
    Ok(DeviceSlot::clap_plugin(
        NodeId::new(node)?,
        plugin,
        format!("virtual://{plugin}"),
        plugin,
    ))
}

fn step_lane(
    id: &str,
    target: AutomationTarget,
    pts: &[(i64, f64)],
) -> Result<AutomationLane, DynErr> {
    let mut out = Vec::with_capacity(pts.len());
    for (i, &(tick, val)) in pts.iter().enumerate() {
        let pid = AutomationPointId::new(format!("apt-{id}-{i}"))?;
        out.push(AutomationPoint::new(pid, Tick(tick), val).with_curve(AutomationCurve::Step));
    }
    Ok(AutomationLane::new(AutomationLaneId::new(format!("aut-{id}"))?, target).with_points(out))
}

fn unit_ok(slice: &[f32]) -> bool {
    slice
        .iter()
        .all(|s| s.is_finite() && (0.0..=1.000_01).contains(s))
}

fn frozen(asset: AssetId, frames: u64, sr: SampleRate) -> TrackFreezeState {
    TrackFreezeState::new(asset, frames, sr, 0)
}

#[test]
fn audio_fades_match_all_curves_and_are_bit_exact_with_offline() -> TestResult {
    // 默认 120 BPM / 48 kHz 下 1 tick = 25 帧，Tick(8) = 200 帧（跨越多个 64 帧渲染块）。
    let total = 200_usize;
    for curve in [
        FadeCurve::Linear,
        FadeCurve::EqualPower,
        FadeCurve::Exponential,
        FadeCurve::Logarithmic,
    ] {
        let (p, m) = fade_project(8, 80, 80, curve, 0.8, -0.4)?;
        let (mut ctrl, mut rt) =
            create_engine_pair(PreparedSession::compile(&p, &m, &Noop)?, p.sample_rate);
        ctrl.play()?;
        let (rt_l, rt_r) = render_frames(&mut rt, total);
        let off = render_offline(&p, &m, &Noop, Frame::ZERO, 200)?;

        for i in 0..total {
            assert_eq!(rt_l[i].to_bits(), off.left[i].to_bits(), "{curve:?} L[{i}]");
            assert_eq!(
                rt_r[i].to_bits(),
                off.right[i].to_bits(),
                "{curve:?} R[{i}]"
            );
        }
        assert_eq!((off.left[0], off.right[0]), (0.0, 0.0));
        assert_eq!((off.left[199], off.right[199]), (0.0, 0.0));
        close(off.left[100], 0.8, 1e-6, "平台 L");
        close(off.right[100], -0.4, 1e-6, "平台 R");
        close(off.left[40], 0.8 * curve.evaluate(0.5), 1e-6, "淡入中点");
        let out_t = 39.0 / 80.0;
        close(off.left[160], 0.8 * curve.evaluate(out_t), 1e-6, "淡出中段");
    }

    // 零淡变快路径保持原样输出。
    let (p, m) = fade_project(8, 0, 0, FadeCurve::Linear, 0.8, -0.4)?;
    let off = render_offline(&p, &m, &Noop, Frame::ZERO, 200)?;
    close(off.left[0], 0.8, 1e-6, "无淡入首样本");
    close(off.right[199], -0.4, 1e-6, "无淡出末样本");
    Ok(())
}

#[test]
fn overlapping_audio_fades_clamp_proportionally_without_nan() -> TestResult {
    // 180 + 60 = 240 > 200 -> 等比缩放为 (150, 50)。
    let (p, m) = fade_project(8, 180, 60, FadeCurve::Linear, 1.0, 1.0)?;
    let out = render_offline(&p, &m, &Noop, Frame::ZERO, 200)?;
    assert_eq!((out.left[0], out.left[199]), (0.0, 0.0));
    close(out.left[75], 75.0 / 150.0, 1e-6, "缩放后淡入中点");
    close(out.left[150], 49.0 / 50.0, 1e-6, "缩放后淡出起点");
    close(out.left[175], 24.0 / 50.0, 1e-6, "缩放后淡出中点");
    assert!(unit_ok(&out.left));

    // 极端 u64::MAX 在 25 帧片段上先钳制为 (25, 25)，再等比缩放为 (12, 12)。
    let (ep, em) = fade_project(1, u64::MAX, u64::MAX, FadeCurve::Linear, 1.0, 1.0)?;
    let ext = render_offline(&ep, &em, &Noop, Frame::ZERO, 25)?;
    assert_eq!((ext.left[0], ext.left[24]), (0.0, 0.0));
    close(ext.left[12], 1.0, 1e-6, "奇数长度中点");
    assert!(unit_ok(&ext.left));
    Ok(())
}

#[test]
fn render_track_pre_fader_ignores_mixer_loop_freeze_and_other_tracks() -> TestResult {
    let mut p = Project::new("iso").with_loop_range(true, Tick::ZERO, Tick(4));
    let mut m = LoadedMediaBank::new(p.sample_rate);
    let mut wave = vec![0.25_f32; 100];
    wave.extend(std::iter::repeat_n(0.75_f32, 100));
    let src = reg(&mut p, &mut m, "ast-src", wave.clone(), wave)?;
    let stale = reg(&mut p, &mut m, "ast-stale", vec![0.0; 200], vec![0.0; 200])?;

    let t1_id = TrackId::new("trk-1")?;
    let mixer = MixerChannel::new()
        .with_gain(Gain::new(0.1))
        .with_pan(Pan::new(1.0))
        .with_muted(true);
    let t1 = make_audio_track("trk-1", "clp-1", src, Tick::ZERO, Tick(8))?
        .with_mixer(mixer)
        .with_freeze(frozen(stale, 200, p.sample_rate));

    let note = Note::new(NoteId::new("nte-2")?, MidiPitch::C4, Tick::ZERO, Tick(4))
        .with_velocity(Velocity::new(0.9));
    let c2 = Clip::new_midi(ClipId::new("clp-2")?, "N", Tick::ZERO, Tick(8), vec![note]);
    let t2 = Track::new(TrackId::new("trk-2")?, "Other", TrackKind::Midi)
        .with_device(clap("nde-other", "unloaded.other.plugin")?)
        .with_clip(c2);

    let mute_t = AutomationTarget::TrackMute {
        track_id: t1_id.clone(),
    };
    let gain_t = AutomationTarget::TrackGain {
        track_id: t1_id.clone(),
    };
    p = p
        .with_track(t1)
        .with_track(t2)
        .with_automation_lane(step_lane("m", mute_t, &[(0, 1.0)])?)
        .with_automation_lane(step_lane("g", gain_t, &[(0, 0.0)])?);

    // 传入 NoopPluginFactory 证明另一条轨上的 CLAP 插件完全未被加载。
    let out = render_trk(&p, &m, &Noop, &t1_id, Frame::ZERO, 200)?;
    assert_eq!((out.sample_rate, out.frames()), (p.sample_rate, 200));
    close(out.left[10], 0.25, 1e-6, "前半段 L 应忽略静音/推子/旧冻结");
    close(out.right[10], 0.25, 1e-6, "前半段 R 应忽略声像");
    close(out.left[150], 0.75, 1e-6, "后半段 L 不应受循环回绕影响");
    close(out.right[150], 0.75, 1e-6, "后半段 R");

    assert_eq!(
        render_trk(&p, &m, &Noop, &t1_id, Frame::ZERO, 0)?.frames(),
        0
    );
    let miss = TrackId::new("trk-missing")?;
    assert!(matches!(
        render_trk(&p, &m, &Noop, &miss, Frame::ZERO, 16),
        Err(EngineError::InvalidConfig(_))
    ));
    assert!(matches!(
        render_trk(&p, &m, &Noop, &t1_id, Frame(-1), 16),
        Err(EngineError::InvalidConfig(_))
    ));
    Ok(())
}

#[test]
fn render_track_pre_fader_trims_pdc_latency_and_keeps_device_automation() -> TestResult {
    let mut p = Project::new("pdc");
    let mut m = LoadedMediaBank::new(p.sample_rate);
    let mut imp = vec![0.0_f32; 200];
    (imp[0], imp[100]) = (1.0, 0.5);
    let ast = reg(&mut p, &mut m, "ast-imp", imp.clone(), imp)?;
    let tid = TrackId::new("trk-imp")?;

    let trk = make_audio_track("trk-imp", "clp-imp", ast.clone(), Tick::ZERO, Tick(8))?
        .with_device(clap("nde-d4", "test.delay.4")?)
        // 旁通设备延迟不应计入头部裁剪帧数。
        .with_device(clap("nde-d16", "test.delay.16")?.with_bypassed(true));
    let dev_t = AutomationTarget::DeviceParam {
        device_id: NodeId::new("nde-d4")?,
        param_key: "0".to_owned(),
    };
    let p4 = p.clone().with_track(trk).with_automation_lane(step_lane(
        "d",
        dev_t,
        &[(0, 2.0), (4, 3.0)],
    )?);
    let out = render_trk(&p4, &m, &DelayFactory, &tid, Frame::ZERO, 160)?;
    close(out.left[0], 2.0, 1e-6, "4 帧延迟裁剪后脉冲归位第 0 帧");
    assert!(out.left[1..100].iter().all(|&s| s == 0.0));
    close(out.left[100], 1.5, 1e-6, "设备参数自动化增益 3.0");

    // 跨 64 帧块的 70 帧延迟同样精确归位。
    let long = make_audio_track("trk-imp", "clp-imp", ast, Tick::ZERO, Tick(8))?
        .with_device(clap("nde-d70", "test.delay.70")?);
    let o70 = render_trk(
        &p.with_track(long),
        &m,
        &DelayFactory,
        &tid,
        Frame::ZERO,
        64,
    )?;
    close(o70.left[0], 1.0, 1e-6, "70 帧延迟裁剪后脉冲归位第 0 帧");
    assert!(o70.left[1..].iter().all(|&s| s == 0.0));
    Ok(())
}

#[test]
fn frozen_track_skips_plugin_factory_and_swaps_cleanly() -> TestResult {
    let mut p = Project::new("freeze");
    let sr = p.sample_rate;
    let mut m = LoadedMediaBank::new(sr);
    let stem = reg(&mut p, &mut m, "ast-stem", vec![0.6; 128], vec![-0.8; 128])?;

    let mid = TrackId::new("trk-midi")?;
    let midi_trk = Track::new(mid.clone(), "FM", TrackKind::Midi)
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)))
        .with_device(clap("nde-frozen", "never.loaded.plugin")?)
        .with_freeze(frozen(stem.clone(), 128, sr));
    let fp = p.clone().with_track(midi_trk);
    let out = render_offline(&fp, &m, &Noop, Frame::ZERO, 128)?;
    close(out.left[0], 0.3, 1e-6, "冻结 MIDI 轨保留混音增益 L");
    close(out.right[127], -0.4, 1e-6, "冻结 MIDI 轨保留混音增益 R");

    // 冻结素材未加载到媒体仓库时返回 MissingAsset。
    let miss = AssetId::new("ast-missing")?;
    let meta = MediaAsset::new(miss.clone(), "m", "media/m.wav", "deadbeef", sr, 64, 2);
    let mp = Project::new("miss")
        .with_asset(meta)
        .with_track(Track::new(mid, "M", TrackKind::Midi).with_freeze(frozen(miss, 64, sr)));
    assert!(matches!(
        PreparedSession::compile(&mp, &m, &Noop),
        Err(EngineError::MissingAsset(_))
    ));

    // SwapSession：未冻结 -> 冻结（回收旧设备会话）-> 解冻（恢复活体设备与原素材）。
    let raw = reg(&mut p, &mut m, "ast-raw", vec![0.2; 512], vec![0.2; 512])?;
    let sid = TrackId::new("trk-swap")?;
    let live_trk = make_audio_track("trk-swap", "clp-s", raw, Tick::ZERO, Tick(20))?
        .with_device(clap("nde-swap", "test.delay.0")?);
    let live_p = p.clone().with_track(live_trk.clone());
    let frz_p = p.with_track(live_trk.with_freeze(frozen(stem, 128, sr)));

    let s1 = PreparedSession::compile(&live_p, &m, &DelayFactory)?;
    let (mut ctrl, mut rt) = create_engine_pair(s1, sr);
    ctrl.play()?;
    close(render_frames(&mut rt, 64).0[0], 0.2, 1e-6, "冻结前原素材");

    ctrl.swap_session(PreparedSession::compile(&frz_p, &m, &Noop)?)?;
    ctrl.audition_note(&sid, MidiPitch::C4, Velocity::new(0.8), true)?;
    let (l2, r2) = render_frames(&mut rt, 64);
    assert_eq!(ctrl.drain_retired(), 1, "冻结后旧活体设备会话应回收");
    close(l2[0], 0.6, 1e-6, "冻结后分轨 L");
    close(r2[0], -0.8, 1e-6, "冻结后分轨 R");

    ctrl.swap_session(PreparedSession::compile(&live_p, &m, &DelayFactory)?)?;
    close(render_frames(&mut rt, 64).0[0], 0.2, 1e-6, "解冻后原素材");
    assert_eq!(ctrl.drain_retired(), 1, "解冻后旧冻结会话应回收");
    Ok(())
}
