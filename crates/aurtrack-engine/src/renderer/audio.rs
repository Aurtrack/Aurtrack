use aurtrack_core::{Frame, SampleRate, StereoSliceMut};
use aurtrack_doc::FadeCurve;
use aurtrack_media::hermite4_sample;

use crate::session::ScheduledAudioClip;

/// 预计算单个片段的外包络淡入/淡出参数，避免内循环重复除法与边界钳制。
struct FadeParams {
    has_fades: bool,
    fade_in: u64,
    fade_out: u64,
    fade_out_start: u64,
    fade_in_denom: f32,
    fade_out_denom: f32,
}

impl FadeParams {
    #[inline]
    fn from_clip(clip: &ScheduledAudioClip, clip_len: u64) -> Self {
        let has_fades = clip.fade_in_frames > 0 || clip.fade_out_frames > 0;
        let fade_in = clip.fade_in_frames.min(clip_len);
        let fade_out = clip.fade_out_frames.min(clip_len);
        Self {
            has_fades,
            fade_in,
            fade_out,
            fade_out_start: clip_len - fade_out,
            fade_in_denom: fade_in.max(1) as f32,
            fade_out_denom: fade_out.max(1) as f32,
        }
    }

    #[inline]
    fn evaluate(&self, clip: &ScheduledAudioClip, rel: u64, clip_len: u64) -> f32 {
        if !self.has_fades {
            return 1.0_f32;
        }
        let mut fade_gain = 1.0_f32;
        if rel < self.fade_in {
            fade_gain *= clip
                .fade_in_curve
                .evaluate((rel as f32) / self.fade_in_denom);
        }
        if self.fade_out > 0 && rel >= self.fade_out_start {
            let remaining = clip_len.saturating_sub(1).saturating_sub(rel);
            fade_gain *= clip
                .fade_out_curve
                .evaluate((remaining as f32) / self.fade_out_denom);
        }
        fade_gain
    }
}

/// 将与当前子段重叠的立体声音频素材片段累加到轨道工作缓冲中（零堆分配）。
pub(crate) fn mix_audio_clips(
    clips: &[ScheduledAudioClip],
    sample_rate: SampleRate,
    seg_start: Frame,
    mut output: StereoSliceMut<'_>,
) {
    let valid_len = output.frames();
    if valid_len == 0 {
        return;
    }
    let (dst_left, dst_right) = output.channels_mut();
    let seg_end = seg_start.saturating_add(Frame(valid_len as i64));

    for clip in clips {
        if clip.start_frame >= seg_end {
            break;
        }
        if clip.end_frame <= seg_start {
            continue;
        }
        let overlap_start = seg_start.max(clip.start_frame);
        let overlap_end = seg_end.min(clip.end_frame);
        let dst_offset = (overlap_start.as_i64() - seg_start.as_i64()) as usize;
        let count = ((overlap_end.as_i64() - overlap_start.as_i64()).max(0) as usize)
            .min(valid_len.saturating_sub(dst_offset));
        if count == 0 {
            continue;
        }

        let is_unity = !clip.reversed && (clip.effective_rate - 1.0).abs() <= 1e-6;
        if clip.loop_period_frames.is_none() && is_unity {
            mix_audio_clip_unity(clip, overlap_start, dst_offset, count, dst_left, dst_right);
        } else {
            mix_audio_clip_general(
                clip,
                sample_rate,
                is_unity,
                overlap_start,
                dst_offset,
                count,
                dst_left,
                dst_right,
            );
        }
    }
}

/// 非循环单位倍速正向回放快路径：直接整数索引读取，保持既有工程逐位一致。
fn mix_audio_clip_unity(
    clip: &ScheduledAudioClip,
    overlap_start: Frame,
    dst_offset: usize,
    count: usize,
    dst_left: &mut [f32],
    dst_right: &mut [f32],
) {
    let src_base = clip
        .source_offset
        .saturating_add((overlap_start.as_i64() - clip.start_frame.as_i64()) as usize);
    let audio_frames = clip.audio.frames();
    if src_base >= audio_frames {
        return;
    }
    let copy_len = count.min(audio_frames - src_base);
    let gain = clip.gain;
    let src_l = &clip.audio.left[src_base..src_base + copy_len];
    let src_r = &clip.audio.right[src_base..src_base + copy_len];
    if clip.fade_in_frames == 0 && clip.fade_out_frames == 0 {
        for i in 0..copy_len {
            dst_left[dst_offset + i] += src_l[i] * gain;
            dst_right[dst_offset + i] += src_r[i] * gain;
        }
        return;
    }

    let clip_len = clip
        .end_frame
        .as_i64()
        .saturating_sub(clip.start_frame.as_i64())
        .max(0) as u64;
    if clip_len == 0 {
        return;
    }
    let rel_base = (overlap_start.as_i64() - clip.start_frame.as_i64()) as u64;
    let fades = FadeParams::from_clip(clip, clip_len);
    for i in 0..copy_len {
        let rel = rel_base + i as u64;
        let fade_gain = fades.evaluate(clip, rel, clip_len);
        dst_left[dst_offset + i] += src_l[i] * gain * fade_gain;
        dst_right[dst_offset + i] += src_r[i] * gain * fade_gain;
    }
}

