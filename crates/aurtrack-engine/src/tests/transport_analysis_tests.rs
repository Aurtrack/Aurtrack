use std::f64::consts::TAU;

use aurtrack_core::{
    ClipId, Frame, GroupId, MidiPitch, NodeId, NoteId, SampleRate, Tick, TrackId, Velocity,
};
use aurtrack_doc::{Clip, DeviceSlot, Note, Project, Track, TrackKind};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SYNTH_BASIC};

use super::{TestResult, assert_close, make_audio_track, register_stereo_asset, render_frames};
use crate::{
    LoadedMediaBank, NoopPluginFactory, PreparedSession, analyze_audio, create_engine_pair,
};

#[test]
fn loop_boundary_splits_block_at_exact_frame_and_wraps_cleanly() -> TestResult {
    let mut project = Project::new("loop-split-test");
    let mut media = LoadedMediaBank::new(project.sample_rate);

    // 音频素材：第 0 帧为 1.0 脉冲，第 50 帧为 0.5 脉冲。
    let mut wave = vec![0.0_f32; 256];
    wave[0] = 1.0;
    wave[50] = 0.5;
    let asset = register_stereo_asset(&mut project, &mut media, "ast-loop", wave.clone(), wave)?;

    let track = make_audio_track("trk-loop", "clp-loop", asset, Tick::ZERO, Tick(960))?;
    project = project.with_track(track);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);

    // 设置非 64 整倍数的循环区间 [0, 100)，连续渲染 256 帧（4 个 64 帧块）。
    ctrl.set_loop(true, Frame(0), Frame(100))?;
    ctrl.play()?;

    let (left, _) = render_frames(&mut renderer, 256);

    // 第 1 遍：frame 0 -> 1.0, frame 50 -> 0.5
    // 第 2 遍（在第 2 个 64 帧块内精确切分回绕）：frame 100 -> 1.0, frame 150 -> 0.5
    // 第 3 遍：frame 200 -> 1.0, frame 250 -> 0.5
    for (idx, &sample) in left.iter().enumerate() {
        let phase = idx % 100;
        let expected = match phase {
            0 => 1.0,
            50 => 0.5,
            _ => 0.0,
        };
        assert_close(sample, expected, 1e-6, "循环块切分输出样本");
    }
    assert_eq!(renderer.transport_frame(), Frame(256 % 100));
    Ok(())
}

#[test]
fn audition_note_works_while_paused_without_advancing_transport() -> TestResult {
    let synth_node = NodeId::new("nde-synth")?;
    let track_id = TrackId::new("trk-synth")?;
    let track = Track::new(track_id.clone(), "Synth", TrackKind::Midi).with_device(
        DeviceSlot::node_group(synth_node, GroupId::new(PRESET_SYNTH_BASIC)?),
    );
    let project = Project::new("audition-test").with_track(track);
    let media = LoadedMediaBank::new(project.sample_rate);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);

    // 确认暂停态初始静音。
    assert!(!renderer.is_playing());
    let (idle_l, idle_r) = render_frames(&mut renderer, 128);
    assert!(idle_l.iter().chain(&idle_r).all(|&s| s == 0.0));
    assert_eq!(renderer.transport_frame(), Frame::ZERO);

    // 暂停态发送试听 NoteOn，应立即发声且走带不前进。
    ctrl.audition_note(&track_id, MidiPitch::C4, Velocity::new(0.85), true)?;
    let (on_l, on_r) = render_frames(&mut renderer, 512);
    let peak_on = on_l
        .iter()
        .chain(&on_r)
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak_on > 0.05,
        "暂停态试听应输出清晰波形，实测峰值 {peak_on}"
    );
    assert_eq!(renderer.transport_frame(), Frame::ZERO);

    // 确认遥测已推送且反映暂停态与非零峰值。
    let telemetry = ctrl.poll_telemetry();
    assert!(telemetry.is_some());
    if let Some(frame) = telemetry {
        assert!(!frame.is_playing);
        assert_eq!(frame.transport_frame, Frame::ZERO);
        assert!(frame.master_peak.0 > 0.0 || frame.master_peak.1 > 0.0);
    }

    // 松开试听键后经过释音阶段应回落至静音。
    ctrl.audition_note(&track_id, MidiPitch::C4, Velocity::new(0.0), false)?;
    let _ = render_frames(&mut renderer, 24_000);
    let (tail_l, tail_r) = render_frames(&mut renderer, 256);
    let tail_peak = tail_l
        .iter()
        .chain(&tail_r)
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        tail_peak < 1e-3,
        "试听松键后应自然释音归静，残留 {tail_peak}"
    );
    Ok(())
}

