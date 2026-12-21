use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use aurtrack_core::{DEFAULT_BLOCK_SIZE, SampleRate, StereoSliceMut, Tick};
use aurtrack_doc::Project;

use super::{TestResult, assert_close, make_audio_track, register_stereo_asset};
use crate::fft::{FFT_SIZE, SPECTRUM_BAND_COUNT, SpectrumFft};
use crate::{
    LiveMeterSnapshot, LoadedMediaBank, NoopPluginFactory, PreparedSession, RealtimeMeterAnalyzer,
    analyze_audio, create_engine_pair,
};

fn generate_sine(sample_rate: SampleRate, freq_hz: f64, amp: f64, frames: usize) -> Vec<f32> {
    let sr = sample_rate.as_f64();
    (0..frames)
        .map(|idx| (amp * (TAU * freq_hz * idx as f64 / sr).sin()) as f32)
        .collect()
}

#[test]
fn sine_1khz_0dbfs_matches_offline_lufs_correlation_and_spectrum_peak() -> TestResult {
    let rate = SampleRate::new(48_000)?;
    let frames = 28_800; // 0.6 s -> 6 个 100 ms 子块、3 个 400 ms BS.1770 门控块。
    let sine = generate_sine(rate, 1_000.0, 1.0, frames);

    let offline = analyze_audio(rate, &sine, &sine);
    let mut analyzer = RealtimeMeterAnalyzer::new(rate);
    analyzer.push_block(&sine, &sine);
    let snap = analyzer.update_and_snapshot(true);

    assert_close(
        snap.momentary_lufs,
        offline.integrated_lufs,
        1.0,
        "1 kHz 0 dBFS Momentary LUFS 对齐离线分析",
    );
    assert_close(
        snap.integrated_lufs,
        offline.integrated_lufs,
        1.0,
        "1 kHz 0 dBFS Integrated LUFS 对齐离线分析",
    );
    assert_close(
        snap.short_term_lufs,
        offline.integrated_lufs,
        1.0,
        "1 kHz 0 dBFS Short-Term LUFS 对齐离线分析",
    );
    assert!(
        snap.stereo_correlation > 0.99,
        "同相立体声正弦波相关性应 > 0.99，实测 {}",
        snap.stereo_correlation
    );

    let (peak_band, peak_val) =
        snap.spectrum_bands
            .iter()
            .copied()
            .enumerate()
            .fold(
                (0_usize, 0.0_f32),
                |best, cur| {
                    if cur.1 > best.1 { cur } else { best }
                },
            );
    assert!(
        (11..=15).contains(&peak_band),
        "1 kHz 峰值应落在中频段（11..=15），实测 band {peak_band} = {peak_val}"
    );
    assert!(
        peak_val > 0.90,
        "0 dBFS 1 kHz 正弦波归一化峰值应接近 1.0（0 dBFS），实测 {peak_val}"
    );

    let max_sub_bass = snap.spectrum_bands[0..4]
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    let max_high = snap.spectrum_bands[19..SPECTRUM_BAND_COUNT]
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    assert!(
        peak_val > max_sub_bass + 0.6 && peak_val > max_high + 0.6,
        "1 kHz 中频峰值 ({peak_val}) 应显著高于超低频 ({max_sub_bass}) 与高频 ({max_high})"
    );
    Ok(())
}

#[test]
fn anti_phase_stereo_sine_yields_negative_one_correlation() -> TestResult {
    let rate = SampleRate::new(48_000)?;
    let left = generate_sine(rate, 440.0, 0.8, 4_096);
    let right: Vec<f32> = left.iter().map(|&s| -s).collect();

    let mut analyzer = RealtimeMeterAnalyzer::new(rate);
    analyzer.push_block(&left, &right);
    let snap = analyzer.update_and_snapshot(true);

    assert!(
        snap.stereo_correlation < -0.99,
        "反相立体声相关性应 < -0.99，实测 {}",
        snap.stereo_correlation
    );
    Ok(())
}

#[test]
fn pure_silence_reports_exact_floor_and_spectrum_decays_to_zero() -> TestResult {
    let rate = SampleRate::new(48_000)?;
    let silence = vec![0.0_f32; 28_800];

    let mut analyzer = RealtimeMeterAnalyzer::new(rate);
    analyzer.push_block(&silence, &silence);
    let silent_snap = analyzer.update_and_snapshot(true);

    assert_eq!(silent_snap.momentary_lufs.to_bits(), (-120.0_f32).to_bits());
    assert_eq!(
        silent_snap.short_term_lufs.to_bits(),
        (-120.0_f32).to_bits()
    );
    assert_eq!(
        silent_snap.integrated_lufs.to_bits(),
        (-120.0_f32).to_bits()
    );
    assert_eq!(silent_snap.stereo_correlation.to_bits(), 0.0_f32.to_bits());
    for (band, &val) in silent_snap.spectrum_bands.iter().enumerate() {
        assert_eq!(
            val.to_bits(),
            0.0_f32.to_bits(),
            "纯静音第 {band} 频段应严格归零"
        );
    }

    // 先送入 1 kHz 满幅正弦波抬起频谱条，再在空闲/静音状态下推进衰减并验证全部归零。
    let sine = generate_sine(rate, 1_000.0, 1.0, 4_096);
    analyzer.push_block(&sine, &sine);
    let active_snap = analyzer.update_and_snapshot(true);
    assert!(active_snap.spectrum_bands.iter().any(|&v| v > 0.8));

    let mut decayed = active_snap;
    for _ in 0..64 {
        decayed = analyzer.update_and_snapshot(false);
    }
    for (band, &val) in decayed.spectrum_bands.iter().enumerate() {
        assert_eq!(
            val.to_bits(),
            0.0_f32.to_bits(),
            "空闲平滑衰减后第 {band} 频段应吸附至严格 0.0"
        );
    }
    Ok(())
}

