use aurtrack_core::{STEREO_CHANNELS, SampleRate};
use rubato::{
    FftFixedIn, Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

use crate::{DecodedAudio, MediaError};

/// 默认重采样输入块大小（帧）。
const DEFAULT_CHUNK_SIZE: usize = 1_024;
/// FFT 重采样器的重叠子块数量，兼顾过渡带陡峭度与低延迟。
const FFT_SUB_CHUNKS: usize = 2;
/// 约分采样率比超过该阈值时回退至 Sinc 重采样，避免 FFT 尺寸爆炸。
const MAX_FFT_RATIO_UNIT: usize = 4_096;

/// 将立体声音频重采样至目标采样率，并保留源素材 `hash` 以便回溯资产身份。
///
/// 当源采样率与目标采样率相同时，零计算开销直接返回克隆；
/// 对短音频与块尾不足部分自动补零并按滤波器群延迟对齐裁切，避免首尾截断。
pub fn resample_stereo(
    audio: &DecodedAudio,
    target_rate: SampleRate,
) -> Result<DecodedAudio, MediaError> {
    if audio.left.len() != audio.right.len() {
        return Err(MediaError::ChannelLengthMismatch {
            left: audio.left.len(),
            right: audio.right.len(),
        });
    }

    if audio.sample_rate == target_rate {
        return Ok(audio.clone());
    }

    let in_frames = audio.left.len();
    if in_frames == 0 {
        return Ok(DecodedAudio {
            sample_rate: target_rate,
            left: Vec::new(),
            right: Vec::new(),
            hash: audio.hash.clone(),
        });
    }

    let expected_out = compute_expected_output_frames(in_frames, audio.sample_rate, target_rate)?;
    let (out_left, out_right) = if should_use_fft_resampler(audio.sample_rate, target_rate) {
        let mut resampler = FftFixedIn::<f32>::new(
            audio.sample_rate.as_u32() as usize,
            target_rate.as_u32() as usize,
            DEFAULT_CHUNK_SIZE,
            FFT_SUB_CHUNKS,
            STEREO_CHANNELS,
        )
        .map_err(|err| MediaError::Resample(err.to_string()))?;
        run_resampler(&mut resampler, &audio.left, &audio.right, expected_out)?
    } else {
        let mut resampler = build_sinc_resampler(audio.sample_rate, target_rate)?;
        run_resampler(&mut resampler, &audio.left, &audio.right, expected_out)?
    };

    Ok(DecodedAudio {
        sample_rate: target_rate,
        left: out_left,
        right: out_right,
        hash: audio.hash.clone(),
    })
}

fn compute_expected_output_frames(
    in_frames: usize,
    src_rate: SampleRate,
    dst_rate: SampleRate,
) -> Result<usize, MediaError> {
    let src_hz = u128::from(src_rate.as_u32());
    let dst_hz = u128::from(dst_rate.as_u32());
    // 采用四舍五入比例换算，确保 44100 -> 48000 等常见长度精确对齐。
    let rounded = ((in_frames as u128) * dst_hz + (src_hz / 2)) / src_hz;
    usize::try_from(rounded.max(1))
        .map_err(|_| MediaError::Resample("重采样目标帧数超出平台索引上限".to_owned()))
}

fn should_use_fft_resampler(src_rate: SampleRate, dst_rate: SampleRate) -> bool {
    let src = src_rate.as_u32() as usize;
    let dst = dst_rate.as_u32() as usize;
    let divisor = gcd_usize(src, dst);
    (src / divisor) <= MAX_FFT_RATIO_UNIT && (dst / divisor) <= MAX_FFT_RATIO_UNIT
}

fn gcd_usize(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let rem = a % b;
        a = b;
        b = rem;
    }
    a.max(1)
}

fn build_sinc_resampler(
    src_rate: SampleRate,
    dst_rate: SampleRate,
) -> Result<SincFixedIn<f32>, MediaError> {
    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: 0.95,
        interpolation: SincInterpolationType::Cubic,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };
    let ratio = dst_rate.as_f64() / src_rate.as_f64();
    SincFixedIn::<f32>::new(ratio, 2.0, params, DEFAULT_CHUNK_SIZE, STEREO_CHANNELS)
        .map_err(|err| MediaError::Resample(err.to_string()))
}