#[test]
fn gesture_param_and_swap_session_preserve_active_voices_and_retire_old_session() -> TestResult {
    let synth_id = NodeId::new("nde-synth-live")?;
    let fx_gain_id = NodeId::new("nde-gain-live")?;
    let track_id = TrackId::new("trk-live")?;

    let build_project = |gain_value: f64| -> Result<Project, Box<dyn std::error::Error>> {
        let note = Note::new(
            NoteId::new("nte-1")?,
            MidiPitch::A4,
            Tick::ZERO,
            Tick(3_840),
        );
        let clip = Clip::new_midi(
            ClipId::new("clp-1")?,
            "LongNote",
            Tick::ZERO,
            Tick(3_840),
            vec![note],
        );
        let track = Track::new(track_id.clone(), "LiveSynth", TrackKind::Midi)
            .with_device(DeviceSlot::node_group(
                synth_id.clone(),
                GroupId::new(PRESET_SYNTH_BASIC)?,
            ))
            .with_device(
                DeviceSlot::node_group(fx_gain_id.clone(), GroupId::new(PRESET_FX_GAIN)?)
                    .with_node_param("gain", gain_value),
            )
            .with_clip(clip);
        Ok(Project::new("swap-preserve").with_track(track))
    };

    let proj_v1 = build_project(1.0)?;
    let media = LoadedMediaBank::new(proj_v1.sample_rate);
    let session_v1 = PreparedSession::compile(&proj_v1, &media, &NoopPluginFactory)?;
    let gain_param_id = session_v1
        .device_parameters(&fx_gain_id)
        .and_then(|list| list.iter().find(|p| p.key == "gain"))
        .map_or(0, |p| p.id);

    let (mut ctrl, mut renderer) = create_engine_pair(session_v1, proj_v1.sample_rate);
    ctrl.play()?;

    // 播放 1024 帧使合成器稳定发声。
    let (before_l, _) = render_frames(&mut renderer, 1_024);
    let rms_before = rms(&before_l[512..]);
    assert!(rms_before > 0.05, "热替换前合成器应稳定发声：{rms_before}");

    // 先用实时手势调参将增益调低至 0.5，验证不中断声部且音量平稳下降。
    ctrl.set_device_param(&fx_gain_id, gain_param_id, 0.5)?;
    let (gest_l, _) = render_frames(&mut renderer, 1_024);
    let rms_gest = rms(&gest_l[512..]);
    assert!(
        rms_gest > 0.01 && rms_gest < rms_before * 0.85,
        "手势调参后音量应平滑减半：{rms_gest}"
    );

    // 再提交新版 `PreparedSession`（增益 1.5），迁移旧合成器活声部不断音并退回旧会话待回收。
    let proj_v2 = build_project(1.5)?;
    let session_v2 = PreparedSession::compile(&proj_v2, &media, &NoopPluginFactory)?;
    ctrl.swap_session(session_v2)?;

    let (after_l, _) = render_frames(&mut renderer, 1_024);
    // 首块立刻保持发声（如果是重建空白合成器，由于音符起点在 0 帧，在 2048 帧处将完全静音！）。
    let first_chunk_peak = after_l[..128]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        first_chunk_peak > 0.02,
        "SwapSession 后应迁移正在发声的旧合成器声部而非重新静音：{first_chunk_peak}"
    );
    let rms_after = rms(&after_l[512..]);
    assert!(
        rms_after > rms_gest * 1.8,
        "SwapSession 后新增益 1.5 应生效：{rms_after} vs {rms_gest}"
    );

    // 验证旧会话被退回到回收队列并在控制线程安全释放。
    assert_eq!(ctrl.drain_retired(), 1);
    assert_eq!(ctrl.drain_retired(), 0);
    Ok(())
}

