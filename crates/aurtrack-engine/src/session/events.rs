use std::collections::BTreeMap;
use std::sync::Arc;

use aurtrack_core::{AssetId, Frame, SampleRate, TempoMap, Tick, Velocity, safe_clamp_f32};
use aurtrack_doc::{
    Clip, ClipContent, FadeCurve, MidiExpressionKind, MidiExpressionPoint, Note, Project, Track,
    TrackKind,
};
use aurtrack_media::{DecodedAudio, transform_audio_preserve_pitch};

use super::{ScheduledAudioClip, ScheduledExprKind, ScheduledMidiExpr, ScheduledNoteEvent};
use crate::{EngineError, LoadedMediaBank};

/// 编译期保调时间拉伸/移调结果缓存（按素材 ID 与标准化倍速/半音位模式去重复用）。
pub(super) type StretchCache = BTreeMap<(AssetId, u64, u64), Arc<DecodedAudio>>;

/// 单条轨道编译产出的音符、MIDI 表情与音频切片事件集合。
pub(super) struct CompiledTrackEvents {
    pub(super) note_events: Vec<ScheduledNoteEvent>,
    pub(super) midi_expr_events: Vec<ScheduledMidiExpr>,
    pub(super) audio_clips: Vec<ScheduledAudioClip>,
}

/// 将单条轨道上的 MIDI 音符、表情事件与音频切片按 `TempoMap` 换算为精确采样帧 `Frame(i64)` 并排序。
pub(super) fn compile_track_events(
    track: &Track,
    project: &Project,
    media: &LoadedMediaBank,
    tempo_map: &TempoMap,
    stretch_cache: &mut StretchCache,
) -> Result<CompiledTrackEvents, EngineError> {
    let mut note_events = Vec::new();
    let mut midi_expr_events = Vec::new();
    let mut audio_clips = Vec::new();
    let mut next_note_id = 1_u32;

    for clip in &track.clips {
        // 静音片段直接跳过：零 MIDI 音符、零表情事件、零音频采样，实时路径零开销。
        if clip.muted {
            continue;
        }
        match (track.kind, &clip.content) {
            (TrackKind::Midi, ClipContent::Midi { notes, cc_events }) => {
                compile_midi_clip(
                    clip,
                    notes,
                    cc_events,
                    tempo_map,
                    &mut next_note_id,
                    &mut note_events,
                    &mut midi_expr_events,
                );
            },
            (TrackKind::Audio, ClipContent::Audio { .. }) => {
                audio_clips.push(compile_audio_clip(
                    clip,
                    project,
                    media,
                    tempo_map,
                    stretch_cache,
                )?);
            },
            _ => {},
        }
    }

    // 同一采样帧上 `NoteOff`（is_note_on = false）严格先于 `NoteOn`（is_note_on = true），
    // 防止紧邻同音高音符的释音误杀新触发的音符。
    note_events.sort_by_key(|ev| (ev.frame, ev.is_note_on, ev.note_id));
    midi_expr_events.sort_by_key(|ev| ev.frame);
    audio_clips.sort_by_key(|clip| (clip.start_frame, clip.end_frame));
    if project.auto_crossfade {
        apply_auto_crossfades(&mut audio_clips);
    }
    Ok(CompiledTrackEvents {
        note_events,
        midi_expr_events,
        audio_clips,
    })
}

