use std::f64::consts::TAU;
use std::sync::atomic::Ordering;

use aurtrack_core::{Frame, Gain, Pan, SampleRate, Tempo, TimeSignature};
use aurtrack_doc::Project;

use super::{TestResult, render_frames};
use crate::{
    ControlMessage, DEFAULT_METRONOME_GAIN, LoadedMediaBank, NoopPluginFactory, PreparedSession,
    create_engine_pair, render_offline,
};

fn peak_abs(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()))
}

fn assert_bit_exact_silence(samples: &[f32], label: &str) {
    let zero_bits = 0.0_f32.to_bits();
    for (idx, &sample) in samples.iter().enumerate() {
        assert_eq!(
            sample.to_bits(),
            zero_bits,
            "{label} 第 {idx} 帧期望逐位静音 0.0，实际 {sample}"
        );
    }
}

fn tone_magnitude(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &sample) in samples.iter().enumerate() {
        let angle = TAU * freq_hz * idx as f64 / sample_rate;
        let value = f64::from(sample);
        re += value * angle.cos();
        im += value * angle.sin();
    }
    re.hypot(im)
}

fn empty_project(
    name: &str,
    bpm: f64,
    time_sig: TimeSignature,
) -> Result<(Project, LoadedMediaBank), Box<dyn std::error::Error>> {
    let rate = SampleRate::new(48_000)?;
    let project = Project::new(name)
        .with_sample_rate(rate)
        .with_tempo(Tempo::new(bpm)?)
        .with_time_signature(time_sig);
    let media = LoadedMediaBank::new(rate);
    Ok((project, media))
}

#[test]
fn disabled_metronome_outputs_bit_exact_silence_on_empty_project() -> TestResult {
    let (project, media) = empty_project("metro-off", 120.0, TimeSignature::default())?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    assert_eq!(session.time_signature, TimeSignature::default());

    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let (left, right) = render_frames(&mut renderer, 48_000);
    assert_bit_exact_silence(&left, "默认关闭节拍器左声道");
    assert_bit_exact_silence(&right, "默认关闭节拍器右声道");

    ctrl.set_metronome(false, DEFAULT_METRONOME_GAIN)?;
    let (left2, right2) = render_frames(&mut renderer, 24_000);
    assert_bit_exact_silence(&left2, "显式关闭节拍器左声道");
    assert_bit_exact_silence(&right2, "显式关闭节拍器右声道");
    Ok(())
}

#[test]
fn enabled_metronome_clicks_on_beats_with_accent_and_silence_between() -> TestResult {
    let (project, media) = empty_project("metro-on", 120.0, TimeSignature::new(4, 4)?)?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);

    ctrl.set_metronome(true, DEFAULT_METRONOME_GAIN)?;
    ctrl.play()?;

    // 120 BPM / 4/4 / 48 kHz：每拍 24000 帧（0.5 s），第 4 拍（第 2 小节首拍）在 96000 帧。
    let (left, right) = render_frames(&mut renderer, 98_000);
    for idx in 0..left.len() {
        assert_eq!(left[idx].to_bits(), right[idx].to_bits(), "左右声道应一致");
        assert!(left[idx].is_finite() && (-1.0..=1.0).contains(&left[idx]));
    }

    let beat0 = &left[0..1_152];
    let beat1 = &left[24_000..25_152];
    let beat4 = &left[96_000..97_152];
    assert!(peak_abs(beat0) > 0.25 && peak_abs(beat0) <= DEFAULT_METRONOME_GAIN);
    assert!(peak_abs(beat1) > 0.25 && peak_abs(beat1) <= DEFAULT_METRONOME_GAIN);
    assert!(peak_abs(beat4) > 0.25 && peak_abs(beat4) <= DEFAULT_METRONOME_GAIN);

    // 强拍 1200 Hz，弱拍 800 Hz。
    let b0_hi = tone_magnitude(beat0, 1_200.0, 48_000.0);
    let b0_lo = tone_magnitude(beat0, 800.0, 48_000.0);
    assert!(
        b0_hi > b0_lo * 5.0,
        "第 0 拍应为 1200 Hz 强拍：{b0_hi} vs {b0_lo}"
    );

    let b1_hi = tone_magnitude(beat1, 1_200.0, 48_000.0);
    let b1_lo = tone_magnitude(beat1, 800.0, 48_000.0);
    assert!(
        b1_lo > b1_hi * 5.0,
        "第 1 拍应为 800 Hz 弱拍：{b1_lo} vs {b1_hi}"
    );

    let b4_hi = tone_magnitude(beat4, 1_200.0, 48_000.0);
    let b4_lo = tone_magnitude(beat4, 800.0, 48_000.0);
    assert!(
        b4_hi > b4_lo * 5.0,
        "第 4 拍应为 1200 Hz 强拍：{b4_hi} vs {b4_lo}"
    );

    // 30 ms（1440 帧）后至下一拍前必须完全静音。
    assert_bit_exact_silence(&left[1_440..24_000], "第 0 拍与第 1 拍间隔");
    assert_bit_exact_silence(&left[25_440..48_000], "第 1 拍与第 2 拍间隔");
    Ok(())
}