/// 循环、倒放或非单位倍速通用路径（零堆分配）：支持非破坏循环、内部接缝微淡变去爆音与 4 点 Hermite 插值。
#[allow(clippy::too_many_arguments)]
fn mix_audio_clip_general(
    clip: &ScheduledAudioClip,
    sample_rate: SampleRate,
    is_unity: bool,
    overlap_start: Frame,
    dst_offset: usize,
    count: usize,
    dst_left: &mut [f32],
    dst_right: &mut [f32],
) {
    let audio_frames = clip.audio.frames();
    if audio_frames == 0 || clip.source_offset >= audio_frames {
        return;
    }
    let clip_len = clip
        .end_frame
        .as_i64()
        .saturating_sub(clip.start_frame.as_i64())
        .max(0) as u64;
    if clip_len == 0 {
        return;
    }

    let loop_period = clip.loop_period_frames.filter(|&p| p > 0);
    let declick_frames = loop_period.map_or(0, |p| compute_loop_declick_frames(sample_rate, p));
    let rate = clip.effective_rate;
    let audio_limit = audio_frames as f64;
    let src_offset_f64 = clip.source_offset as f64;
    let span_frames = loop_period.unwrap_or(clip_len);
    let span = if clip.reversed {
        let s = ((span_frames as f64) * rate)
            .min((audio_frames.saturating_sub(clip.source_offset)) as f64);
        if s <= 0.0 {
            return;
        }
        s
    } else {
        0.0
    };

    let rel_base = (overlap_start.as_i64() - clip.start_frame.as_i64()) as u64;
    let gain = clip.gain;
    let fades = FadeParams::from_clip(clip, clip_len);

    for i in 0..count {
        let rel = rel_base + i as u64;
        let (local_pos, declick_gain) = match loop_period {
            Some(period) => {
                let pos = rel % period;
                let dg = evaluate_loop_declick(rel, pos, period, clip_len, declick_frames);
                (pos, dg)
            },
            None => (rel, 1.0_f32),
        };

        let Some((sample_l, sample_r)) = read_clip_sample(
            clip,
            is_unity,
            local_pos,
            audio_frames,
            audio_limit,
            src_offset_f64,
            rate,
            span,
        ) else {
            continue;
        };

        let env = fades.evaluate(clip, rel, clip_len) * declick_gain;
        dst_left[dst_offset + i] += sample_l * gain * env;
        dst_right[dst_offset + i] += sample_r * gain * env;
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn read_clip_sample(
    clip: &ScheduledAudioClip,
    is_unity: bool,
    local_pos: u64,
    audio_frames: usize,
    audio_limit: f64,
    src_offset_f64: f64,
    rate: f64,
    span: f64,
) -> Option<(f32, f32)> {
    if is_unity {
        let off = usize::try_from(local_pos).ok()?;
        let src_idx = clip.source_offset.checked_add(off)?;
        if src_idx >= audio_frames {
            return None;
        }
        return Some((clip.audio.left[src_idx], clip.audio.right[src_idx]));
    }
    let src_pos = if clip.reversed {
        let rev_pos = span - 1.0 - (local_pos as f64) * rate;
        if rev_pos < 0.0 {
            return None;
        }
        src_offset_f64 + rev_pos
    } else {
        src_offset_f64 + (local_pos as f64) * rate
    };
    if src_pos < 0.0 || src_pos >= audio_limit {
        return None;
    }
    Some((
        hermite4_sample(&clip.audio.left, src_pos),
        hermite4_sample(&clip.audio.right, src_pos),
    ))
}

/// 计算约 2 ms 的循环接缝微淡变帧数，钳制在 `1..=period/4`（周期过短返回 `0` 表示停用）。
#[inline]
fn compute_loop_declick_frames(sample_rate: SampleRate, period: u64) -> u64 {
    let max_declick = period / 4;
    if max_declick == 0 {
        return 0;
    }
    let target = (sample_rate.as_f64() * 0.002).round().max(1.0) as u64;
    target.clamp(1, max_declick)
}

/// 在循环片段的内部回绕接缝处应用等功率微淡入/微淡出，外边界保持由片段外包络全权控制。
#[inline]
fn evaluate_loop_declick(
    rel: u64,
    local_pos: u64,
    period: u64,
    clip_len: u64,
    declick_frames: u64,
) -> f32 {
    if declick_frames == 0 || period < declick_frames.saturating_mul(2) {
        return 1.0_f32;
    }
    let iter_index = rel / period;
    let denom = declick_frames as f32;
    let mut gain = 1.0_f32;
    if iter_index > 0 && local_pos < declick_frames {
        gain *= FadeCurve::EqualPower.evaluate((local_pos as f32) / denom);
    }
    let next_iter_start = (rel - local_pos).saturating_add(period);
    if next_iter_start < clip_len && local_pos >= period - declick_frames {
        let remaining = period.saturating_sub(1).saturating_sub(local_pos);
        gain *= FadeCurve::EqualPower.evaluate((remaining as f32) / denom);
    }
    gain
}