fn run_resampler<R: Resampler<f32>>(
    resampler: &mut R,
    left: &[f32],
    right: &[f32],
    expected_out: usize,
) -> Result<(Vec<f32>, Vec<f32>), MediaError> {
    let delay = resampler.output_delay();
    let needed_total = delay
        .checked_add(expected_out)
        .ok_or_else(|| MediaError::Resample("重采样输出缓冲长度溢出".to_owned()))?;

    let mut raw_left = Vec::with_capacity(needed_total + DEFAULT_CHUNK_SIZE);
    let mut raw_right = Vec::with_capacity(needed_total + DEFAULT_CHUNK_SIZE);

    let mut offset = 0_usize;
    while offset < left.len() {
        let chunk_size = resampler.input_frames_next();
        let remaining = left.len() - offset;
        let output = if remaining >= chunk_size {
            let input = [
                &left[offset..offset + chunk_size],
                &right[offset..offset + chunk_size],
            ];
            offset += chunk_size;
            resampler
                .process(&input, None)
                .map_err(|err| MediaError::Resample(err.to_string()))?
        } else {
            // 末尾不足整块（含极短音频）手动补零，确保滤波核完整处理尾部样本。
            let mut pad_left = vec![0.0_f32; chunk_size];
            let mut pad_right = vec![0.0_f32; chunk_size];
            pad_left[..remaining].copy_from_slice(&left[offset..]);
            pad_right[..remaining].copy_from_slice(&right[offset..]);
            offset = left.len();
            let input = [pad_left.as_slice(), pad_right.as_slice()];
            resampler
                .process(&input, None)
                .map_err(|err| MediaError::Resample(err.to_string()))?
        };
        append_stereo_output(&mut raw_left, &mut raw_right, &output)?;
    }

    // 继续注入静音块冲刷滤波器群延迟，直至累计输出覆盖 [delay .. delay + expected_out]。
    let max_flush_iters = delay.saturating_add(1_024);
    let mut flush_iters = 0_usize;
    while raw_left.len() < needed_total {
        if flush_iters >= max_flush_iters {
            return Err(MediaError::Resample(
                "重采样尾部延迟冲刷未能在预期轮次内完成".to_owned(),
            ));
        }
        flush_iters += 1;
        let chunk_size = resampler.input_frames_next();
        let zeros = vec![0.0_f32; chunk_size];
        let input = [zeros.as_slice(), zeros.as_slice()];
        let output = resampler
            .process(&input, None)
            .map_err(|err| MediaError::Resample(err.to_string()))?;
        append_stereo_output(&mut raw_left, &mut raw_right, &output)?;
    }

    let out_left = raw_left[delay..needed_total]
        .iter()
        .map(|&sample| if sample.is_finite() { sample } else { 0.0 })
        .collect();
    let out_right = raw_right[delay..needed_total]
        .iter()
        .map(|&sample| if sample.is_finite() { sample } else { 0.0 })
        .collect();
    Ok((out_left, out_right))
}

