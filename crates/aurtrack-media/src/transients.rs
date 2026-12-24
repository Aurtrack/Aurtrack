use crate::DecodedAudio;

/// 静音判定阈值（低于该绝对幅值时直接返回空瞬态列表）。
const SILENCE_THRESHOLD: f32 = 1e-4;
/// 自适应局部中位数阈值窗口半径（单位：hop，±10 约 100 ms）。
const MEDIAN_RADIUS_HOPS: usize = 10;

/// 从音频素材中检测到的单个瞬态起始点（采样帧位置与归一化相对强度 `0.15..=1.0`）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransientSlice {
    pub frame: u64,
    pub peak: f32,
}

impl TransientSlice {
    /// 构造一个瞬态起始点描述。
    pub const fn new(frame: u64, peak: f32) -> Self {
        Self { frame, peak }
    }
}

/// 基于高频加权能量包络与半波整流增量（Flux）检测音频中的瞬态起始点。
///
/// - `sensitivity`：`0.0..=1.0`（非有限值回退 `0.55`），越大越容易检出弱音/鬼音
/// - `min_gap_ms`：`20.0..=500.0` ms（非有限值回退 `80.0`），小于该间隔的双触发保留更强一击
pub fn detect_transients(
    audio: &DecodedAudio,
    sensitivity: f32,
    min_gap_ms: f64,
) -> Vec<TransientSlice> {
    let total = audio.frames();
    if total == 0 {
        return Vec::new();
    }
    let sens = finite_f32(sensitivity, 0.55).clamp(0.0, 1.0);
    let gap_ms = (if min_gap_ms.is_finite() {
        min_gap_ms
    } else {
        80.0
    })
    .clamp(20.0, 500.0);

    let mut mono = Vec::with_capacity(total);
    let mut max_abs = 0.0_f32;
    for (&l, &r) in audio.left[..total].iter().zip(&audio.right[..total]) {
        let m = f32::midpoint(finite_f32(l, 0.0), finite_f32(r, 0.0));
        max_abs = max_abs.max(m.abs());
        mono.push(m);
    }
    if max_abs < SILENCE_THRESHOLD {
        return Vec::new();
    }

    let sr = audio.sample_rate.as_f64();
    let hop = ((sr * 0.005).round() as usize).clamp(64, 512);
    let win = hop * 2;
    let flux = compute_onset_flux(&mono, hop, win);
    let global_max = flux.iter().copied().fold(0.0_f32, f32::max);
    if global_max <= 0.0 {
        return Vec::new();
    }

    let candidates = pick_candidates(&mono, &flux, hop, win, sens, global_max);
    let min_gap_frames = (gap_ms * 0.001 * sr).round().max(1.0) as u64;
    finalize_slices(candidates, min_gap_frames)
}

