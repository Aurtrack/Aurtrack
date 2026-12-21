use std::f64::consts::TAU;

use crate::{DecodedAudio, MediaError};

/// 允许的最小播放倍速（对应时长放大 4 倍）。
pub const MIN_PLAYBACK_RATE: f64 = 0.25;
/// 允许的最大播放倍速（对应时长压缩至 1/4）。
pub const MAX_PLAYBACK_RATE: f64 = 4.0;
/// 允许的最低移调半音数（-2 个八度）。
pub const MIN_PITCH_SEMITONES: f64 = -24.0;
/// 允许的最高移调半音数（+2 个八度）。
pub const MAX_PITCH_SEMITONES: f64 = 24.0;

const MIN_RESAMPLE_RATIO: f64 = 0.0625;
const MAX_RESAMPLE_RATIO: f64 = 16.0;
const MIN_WSOLA_SCALE: f64 = 0.125;
const MAX_WSOLA_SCALE: f64 = 8.0;

/// 在非整数采样位置 `pos` 处执行 4 点 Catmull-Rom / 三次 Hermite 插值。
///
/// 零堆分配、纯安全边界钳制，可直接供音频实时线程复用；
/// 输入为空或 `pos` 非有限值时安全返回 `0.0`。
#[inline]
pub fn hermite4_sample(samples: &[f32], pos: f64) -> f32 {
    if samples.is_empty() || !pos.is_finite() {
        return 0.0;
    }
    let last = samples.len() - 1;
    let clamped = pos.clamp(0.0, last as f64);
    let i1 = clamped.floor() as usize;
    let frac = clamped - i1 as f64;

    let y0 = f64::from(samples[i1.saturating_sub(1)]);
    let y1 = f64::from(samples[i1]);
    let y2 = f64::from(samples[(i1 + 1).min(last)]);
    let y3 = f64::from(samples[(i1 + 2).min(last)]);

    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    (y1 + frac * (c1 + frac * (c2 + frac * c3))) as f32
}

/// 按 `rate_ratio` 对立体声音频执行 4 点 Hermite 重采样（保持 `sample_rate` 不变）。
///
/// `rate_ratio > 1.0` 加快播放并缩短帧数，`rate_ratio < 1.0` 放慢播放并拉长帧数。
pub fn resample_hermite_stereo(
    src: &DecodedAudio,
    rate_ratio: f64,
) -> Result<DecodedAudio, MediaError> {
    validate_stereo(src)?;
    validate_range(
        "重采样倍速",
        rate_ratio,
        MIN_RESAMPLE_RATIO,
        MAX_RESAMPLE_RATIO,
    )?;
    if src.left.is_empty() || (rate_ratio - 1.0).abs() <= 1e-9 {
        return Ok(src.clone());
    }

    let out_frames = ((src.left.len() as f64) / rate_ratio).round().max(1.0) as usize;
    let mut out_left = Vec::with_capacity(out_frames);
    let mut out_right = Vec::with_capacity(out_frames);
    for out_idx in 0..out_frames {
        let pos = out_idx as f64 * rate_ratio;
        out_left.push(hermite4_sample(&src.left, pos));
        out_right.push(hermite4_sample(&src.right, pos));
    }
    DecodedAudio::new(src.sample_rate, out_left, out_right, src.hash.clone())
}