fn append_stereo_output(
    raw_left: &mut Vec<f32>,
    raw_right: &mut Vec<f32>,
    output: &[Vec<f32>],
) -> Result<(), MediaError> {
    let [ch_left, ch_right] = output else {
        return Err(MediaError::Resample(format!(
            "重采样输出声道数异常：预期 {STEREO_CHANNELS}，实际 {}",
            output.len()
        )));
    };
    if ch_left.len() != ch_right.len() {
        return Err(MediaError::ChannelLengthMismatch {
            left: ch_left.len(),
            right: ch_right.len(),
        });
    }
    raw_left.extend_from_slice(ch_left);
    raw_right.extend_from_slice(ch_right);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::hash_bytes;

    fn make_sine_audio(rate: SampleRate, frames: usize, freq_l: f64, freq_r: f64) -> DecodedAudio {
        let sr = rate.as_f64();
        let left = (0..frames)
            .map(|idx| (0.8 * (TAU * freq_l * idx as f64 / sr).sin()) as f32)
            .collect();
        let right = (0..frames)
            .map(|idx| (0.6 * (TAU * freq_r * idx as f64 / sr).sin()) as f32)
            .collect();
        DecodedAudio {
            sample_rate: rate,
            left,
            right,
            hash: hash_bytes(b"synthetic-resample-source"),
        }
    }

    /// 单频点 DFT 幅度估计，用于确定性验证重采样后目标频率能量不偏移。
    fn dft_amplitude(samples: &[f32], sample_rate: f64, freq_hz: f64) -> f64 {
        let count = samples.len() as f64;
        let omega = TAU * freq_hz / sample_rate;
        let mut real = 0.0_f64;
        let mut imag = 0.0_f64;
        for (idx, &sample) in samples.iter().enumerate() {
            let phase = omega * idx as f64;
            real += f64::from(sample) * phase.cos();
            imag -= f64::from(sample) * phase.sin();
        }
        (2.0 * real.hypot(imag)) / count
    }

    #[test]
    fn resamples_44100_to_48000_preserving_ratio_and_frequency_energy() -> Result<(), MediaError> {
        let src_rate = SampleRate::new(44_100)?;
        let dst_rate = SampleRate::new(48_000)?;
        // 0.5 秒：44100 Hz 下 22050 帧 -> 48000 Hz 下应精确为 24000 帧。
        let source = make_sine_audio(src_rate, 22_050, 440.0, 880.0);

        let resampled = resample_stereo(&source, dst_rate)?;
        assert_eq!(resampled.sample_rate, dst_rate);
        assert_eq!(resampled.frames(), 24_000);
        assert_eq!(resampled.hash, source.hash);

        // 避开首尾各 256 帧边界窗效应，验证稳定段频谱能量集中在 440 Hz / 880 Hz。
        let left_mid = &resampled.left[256..24_000 - 256];
        let right_mid = &resampled.right[256..24_000 - 256];
        let sr = dst_rate.as_f64();

        let left_440 = dft_amplitude(left_mid, sr, 440.0);
        let left_880 = dft_amplitude(left_mid, sr, 880.0);
        let left_unscaled = dft_amplitude(left_mid, sr, 440.0 * 48_000.0 / 44_100.0);
        assert!(
            (left_440 - 0.8).abs() < 0.03,
            "左声道 440 Hz 幅度异常: {left_440}"
        );
        assert!(left_880 < 0.02, "左声道不应含 880 Hz 能量: {left_880}");
        assert!(
            left_unscaled < 0.02,
            "左声道疑似未正确换算采样率: {left_unscaled}"
        );

        let right_880 = dft_amplitude(right_mid, sr, 880.0);
        let right_440 = dft_amplitude(right_mid, sr, 440.0);
        assert!(
            (right_880 - 0.6).abs() < 0.03,
            "右声道 880 Hz 幅度异常: {right_880}"
        );
        assert!(right_440 < 0.02, "右声道不应含 440 Hz 能量: {right_440}");
        Ok(())
    }

    #[test]
    fn same_rate_returns_exact_clone_and_short_audio_flushes_cleanly() -> Result<(), MediaError> {
        let src_rate = SampleRate::new(44_100)?;
        let dst_rate = SampleRate::new(48_000)?;
        let short = make_sine_audio(src_rate, 37, 440.0, 880.0);

        let cloned = resample_stereo(&short, src_rate)?;
        assert_eq!(cloned, short);

        // 远小于 1024 块大小的极短音频也应得到精确帧数和有效信号能量。
        let resampled_short = resample_stereo(&short, dst_rate)?;
        assert_eq!(resampled_short.frames(), 40);
        assert!(resampled_short.left.iter().all(|sample| sample.is_finite()));
        let peak = resampled_short
            .left
            .iter()
            .fold(0.0_f32, |acc, &sample| acc.max(sample.abs()));
        assert!(peak > 0.3, "极短音频重采样后峰值过低: {peak}");
        Ok(())
    }

    #[test]
    fn handles_coprime_rates_via_sinc_fallback() -> Result<(), MediaError> {
        let src_rate = SampleRate::new(44_101)?;
        let dst_rate = SampleRate::new(48_000)?;
        let source = make_sine_audio(src_rate, 4_410, 440.0, 880.0);

        let resampled = resample_stereo(&source, dst_rate)?;
        assert_eq!(resampled.sample_rate, dst_rate);
        assert_eq!(resampled.frames(), 4_800);
        let mid = &resampled.left[256..4_800 - 256];
        let amp = dft_amplitude(mid, dst_rate.as_f64(), 440.0);
        assert!(
            (amp - 0.8).abs() < 0.05,
            "互质采样率 Sinc 回退幅度异常: {amp}"
        );
        Ok(())
    }
}