#[test]
fn end_to_end_engine_tap_and_reset_loudness_meter() -> TestResult {
    let rate = SampleRate::new(48_000)?;
    let mut project = Project::new("live-meter-e2e").with_sample_rate(rate);
    let mut media = LoadedMediaBank::new(rate);

    let total_frames = 28_800_usize; // 0.6 s
    let sine = generate_sine(rate, 1_000.0, FRAC_1_SQRT_2, total_frames);
    let offline = analyze_audio(rate, &sine, &sine);

    let asset =
        register_stereo_asset(&mut project, &mut media, "ast-meter-1k", sine.clone(), sine)?;
    let track = make_audio_track("trk-meter", "clp-meter", asset, Tick::ZERO, Tick(1_920))?;
    project = project.with_track(track);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, rate);
    ctrl.play()?;

    let mut block_l = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut block_r = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut latest = LiveMeterSnapshot::silent();

    let blocks = total_frames / DEFAULT_BLOCK_SIZE;
    for block_idx in 0..blocks {
        let slice = StereoSliceMut::new(&mut block_l, &mut block_r)?;
        renderer.process_block(slice);
        // 模拟 UI 定期轮询（每 16 个 64 帧块 = 1024 帧 ≈ 21 ms 轮询一次，避免溢出 8192 环缓冲）。
        if (block_idx + 1) % 16 == 0 || block_idx + 1 == blocks {
            latest = ctrl.poll_meter_snapshot();
        }
    }

    assert!(
        latest.momentary_lufs > -20.0 && latest.momentary_lufs.is_finite(),
        "端到端渲染 Momentary LUFS 应为有效非静音值，实测 {}",
        latest.momentary_lufs
    );
    assert!(
        latest.integrated_lufs > -20.0 && latest.integrated_lufs.is_finite(),
        "端到端渲染 Integrated LUFS 应为有效非静音值，实测 {}",
        latest.integrated_lufs
    );
    assert_close(
        latest.integrated_lufs,
        offline.integrated_lufs,
        1.0,
        "端到端主输出 tap Integrated LUFS 应对齐离线分析",
    );
    assert!(
        latest.stereo_correlation > 0.99,
        "端到端同相正弦波相关性应 > 0.99，实测 {}",
        latest.stereo_correlation
    );
    assert!(
        latest.spectrum_bands.iter().any(|&v| v > 0.8),
        "端到端 1 kHz 频谱应出现明显主峰：{:?}",
        latest.spectrum_bands
    );

    // 验证 reset_loudness_meter() 彻底清零积分响度与频谱保持。
    ctrl.reset_loudness_meter();
    let after_reset = ctrl.poll_meter_snapshot();
    assert_eq!(
        after_reset.integrated_lufs.to_bits(),
        (-120.0_f32).to_bits()
    );
    assert_eq!(after_reset.momentary_lufs.to_bits(), (-120.0_f32).to_bits());
    assert_eq!(
        after_reset.short_term_lufs.to_bits(),
        (-120.0_f32).to_bits()
    );
    assert!(after_reset.spectrum_bands.iter().all(|&v| v == 0.0));

    // 验证采样率切换重建分析器不发生 panic 且仍可正常工作。
    ctrl.set_meter_sample_rate(SampleRate::new(96_000)?);
    let after_sr = ctrl.poll_meter_snapshot();
    assert_eq!(after_sr.integrated_lufs.to_bits(), (-120.0_f32).to_bits());
    Ok(())
}

#[test]
fn spectrum_fft_iso_bands_valid_across_all_supported_sample_rates() -> TestResult {
    for hz in [8_000_u32, 22_050, 44_100, 48_000, 96_000, 192_000, 384_000] {
        let rate = SampleRate::new(hz)?;
        let mut fft = SpectrumFft::new(rate);
        let max_bin = FFT_SIZE / 2;
        for (band, &(start, end)) in fft.band_ranges().iter().enumerate() {
            assert!(
                (1..=max_bin).contains(&start) && (start..=max_bin).contains(&end),
                "{hz} Hz 第 {band} 频段区间 ({start}, {end}) 非法"
            );
        }

        // 注入满幅中频正弦波（频率按采样率自适应），验证全部输出有限且落在 [0, 1]。
        let test_hz = (1_000.0_f64).min(rate.as_f64() * 0.2);
        let wave = generate_sine(rate, test_hz, 1.0, FFT_SIZE);
        let bands = fft.compute_bands(&wave, &wave, 0);
        for &val in &bands {
            assert!(val.is_finite() && (0.0..=1.0).contains(&val));
        }
        let max_band = bands.iter().copied().fold(0.0_f32, f32::max);
        assert!(
            max_band > 0.90,
            "{hz} Hz 下满幅正弦波频谱峰值应接近 0 dBFS，实测 {max_band}"
        );
    }
    Ok(())
}