fn compile_midi_clip(
    clip: &Clip,
    notes: &[Note],
    cc_events: &[MidiExpressionPoint],
    tempo_map: &TempoMap,
    next_note_id: &mut u32,
    note_events: &mut Vec<ScheduledNoteEvent>,
    midi_expr_events: &mut Vec<ScheduledMidiExpr>,
) {
    if let Some(period) = clip.effective_loop_length()
        && period < clip.duration
    {
        let mut iter_start = Tick::ZERO;
        while iter_start < clip.duration {
            let iter_end = iter_start.saturating_add(period).min(clip.duration);
            let window_start = clip.start.saturating_add(iter_start);
            let window_end = clip.start.saturating_add(iter_end);
            collect_clip_notes(
                window_start,
                window_end,
                Some(period),
                notes,
                tempo_map,
                next_note_id,
                note_events,
            );
            collect_clip_midi_expr(
                window_start,
                window_end,
                Some(period),
                cc_events,
                tempo_map,
                midi_expr_events,
            );
            let next_iter = iter_start.saturating_add(period);
            if next_iter <= iter_start {
                break;
            }
            iter_start = next_iter;
        }
        return;
    }

    collect_clip_notes(
        clip.start,
        clip.end(),
        None,
        notes,
        tempo_map,
        next_note_id,
        note_events,
    );
    collect_clip_midi_expr(
        clip.start,
        clip.end(),
        None,
        cc_events,
        tempo_map,
        midi_expr_events,
    );
}

fn compile_audio_clip(
    clip: &Clip,
    project: &Project,
    media: &LoadedMediaBank,
    tempo_map: &TempoMap,
    stretch_cache: &mut StretchCache,
) -> Result<ScheduledAudioClip, EngineError> {
    let ClipContent::Audio {
        asset_id,
        source_offset_frames,
        gain,
        fade_in_frames,
        fade_out_frames,
        fade_in_curve,
        fade_out_curve,
        reversed,
        playback_rate,
        pitch_semitones,
        preserve_pitch,
    } = &clip.content
    else {
        return Err(EngineError::InvalidConfig(format!(
            "音频片段 `{}` 缺少有效音频载荷",
            clip.id
        )));
    };

    let Some(audio) = media.get(asset_id) else {
        return Err(EngineError::MissingAsset(asset_id.clone()));
    };
    let target_sample_rate = tempo_map.sample_rate();
    let start_frame = tempo_map.tick_to_frame(clip.start);
    let end_frame = tempo_map.tick_to_frame(clip.end());
    let clip_len = end_frame
        .as_i64()
        .saturating_sub(start_frame.as_i64())
        .max(0) as u64;
    let base_offset =
        scale_source_offset(*source_offset_frames, project, asset_id, target_sample_rate);
    let (resolved_audio, source_offset, effective_rate) = resolve_clip_audio(
        asset_id,
        audio,
        base_offset,
        *playback_rate,
        *pitch_semitones,
        *preserve_pitch,
        stretch_cache,
    )?;
    let (fade_in, fade_out) = clamp_fade_lengths(
        *fade_in_frames,
        *fade_out_frames,
        clip_len,
        project.sample_rate,
        target_sample_rate,
    );
    let loop_period_frames = clip
        .effective_loop_length()
        .filter(|&period| period < clip.duration)
        .and_then(|period| {
            let period_end = tempo_map.tick_to_frame(clip.start.saturating_add(period));
            let period_frames = period_end
                .as_i64()
                .saturating_sub(start_frame.as_i64())
                .max(0) as u64;
            (period_frames >= 1 && period_frames < clip_len).then_some(period_frames)
        });
    let linear_gain = safe_clamp_f32(gain.linear(), 0.0, aurtrack_core::Gain::MAX_LINEAR);

    Ok(ScheduledAudioClip {
        start_frame,
        end_frame,
        source_offset,
        gain: linear_gain,
        fade_in_frames: fade_in,
        fade_out_frames: fade_out,
        fade_in_curve: *fade_in_curve,
        fade_out_curve: *fade_out_curve,
        reversed: *reversed,
        effective_rate,
        loop_period_frames,
        audio: resolved_audio,
    })
}