#[test]
fn trigger_metronome_click_works_while_paused_and_disabled() -> TestResult {
    let (project, media) = empty_project("metro-countin", 120.0, TimeSignature::default())?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);

    assert!(!renderer.is_playing());
    ctrl.trigger_metronome_click(true)?;
    let (accent_l, accent_r) = render_frames(&mut renderer, 2_000);
    assert!(!renderer.is_playing());
    assert_eq!(renderer.transport_frame(), Frame::ZERO);
    assert_eq!(ctrl.current_frame_relaxed(), Frame::ZERO);
    assert!(peak_abs(&accent_l[..1_152]) > 0.25);
    assert!(peak_abs(&accent_r[..1_152]) > 0.25);
    assert!(
        tone_magnitude(&accent_l[..1_152], 1_200.0, 48_000.0)
            > tone_magnitude(&accent_l[..1_152], 800.0, 48_000.0) * 5.0
    );
    assert_bit_exact_silence(&accent_l[1_440..], "暂停态强拍衰减尾段");

    ctrl.send(ControlMessage::TriggerMetronomeClick { accent: false })?;
    let (weak_l, _) = render_frames(&mut renderer, 2_000);
    assert!(
        tone_magnitude(&weak_l[..1_152], 800.0, 48_000.0)
            > tone_magnitude(&weak_l[..1_152], 1_200.0, 48_000.0) * 5.0
    );
    assert_bit_exact_silence(&weak_l[1_440..], "暂停态弱拍衰减尾段");
    Ok(())
}

#[test]
fn render_offline_outputs_exact_silence_on_empty_project() -> TestResult {
    let (project, media) = empty_project("metro-offline", 120.0, TimeSignature::default())?;
    let rendered = render_offline(&project, &media, &NoopPluginFactory, Frame::ZERO, 48_000)?;
    assert_bit_exact_silence(&rendered.left, "离线渲染空工程左声道");
    assert_bit_exact_silence(&rendered.right, "离线渲染空工程右声道");
    Ok(())
}