/// 基于纯安全 WSOLA（波形相似性重叠相加）的立体声保调时间伸缩。
///
/// `time_scale = 输出时长 / 输入时长`（范围 `[0.125, 8.0]`），
/// `2.0` 拉长至 2 倍时长、`0.5` 缩短至一半时长且均保持原音高。
pub fn time_stretch_wsola_stereo(
    src: &DecodedAudio,
    time_scale: f64,
) -> Result<DecodedAudio, MediaError> {
    validate_stereo(src)?;
    validate_range(
        "WSOLA 时间伸缩系数",
        time_scale,
        MIN_WSOLA_SCALE,
        MAX_WSOLA_SCALE,
    )?;
    let in_frames = src.left.len();
    if in_frames == 0 || (time_scale - 1.0).abs() <= 1e-4 {
        return Ok(src.clone());
    }
    if in_frames < 8 {
        return resample_hermite_stereo(src, 1.0 / time_scale);
    }

    let sr = src.sample_rate.as_f64();
    let base_win = ((sr * 0.040).round() as usize).clamp(256, 4_096);
    let win_len = if in_frames >= base_win {
        base_win & !1
    } else {
        ((in_frames / 2) & !1).max(4)
    };
    let hop_out = win_len / 2;
    let search_radius = ((sr * 0.010).round() as usize).clamp(32_usize.min(hop_out), hop_out);
    let out_frames = ((in_frames as f64) * time_scale).round().max(1.0) as usize;
    let max_in = in_frames - win_len;

    let window: Vec<f32> = (0..win_len)
        .map(|i| (0.5 * (1.0 - (TAU * i as f64 / win_len as f64).cos())) as f32)
        .collect();
    let mono: Vec<f32> = src
        .left
        .iter()
        .zip(&src.right)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();

    let (mut out_left, mut out_right, mut weight_acc) = (
        vec![0.0_f32; out_frames],
        vec![0.0_f32; out_frames],
        vec![0.0_f32; out_frames],
    );
    let mut prev_in = 0_usize;

    for step in 0..out_frames.div_ceil(hop_out) {
        let out_pos = step * hop_out;
        let best_in = if step == 0 {
            0
        } else {
            let nominal_in = ((out_pos as f64) / time_scale).round() as isize;
            let center = nominal_in.clamp(0, max_in as isize) as usize;
            find_best_wsola_offset(
                &mono,
                prev_in + hop_out,
                center,
                search_radius,
                max_in,
                hop_out,
            )
        };
        let copy_len = win_len.min(out_frames - out_pos);
        for i in 0..copy_len {
            let w = window[i];
            out_left[out_pos + i] += src.left[best_in + i] * w;
            out_right[out_pos + i] += src.right[best_in + i] * w;
            weight_acc[out_pos + i] += w;
        }
        prev_in = best_in;
    }

    for ((l, r), &w) in out_left.iter_mut().zip(&mut out_right).zip(&weight_acc) {
        if w > 1e-4 {
            let inv = 1.0 / w;
            *l *= inv;
            *r *= inv;
        }
    }
    DecodedAudio::new(src.sample_rate, out_left, out_right, src.hash.clone())
}

/// 面向播放引擎的保调变速、独立移调与倒放组合变换入口。
///
/// 先按 `pitch_ratio = 2^(semitones/12)` 重采样移调，再按 `pitch_ratio / playback_rate`
/// 执行 WSOLA 精确恢复或缩放时长，最后按需反转左右声道实现倒放。
pub fn transform_audio_preserve_pitch(
    src: &DecodedAudio,
    playback_rate: f64,
    pitch_semitones: f64,
    reversed: bool,
) -> Result<DecodedAudio, MediaError> {
    validate_stereo(src)?;
    validate_range(
        "播放倍速",
        playback_rate,
        MIN_PLAYBACK_RATE,
        MAX_PLAYBACK_RATE,
    )?;
    validate_range(
        "移调半音",
        pitch_semitones,
        MIN_PITCH_SEMITONES,
        MAX_PITCH_SEMITONES,
    )?;
    if src.left.is_empty() {
        return Ok(src.clone());
    }

    let pitch_ratio = 2.0_f64.powf(pitch_semitones / 12.0);
    let pitched = resample_hermite_stereo(src, pitch_ratio)?;
    let expected_out = ((src.left.len() as f64) / playback_rate).round().max(1.0) as usize;
    let exact_scale = expected_out as f64 / pitched.left.len() as f64;

    let mut out = if (MIN_WSOLA_SCALE..=MAX_WSOLA_SCALE).contains(&exact_scale) {
        time_stretch_wsola_stereo(&pitched, exact_scale)?
    } else {
        // 极端倍速与极端移调叠加时（总缩放超出 0.125..=8.0），拆分为两级 WSOLA。
        let mid = time_stretch_wsola_stereo(&pitched, exact_scale.sqrt())?;
        let stage2 = expected_out as f64 / mid.left.len() as f64;
        time_stretch_wsola_stereo(&mid, stage2)?
    };
    if reversed {
        out.left.reverse();
        out.right.reverse();
    }
    Ok(out)
}