/// 同轨相邻部分重叠音频片段自动应用等功率交叉淡变，保留更长的用户显式淡变并维持淡变总长不越界。
fn apply_auto_crossfades(audio_clips: &mut [ScheduledAudioClip]) {
    for idx in 0..audio_clips.len().saturating_sub(1) {
        let (head, tail) = audio_clips.split_at_mut(idx + 1);
        let prev = &mut head[idx];
        let next = &mut tail[0];
        if prev.end_frame <= next.start_frame {
            continue;
        }
        // 若任一片段完全包含另一片段，不强制覆盖其淡入/淡出包络。
        if next.start_frame <= prev.start_frame || next.end_frame <= prev.end_frame {
            continue;
        }

        let prev_len = prev
            .end_frame
            .as_i64()
            .saturating_sub(prev.start_frame.as_i64())
            .max(0) as u64;
        let next_len = next
            .end_frame
            .as_i64()
            .saturating_sub(next.start_frame.as_i64())
            .max(0) as u64;
        let overlap = prev
            .end_frame
            .as_i64()
            .saturating_sub(next.start_frame.as_i64())
            .max(0) as u64;
        let xfade = overlap.min(prev_len).min(next_len);
        if xfade == 0 {
            continue;
        }

        if xfade > prev.fade_out_frames {
            prev.fade_out_frames = xfade;
            prev.fade_out_curve = FadeCurve::EqualPower;
            let max_fade_in = prev_len.saturating_sub(prev.fade_out_frames);
            if prev.fade_in_frames > max_fade_in {
                prev.fade_in_frames = max_fade_in;
            }
        }
        if xfade > next.fade_in_frames {
            next.fade_in_frames = xfade;
            next.fade_in_curve = FadeCurve::EqualPower;
            let max_fade_out = next_len.saturating_sub(next.fade_in_frames);
            if next.fade_out_frames > max_fade_out {
                next.fade_out_frames = max_fade_out;
            }
        }
    }
}

fn resolve_clip_audio(
    asset_id: &AssetId,
    audio: &Arc<DecodedAudio>,
    base_offset: usize,
    playback_rate: f64,
    pitch_semitones: f64,
    preserve_pitch: bool,
    stretch_cache: &mut StretchCache,
) -> Result<(Arc<DecodedAudio>, usize, f64), EngineError> {
    if preserve_pitch && ((playback_rate - 1.0).abs() > 1e-4 || pitch_semitones.abs() > 1e-4) {
        let key = (
            asset_id.clone(),
            canonical_f64_bits(playback_rate),
            canonical_f64_bits(pitch_semitones),
        );
        let stretched = if let Some(cached) = stretch_cache.get(&key) {
            Arc::clone(cached)
        } else {
            // 统一传入 `reversed = false`，由音频线程切片倒序逻辑处理，保证裁剪/拆分片段原地倒放。
            let transformed =
                transform_audio_preserve_pitch(audio, playback_rate, pitch_semitones, false)?;
            let arc = Arc::new(transformed);
            stretch_cache.insert(key, Arc::clone(&arc));
            arc
        };
        let scaled_offset = ((base_offset as f64) / playback_rate).round().max(0.0) as usize;
        return Ok((stretched, scaled_offset, 1.0));
    }

    let raw_rate = playback_rate * 2.0_f64.powf(pitch_semitones / 12.0);
    let effective_rate = if raw_rate.is_finite() && raw_rate > 0.0 {
        raw_rate
    } else {
        1.0
    };
    Ok((Arc::clone(audio), base_offset, effective_rate))
}

#[inline]
fn canonical_f64_bits(value: f64) -> u64 {
    if value == 0.0 {
        0.0_f64.to_bits()
    } else {
        value.to_bits()
    }
}