fn finite_f32(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn compute_onset_flux(mono: &[f32], hop: usize, win: usize) -> Vec<f32> {
    let num_hops = mono.len().div_ceil(hop);
    let mut flux = Vec::with_capacity(num_hops);
    let mut prev_env = 0.0_f32;
    for k in 0..num_hops {
        let start = k * hop;
        let end = (start + win).min(mono.len());
        let (mut energy, mut hf_energy) = (0.0_f32, 0.0_f32);
        for i in start..end {
            let cur = mono[i];
            let diff = cur - if i > 0 { mono[i - 1] } else { 0.0 };
            energy += cur * cur;
            hf_energy += diff * diff;
        }
        let env = ((energy + 0.5 * hf_energy) / (end - start) as f32).sqrt();
        // 第 0 帧保留原始包络（prev_env = 0.0），确保从第 0 采样起音的鼓点也能被检出。
        flux.push((env - prev_env).max(0.0));
        prev_env = env;
    }
    flux
}

fn pick_candidates(
    mono: &[f32],
    flux: &[f32],
    hop: usize,
    win: usize,
    sensitivity: f32,
    global_max: f32,
) -> Vec<(u64, f32, f32)> {
    let global_floor = global_max * (0.04 + (1.0 - sensitivity) * 0.36);
    let multiplier = 3.2 - sensitivity * 2.1;
    let mut scratch = Vec::with_capacity(MEDIAN_RADIUS_HOPS * 2 + 1);
    let mut out = Vec::new();
    for (k, &val) in flux.iter().enumerate() {
        let is_peak = (k == 0 || val >= flux[k - 1]) && (k + 1 >= flux.len() || val >= flux[k + 1]);
        if !is_peak {
            continue;
        }
        let lo = k.saturating_sub(MEDIAN_RADIUS_HOPS);
        let hi = (k + MEDIAN_RADIUS_HOPS).min(flux.len() - 1);
        scratch.clear();
        scratch.extend_from_slice(&flux[lo..=hi]);
        scratch.sort_by(f32::total_cmp);
        if val <= scratch[scratch.len() / 2] * multiplier + global_floor {
            continue;
        }
        let (frame, local_peak) = refine_onset(mono, k, hop, win);
        out.push((frame as u64, val, local_peak));
    }
    out
}

fn refine_onset(mono: &[f32], hop_idx: usize, hop: usize, win: usize) -> (usize, f32) {
    let win_start = hop_idx * hop;
    let win_end = (win_start + win).min(mono.len());
    let (mut win_peak, mut peak_idx) = (0.0_f32, win_start);
    for (idx, &sample) in mono[win_start..win_end].iter().enumerate() {
        let amp = sample.abs();
        if amp > win_peak {
            win_peak = amp;
            peak_idx = win_start + idx;
        }
    }
    let search_start = hop_idx.saturating_sub(1) * hop;
    let frame = (search_start..=peak_idx)
        .find(|&idx| mono[idx].abs() >= 0.2 * win_peak)
        .unwrap_or(win_start);
    let peak_end = (frame + win).min(mono.len());
    let local_peak = mono[frame..peak_end]
        .iter()
        .fold(0.0_f32, |a, &s| a.max(s.abs()));
    (frame, local_peak)
}

fn finalize_slices(
    mut candidates: Vec<(u64, f32, f32)>,
    min_gap_frames: u64,
) -> Vec<TransientSlice> {
    candidates.sort_by_key(|c| c.0);
    let mut accepted: Vec<(u64, f32, f32)> = Vec::with_capacity(candidates.len());
    for cand in candidates {
        if let Some(last) = accepted.last_mut()
            && cand.0.saturating_sub(last.0) < min_gap_frames
        {
            if cand.1 > last.1 {
                *last = cand;
            }
            continue;
        }
        accepted.push(cand);
    }
    let max_peak = accepted.iter().fold(0.0_f32, |acc, c| acc.max(c.2));
    accepted
        .iter()
        .map(|&(frame, _, local_peak)| {
            let ratio = if max_peak > 0.0 {
                local_peak / max_peak
            } else {
                0.0
            };
            TransientSlice::new(frame, (0.15 + 0.85 * ratio).clamp(0.15, 1.0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use aurtrack_core::SampleRate;

    use super::*;
    use crate::{MediaError, hash_bytes};

    fn make_audio(sr: u32, samples: Vec<f32>) -> Result<DecodedAudio, MediaError> {
        let hash = hash_bytes(b"transient");
        DecodedAudio::new(SampleRate::new(sr)?, samples.clone(), samples, hash)
    }

    fn add_hit(buf: &mut [f32], start_ms: f64, amp: f32, sr: f64) {
        let start = (start_ms * 0.001 * sr).round() as usize;
        let len = (0.08 * sr) as usize;
        for i in 0..len {
            let idx = start + i;
            if idx >= buf.len() {
                break;
            }
            let t = i as f32 / sr as f32;
            let tone = (TAU * 220.0 * t).cos() + 0.6 * (TAU * 1_650.0 * t).cos();
            buf[idx] += amp * (-t * 45.0).exp() * (tone / 1.6);
        }
    }

    #[test]
    fn silence_and_empty_audio_return_empty() -> Result<(), MediaError> {
        let empty = make_audio(48_000, Vec::new())?;
        let silent = make_audio(48_000, vec![0.0; 48_000])?;
        assert_eq!(detect_transients(&empty, 0.55, 80.0).len(), 0);
        assert_eq!(detect_transients(&silent, 0.8, 80.0).len(), 0);
        Ok(())
    }

    #[test]
    fn detects_four_percussive_hits_including_frame_zero_with_peak_order() -> Result<(), MediaError>
    {
        let mut buf = vec![0.0_f32; 96_000];
        let hits = [(0.0, 1.0_f32), (500.0, 0.5), (1_000.0, 0.8), (1_500.0, 0.3)];
        for (ms, amp) in hits {
            add_hit(&mut buf, ms, amp, 48_000.0);
        }
        let slices = detect_transients(&make_audio(48_000, buf)?, 0.55, 80.0);
        assert_eq!(slices.len(), 4, "应检出全部 4 个鼓点: {slices:?}");
        for (slice, (expected_ms, _)) in slices.iter().zip(hits) {
            let expected = (expected_ms * 48.0).round() as u64;
            assert!(slice.frame.abs_diff(expected) <= 720);
            assert!((0.15..=1.0).contains(&slice.peak));
        }
        assert!((slices[0].peak - 1.0).abs() < 1e-6);
        assert!(slices[0].peak > slices[2].peak && slices[2].peak > slices[1].peak);
        assert!(slices[1].peak > slices[3].peak);
        Ok(())
    }

    #[test]
    fn min_gap_merges_close_double_triggers_keeping_stronger() -> Result<(), MediaError> {
        let mut buf = vec![0.0_f32; 48_000];
        add_hit(&mut buf, 200.0, 0.45, 48_000.0);
        add_hit(&mut buf, 240.0, 1.0, 48_000.0);
        let audio = make_audio(48_000, buf)?;
        let merged = detect_transients(&audio, 0.6, 80.0);
        assert_eq!(merged.len(), 1);
        assert!(merged[0].frame.abs_diff((240.0 * 48.0) as u64) <= 720);
        assert_eq!(detect_transients(&audio, 0.6, 20.0).len(), 2);
        Ok(())
    }

    #[test]
    fn sensitivity_controls_ghost_hit_detection() -> Result<(), MediaError> {
        let mut buf = vec![0.0_f32; 96_000];
        for (ms, amp) in [(0.0, 1.0), (500.0, 0.16), (1_000.0, 1.0), (1_500.0, 0.16)] {
            add_hit(&mut buf, ms, amp, 48_000.0);
        }
        let audio = make_audio(48_000, buf)?;
        assert_eq!(detect_transients(&audio, 0.1, 80.0).len(), 2);
        assert_eq!(detect_transients(&audio, 0.9, 80.0).len(), 4);
        Ok(())
    }
}