fn validate_stereo(src: &DecodedAudio) -> Result<(), MediaError> {
    if src.left.len() == src.right.len() {
        return Ok(());
    }
    Err(MediaError::ChannelLengthMismatch {
        left: src.left.len(),
        right: src.right.len(),
    })
}

fn validate_range(name: &str, value: f64, min: f64, max: f64) -> Result<(), MediaError> {
    if value.is_finite() && (min..=max).contains(&value) {
        return Ok(());
    }
    Err(MediaError::InvalidParameter(format!(
        "{name} {value} 超出允许范围 [{min}, {max}]"
    )))
}

fn find_best_wsola_offset(
    mono: &[f32],
    nat_pos: usize,
    center: usize,
    search_radius: usize,
    max_in: usize,
    cmp_len: usize,
) -> usize {
    let tmpl_energy: f64 = (0..cmp_len)
        .step_by(2)
        .map(|o| f64::from(mono[nat_pos + o]).powi(2))
        .sum();
    if tmpl_energy <= 1e-12 {
        return center;
    }

    let start = center.saturating_sub(search_radius);
    let end = center.saturating_add(search_radius).min(max_in);
    let (mut best_in, mut best_score) = (center, f64::NEG_INFINITY);

    for cand in start..=end {
        let (mut dot, mut cand_energy) = (0.0_f64, 0.0_f64);
        for off in (0..cmp_len).step_by(2) {
            let (t, c) = (f64::from(mono[nat_pos + off]), f64::from(mono[cand + off]));
            dot += t * c;
            cand_energy += c * c;
        }
        if cand_energy <= 1e-12 {
            continue;
        }
        let score = dot / (tmpl_energy * cand_energy).sqrt();
        let better = score > best_score + 1e-12
            || ((score - best_score).abs() <= 1e-12
                && cand.abs_diff(center) < best_in.abs_diff(center));
        if better {
            best_score = score;
            best_in = cand;
        }
    }
    best_in
}

#[cfg(test)]
mod tests {
    use aurtrack_core::SampleRate;

    use super::*;
    use crate::hash_bytes;

    fn make_sine_stereo(rate: SampleRate, frames: usize, freq_hz: f64) -> DecodedAudio {
        let sr = rate.as_f64();
        let left = (0..frames)
            .map(|i| (0.8 * (TAU * freq_hz * i as f64 / sr).sin()) as f32)
            .collect();
        let right = (0..frames)
            .map(|i| (0.6 * (TAU * freq_hz * i as f64 / sr).sin()) as f32)
            .collect();
        DecodedAudio {
            sample_rate: rate,
            left,
            right,
            hash: hash_bytes(b"stretch-sine"),
        }
    }

    fn estimate_zero_crossing_freq(samples: &[f32], sample_rate: f64) -> f64 {
        let trim = samples.len() / 10;
        let slice = &samples[trim..samples.len().saturating_sub(trim)];
        let (mut first, mut last, mut count) = (None, 0.0_f64, 0_usize);
        for (idx, pair) in slice.windows(2).enumerate() {
            let (y0, y1) = (f64::from(pair[0]), f64::from(pair[1]));
            if y0 <= 0.0 && y1 > 0.0 {
                let cross = idx as f64 + (-y0 / (y1 - y0));
                if first.is_none() {
                    first = Some(cross);
                }
                last = cross;
                count += 1;
            }
        }
        match first {
            Some(s) if count >= 2 && last > s => (count - 1) as f64 * sample_rate / (last - s),
            _ => 0.0,
        }
    }

    #[test]
    fn hermite4_exact_at_integers_smooth_on_sine_and_safe_on_bounds() {
        let sr = 48_000.0;
        let sine: Vec<f32> = (0..256)
            .map(|i| (TAU * 440.0 * i as f64 / sr).sin() as f32)
            .collect();
        for (idx, &expected) in sine.iter().enumerate() {
            assert!((hermite4_sample(&sine, idx as f64) - expected).abs() < 1e-6);
        }
        let mid_expected = (TAU * 440.0 * 40.5 / sr).sin() as f32;
        assert!((hermite4_sample(&sine, 40.5) - mid_expected).abs() < 1e-4);

        assert!(hermite4_sample(&[], 0.5).abs() < 1e-7);
        assert!(hermite4_sample(&sine, f64::NAN).abs() < 1e-7);
        assert!(hermite4_sample(&sine, f64::INFINITY).abs() < 1e-7);
        assert!((hermite4_sample(&sine, -5.0) - sine[0]).abs() < 1e-6);
        assert!((hermite4_sample(&sine, 9_999.0) - sine[255]).abs() < 1e-6);
    }