fn collect_clip_notes(
    window_start: Tick,
    window_end: Tick,
    max_rel_tick: Option<Tick>,
    notes: &[Note],
    tempo_map: &TempoMap,
    next_note_id: &mut u32,
    out: &mut Vec<ScheduledNoteEvent>,
) {
    for note in notes {
        if note.start < Tick::ZERO {
            continue;
        }
        if let Some(period) = max_rel_tick
            && note.start >= period
        {
            continue;
        }
        let abs_start = window_start.saturating_add(note.start);
        if abs_start >= window_end {
            continue;
        }
        let abs_end = abs_start.saturating_add(note.duration).min(window_end);
        if abs_end <= abs_start {
            continue;
        }
        let start_frame = tempo_map.tick_to_frame(abs_start);
        let raw_end_frame = tempo_map.tick_to_frame(abs_end);
        let end_frame = if raw_end_frame > start_frame {
            raw_end_frame
        } else {
            start_frame.saturating_add(Frame(1))
        };

        let note_id = *next_note_id;
        *next_note_id = next_note_id.saturating_add(1);
        out.push(ScheduledNoteEvent {
            frame: start_frame,
            is_note_on: true,
            note_id,
            pitch: note.pitch,
            velocity: note.velocity,
        });
        out.push(ScheduledNoteEvent {
            frame: end_frame,
            is_note_on: false,
            note_id,
            pitch: note.pitch,
            velocity: Velocity::new(0.0),
        });
    }
}

fn collect_clip_midi_expr(
    window_start: Tick,
    window_end: Tick,
    max_rel_tick: Option<Tick>,
    cc_events: &[MidiExpressionPoint],
    tempo_map: &TempoMap,
    out: &mut Vec<ScheduledMidiExpr>,
) {
    for point in cc_events {
        if point.tick < Tick::ZERO {
            continue;
        }
        if let Some(period) = max_rel_tick
            && point.tick >= period
        {
            continue;
        }
        let abs_tick = window_start.saturating_add(point.tick);
        if abs_tick >= window_end {
            continue;
        }
        let (kind, value) = match point.kind {
            MidiExpressionKind::Cc { controller } => (
                ScheduledExprKind::Cc(controller & 0x7F),
                safe_clamp_f32(point.value, 0.0, 1.0),
            ),
            MidiExpressionKind::PitchBend => (
                ScheduledExprKind::PitchBend,
                safe_clamp_f32(point.value, -1.0, 1.0),
            ),
            _ => continue,
        };
        out.push(ScheduledMidiExpr {
            frame: tempo_map.tick_to_frame(abs_tick),
            kind,
            value,
        });
    }
}

fn scale_source_offset(
    source_offset_frames: u64,
    project: &Project,
    asset_id: &AssetId,
    target_rate: SampleRate,
) -> usize {
    let Some(meta) = project.assets.get(asset_id) else {
        return source_offset_frames as usize;
    };
    scale_frames(source_offset_frames, meta.sample_rate, target_rate) as usize
}

fn scale_frames(frames: u64, src_rate: SampleRate, dst_rate: SampleRate) -> u64 {
    if src_rate == dst_rate {
        return frames;
    }
    let src = u128::from(src_rate.as_u32());
    if src == 0 {
        return frames;
    }
    let dst = u128::from(dst_rate.as_u32());
    let scaled = (u128::from(frames) * dst + (src / 2)) / src;
    u64::try_from(scaled).unwrap_or(u64::MAX)
}

/// 将淡入/淡出帧长换算到目标采样率并钳制到片段总长内；若两者之和超出片段长度则按 `u128` 等比缩放。
fn clamp_fade_lengths(
    raw_fade_in: u64,
    raw_fade_out: u64,
    clip_len: u64,
    src_rate: SampleRate,
    dst_rate: SampleRate,
) -> (u64, u64) {
    let fade_in = scale_frames(raw_fade_in, src_rate, dst_rate).min(clip_len);
    let fade_out = scale_frames(raw_fade_out, src_rate, dst_rate).min(clip_len);
    let total = u128::from(fade_in) + u128::from(fade_out);
    let limit = u128::from(clip_len);
    if total <= limit {
        return (fade_in, fade_out);
    }
    let scaled_in = (u128::from(fade_in) * limit) / total;
    let scaled_out = (u128::from(fade_out) * limit) / total;
    (scaled_in as u64, scaled_out as u64)
}