#[test]
fn analyze_audio_detects_three_bands_peak_rms_and_lufs_scaling() -> TestResult {
    let rate = SampleRate::new(48_000)?;
    let frames = 48_000; // 1 秒，完整覆盖 ITU-R BS.1770 400 ms 门控块。

    let sine = |freq_hz: f64, amp: f64| -> Vec<f32> {
        let sr = rate.as_f64();
        (0..frames)
            .map(|idx| (amp * (TAU * freq_hz * idx as f64 / sr).sin()) as f32)
            .collect()
    };

    let low_wave = sine(100.0, 0.5);
    let low_an = analyze_audio(rate, &low_wave, &low_wave);
    assert!(
        low_an.bands.low > 0.90,
        "100 Hz 应主要落在低频段：{:?}",
        low_an.bands
    );
    assert!(low_an.bands.high < 0.02);

    let mid_half = sine(1_000.0, 0.5);
    let mid_full = sine(1_000.0, 1.0);
    let mid_an = analyze_audio(rate, &mid_half, &mid_half);
    let full_an = analyze_audio(rate, &mid_full, &mid_full);
    assert!(
        mid_an.bands.mid > 0.90,
        "1 kHz 应主要落在中频段：{:?}",
        mid_an.bands
    );
    assert_close(mid_an.peak_left, 0.5, 1e-3, "1 kHz 峰值");
    assert_close(
        mid_an.rms_left,
        0.5 / std::f32::consts::SQRT_2,
        2e-3,
        "1 kHz RMS",
    );
    assert_close(mid_an.peak_db, -6.0206, 0.05, "1 kHz 峰值 dBFS");

    // 满幅与半幅正弦波的 K-加权 LUFS 差值应严格约等于 6.02 dB。
    let lufs_diff = full_an.integrated_lufs - mid_an.integrated_lufs;
    assert_close(lufs_diff, 6.0206, 0.15, "幅度加倍对应的 LUFS 增量");
    assert!(
        (-2.0..=2.0).contains(&full_an.integrated_lufs),
        "满幅立体声 1 kHz 正弦波 LUFS 应接近 0 LUFS，实测 {}",
        full_an.integrated_lufs
    );

    let high_wave = sine(8_000.0, 0.5);
    let high_an = analyze_audio(rate, &high_wave, &high_wave);
    assert!(
        high_an.bands.high > 0.90,
        "8 kHz 应主要落在高频段：{:?}",
        high_an.bands
    );

    let silence = vec![0.0_f32; 512];
    let silent_an = analyze_audio(rate, &silence, &silence);
    assert_close(silent_an.peak_db, -120.0, 1e-4, "静音峰值 dB");
    assert_close(silent_an.integrated_lufs, -120.0, 1e-4, "静音 LUFS");
    assert_close(
        silent_an.bands.low + silent_an.bands.mid + silent_an.bands.high,
        0.0,
        1e-6,
        "静音三频段",
    );
    Ok(())
}

#[test]
fn loaded_media_bank_resamples_and_binds_to_sampler_preset() -> TestResult {
    let src_rate = SampleRate::new(44_100)?;
    let dst_rate = SampleRate::new(48_000)?;

    let mut project = Project::new("sampler-resample-test").with_sample_rate(dst_rate);
    let mut media = LoadedMediaBank::new(dst_rate);

    let wave_44k: Vec<f32> = (0..4_410)
        .map(|i| (0.7 * (TAU * 261.625_565 * i as f64 / src_rate.as_f64()).sin()) as f32)
        .collect();
    let asset_id = aurtrack_core::AssetId::new("ast-smp")?;
    media.insert_stereo(asset_id.clone(), src_rate, wave_44k.clone(), wave_44k)?;

    let loaded = media.get(&asset_id);
    assert!(loaded.is_some());
    if let Some(audio) = loaded {
        assert_eq!(audio.sample_rate, dst_rate);
        assert_eq!(audio.frames(), 4_800);
    }

    project = project.with_asset(aurtrack_doc::MediaAsset::new(
        asset_id.clone(),
        "sample",
        "media/sample.wav",
        "abcd1234",
        src_rate,
        4_410,
        2,
    ));
    let note = Note::new(NoteId::new("nte-s1")?, MidiPitch::C4, Tick::ZERO, Tick(960));
    let clip = Clip::new_midi(
        ClipId::new("clp-s1")?,
        "SmpClip",
        Tick::ZERO,
        Tick(960),
        vec![note],
    );
    let track = Track::new(TrackId::new("trk-smp")?, "Sampler", TrackKind::Midi)
        .with_device(
            DeviceSlot::node_group(
                NodeId::new("nde-smp")?,
                GroupId::new(aurtrack_graph::PRESET_SAMPLER_BASIC)?,
            )
            .with_asset_ref(asset_id),
        )
        .with_clip(clip);
    project = project.with_track(track);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, dst_rate);
    ctrl.play()?;

    let (left, right) = render_frames(&mut renderer, 1_024);
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |a, &b| a.max(b.abs()));
    assert!(
        peak > 0.1,
        "重采样后的采样器素材应正常发声，实测峰值 {peak}"
    );
    Ok(())
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}