    #[test]
    fn resample_hermite_doubles_freq_at_2x_and_preserves_length_at_1x() -> Result<(), MediaError> {
        let sr = SampleRate::new(48_000)?;
        let src = make_sine_stereo(sr, 24_000, 440.0);

        let same = resample_hermite_stereo(&src, 1.0)?;
        assert_eq!(same.frames(), 24_000);
        assert_eq!(same, src);

        let fast = resample_hermite_stereo(&src, 2.0)?;
        assert_eq!(fast.sample_rate, sr);
        assert_eq!(fast.frames(), 12_000);
        let freq = estimate_zero_crossing_freq(&fast.left, sr.as_f64());
        assert!(
            (freq - 880.0).abs() / 880.0 < 0.01,
            "2x 重采样频率异常: {freq}"
        );
        assert!(resample_hermite_stereo(&src, 0.0).is_err());
        assert!(resample_hermite_stereo(&src, f64::NAN).is_err());
        Ok(())
    }

    #[test]
    fn wsola_preserves_pitch_at_1_5x_and_0_75x() -> Result<(), MediaError> {
        let sr = SampleRate::new(48_000)?;
        let src = make_sine_stereo(sr, 48_000, 440.0);

        for (scale, expected_frames) in [(1.5, 72_000_usize), (0.75, 36_000_usize)] {
            let stretched = time_stretch_wsola_stereo(&src, scale)?;
            assert!(stretched.frames().abs_diff(expected_frames) <= 2);
            let freq_l = estimate_zero_crossing_freq(&stretched.left, sr.as_f64());
            let freq_r = estimate_zero_crossing_freq(&stretched.right, sr.as_f64());
            assert!(
                (freq_l - 440.0).abs() / 440.0 < 0.03,
                "scale={scale} L={freq_l}"
            );
            assert!(
                (freq_r - 440.0).abs() / 440.0 < 0.03,
                "scale={scale} R={freq_r}"
            );
        }
        assert!(time_stretch_wsola_stereo(&src, 0.05).is_err());
        assert!(time_stretch_wsola_stereo(&src, 10.0).is_err());
        Ok(())
    }

    #[test]
    fn transform_preserve_pitch_shifts_octave_and_reverses_ramp() -> Result<(), MediaError> {
        let sr = SampleRate::new(48_000)?;
        let sine = make_sine_stereo(sr, 48_000, 440.0);
        let up_oct = transform_audio_preserve_pitch(&sine, 1.0, 12.0, false)?;
        assert_eq!(up_oct.frames(), sine.frames());
        let freq = estimate_zero_crossing_freq(&up_oct.left, sr.as_f64());
        assert!(
            (freq - 880.0).abs() / 880.0 < 0.03,
            "+12 半音频率异常: {freq}"
        );

        // 极端倍速与移调组合（总 WSOLA 缩放 16x）仍可安全完成且长度准确。
        let extreme =
            transform_audio_preserve_pitch(&make_sine_stereo(sr, 4_800, 440.0), 0.25, 24.0, false)?;
        assert_eq!(extreme.frames(), 19_200);

        let n = 1_024_usize;
        let ramp = DecodedAudio {
            sample_rate: sr,
            left: (0..n).map(|i| i as f32 / (n - 1) as f32).collect(),
            right: (0..n).map(|i| -(i as f32) / (n - 1) as f32).collect(),
            hash: hash_bytes(b"stretch-ramp"),
        };
        let rev = transform_audio_preserve_pitch(&ramp, 1.0, 0.0, true)?;
        assert_eq!(rev.frames(), n);
        assert!((rev.left[0] - 1.0).abs() < 1e-6 && rev.left[n - 1].abs() < 1e-6);
        assert!((rev.right[0] + 1.0).abs() < 1e-6 && rev.right[n - 1].abs() < 1e-6);
        assert!(transform_audio_preserve_pitch(&ramp, 0.1, 0.0, false).is_err());
        assert!(transform_audio_preserve_pitch(&ramp, 1.0, 30.0, false).is_err());
        Ok(())
    }
}
