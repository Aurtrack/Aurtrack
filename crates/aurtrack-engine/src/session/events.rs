use std::collections::BTreeMap;
use std::sync::Arc;

use aurtrack_core::{AssetId, Frame, SampleRate, TempoMap, Tick, Velocity, safe_clamp_f32};
use aurtrack_doc::{
    ClipContent, MidiExpressionKind, MidiExpressionPoint, Note, Project, Track, TrackKind,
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
    let target_sample_rate = tempo_map.sample_rate();
    let mut note_events = Vec::new();
    let mut midi_expr_events = Vec::new();
    let mut audio_clips = Vec::new();
    let mut next_note_id = 1_u32;

    for clip in &track.clips {
        match (track.kind, &clip.content) {
            (TrackKind::Midi, ClipContent::Midi { notes, cc_events }) => {
                collect_clip_notes(
                    clip.start,
                    clip.end(),
                    notes,
                    tempo_map,
                    &mut next_note_id,
                    &mut note_events,
                );
                collect_clip_midi_expr(
                    clip.start,
                    clip.end(),
                    cc_events,
                    tempo_map,
                    &mut midi_expr_events,
                );
            },
            (
                TrackKind::Audio,
                ClipContent::Audio {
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
                },
            ) => {
                let Some(audio) = media.get(asset_id) else {
                    return Err(EngineError::MissingAsset(asset_id.clone()));
                };
                let start_frame = tempo_map.tick_to_frame(clip.start);
                let end_frame = tempo_map.tick_to_frame(clip.end());
                let clip_len = end_frame
                    .as_i64()
                    .saturating_sub(start_frame.as_i64())
                    .max(0) as u64;
                let base_offset = scale_source_offset(
                    *source_offset_frames,
                    project,
                    asset_id,
                    target_sample_rate,
                );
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
                let linear_gain =
                    safe_clamp_f32(gain.linear(), 0.0, aurtrack_core::Gain::MAX_LINEAR);
                audio_clips.push(ScheduledAudioClip {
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
                    audio: resolved_audio,
                });
            },
            _ => {},
        }
    }

    // 同一采样帧上 `NoteOff`（is_note_on = false）严格先于 `NoteOn`（is_note_on = true），
    // 防止紧邻同音高音符的释音误杀新触发的音符。
    note_events.sort_by_key(|ev| (ev.frame, ev.is_note_on, ev.note_id));
    midi_expr_events.sort_by_key(|ev| ev.frame);
    audio_clips.sort_by_key(|clip| clip.start_frame);
    Ok(CompiledTrackEvents {
        note_events,
        midi_expr_events,
        audio_clips,
    })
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
    clip_start: Tick,
    clip_end: Tick,
    notes: &[Note],
    tempo_map: &TempoMap,
    next_note_id: &mut u32,
    out: &mut Vec<ScheduledNoteEvent>,
) {
    for note in notes {
        let abs_start = clip_start.saturating_add(note.start);
        if abs_start >= clip_end {
            continue;
        }
        let abs_end = abs_start.saturating_add(note.duration).min(clip_end);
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
    clip_start: Tick,
    clip_end: Tick,
    cc_events: &[MidiExpressionPoint],
    tempo_map: &TempoMap,
    out: &mut Vec<ScheduledMidiExpr>,
) {
    for point in cc_events {
        if point.tick < Tick::ZERO {
            continue;
        }
        let abs_tick = clip_start.saturating_add(point.tick);
        if abs_tick >= clip_end {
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