#[test]
fn metronome_bypasses_master_mute_and_resets_on_loop_seek_stop_and_meter() -> TestResult {
    let (project, media) = empty_project("metro-reset", 120.0, TimeSignature::new(3, 4)?)?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    assert_eq!(session.time_signature(), TimeSignature::new(3, 4)?);
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);

    // 总线静音且增益归零时，节拍器仍应清晰输出。
    ctrl.set_master_mixer(Gain::new(0.0), Pan::CENTER, true)?;
    ctrl.send(ControlMessage::SetMetronome {
        enabled: true,
        gain: 2.5,
    })?;
    ctrl.play()?;

    let (waltz_l, _) = render_frames(&mut renderer, 74_000);
    // 增益 2.5 应钳位到 1.0。
    let first_peak = peak_abs(&waltz_l[..1_152]);
    assert!(
        first_peak > 0.8 && first_peak <= 1.0,
        "钳位峰值异常：{first_peak}"
    );
    // 3/4 拍第 3 拍（72000 帧）应为强拍 1200 Hz，第 2 拍（48000 帧）为弱拍 800 Hz。
    assert!(
        tone_magnitude(&waltz_l[48_000..49_152], 800.0, 48_000.0)
            > tone_magnitude(&waltz_l[48_000..49_152], 1_200.0, 48_000.0) * 5.0
    );
    assert!(
        tone_magnitude(&waltz_l[72_000..73_152], 1_200.0, 48_000.0)
            > tone_magnitude(&waltz_l[72_000..73_152], 800.0, 48_000.0) * 5.0
    );

    // 校验非有限与负增益安全归零。
    ctrl.set_metronome(true, f32::NAN)?;
    ctrl.seek(Frame::ZERO)?;
    let (nan_l, _) = render_frames(&mut renderer, 256);
    assert_bit_exact_silence(&nan_l, "NaN 增益节拍器");

    // 非 64 整倍数循环回绕 [0, 2000)：2000 帧处在块内回绕并立即重新触发第 0 拍。
    ctrl.set_metronome(true, DEFAULT_METRONOME_GAIN)?;
    ctrl.set_loop(true, Frame::ZERO, Frame(2_000))?;
    ctrl.seek(Frame::ZERO)?;
    let (loop_l, _) = render_frames(&mut renderer, 2_200);
    assert!(peak_abs(&loop_l[..128]) > 0.25);
    assert_bit_exact_silence(&loop_l[1_440..2_000], "循环回绕前静音区间");
    assert!(
        peak_abs(&loop_l[2_000..2_128]) > 0.25,
        "循环回绕后应立即重触发第 0 拍"
    );

    // 停播后重置游标，即使仍在第 0 拍区间内（frame 200），再次播放也会重新触发。
    ctrl.set_loop(false, Frame::ZERO, Frame(2_000))?;
    ctrl.stop()?;
    let _ = render_frames(&mut renderer, 1_500);
    ctrl.play()?;
    let (restart_l, _) = render_frames(&mut renderer, 128);
    assert!(
        peak_abs(&restart_l) > 0.25,
        "Stop 后重启播放应重新触发当前拍"
    );
    Ok(())
}

#[test]
fn transport_frame_atomic_tracks_playback_seek_loop_and_stop() -> TestResult {
    let (project, media) = empty_project("metro-atomic", 120.0, TimeSignature::default())?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    let cursor = ctrl.transport_frame_atomic();

    assert_eq!(cursor.load(Ordering::Acquire), 0);
    assert_eq!(ctrl.current_frame_relaxed(), Frame::ZERO);

    ctrl.play()?;
    let _ = render_frames(&mut renderer, 192);
    assert_eq!(cursor.load(Ordering::Acquire), 192);
    assert_eq!(ctrl.current_frame_relaxed(), Frame(192));

    ctrl.seek(Frame(12_345))?;
    let _ = render_frames(&mut renderer, 64);
    assert_eq!(cursor.load(Ordering::Acquire), 12_409);
    assert_eq!(ctrl.current_frame_relaxed(), Frame(12_409));

    // 停播并跳转到新位置，零帧块与常规块均应立即反映新位置且不再前进。
    ctrl.stop()?;
    ctrl.seek(Frame(5_000))?;
    renderer.process_slices(&mut [], &mut [])?;
    assert_eq!(cursor.load(Ordering::Acquire), 5_000);
    let _ = render_frames(&mut renderer, 128);
    assert_eq!(ctrl.current_frame_relaxed(), Frame(5_000));

    // 负帧 seek 钳位至 0，随后验证循环回绕同步。
    ctrl.seek(Frame(-99))?;
    ctrl.set_loop(true, Frame::ZERO, Frame(100))?;
    ctrl.play()?;
    let _ = render_frames(&mut renderer, 128);
    assert_eq!(cursor.load(Ordering::Acquire), 28);
    assert_eq!(ctrl.current_frame_relaxed(), Frame(28));
    Ok(())
}
