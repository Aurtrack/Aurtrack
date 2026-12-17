use std::sync::Arc;

use aurtrack_core::{AssetId, Frame, SampleRate, Tempo, Tick, Velocity, safe_clamp_f32};
use aurtrack_doc::{ClipContent, Note, Project, Track, TrackKind};

use super::{ScheduledAudioClip, ScheduledNoteEvent};
use crate::{EngineError, LoadedMediaBank};

/// 将单条轨道上的 MIDI 音符与音频切片换算为精确采样帧 `Frame(i64)` 并排序。
pub(super) fn compile_track_events(
    track: &Track,
    project: &Project,
    media: &LoadedMediaBank,
    target_sample_rate: SampleRate,
) -> Result<(Vec<ScheduledNoteEvent>, Vec<ScheduledAudioClip>), EngineError> {
    let tempo = project.tempo;
    let mut note_events = Vec::new();
    let mut audio_clips = Vec::new();
    let mut next_note_id = 1_u32;

    for clip in &track.clips {
        match (track.kind, &clip.content) {
            (TrackKind::Midi, ClipContent::Midi { notes }) => {
                collect_clip_notes(
                    clip.start,
                    clip.end(),
                    notes,
                    tempo,
                    target_sample_rate,
                    &mut next_note_id,
                    &mut note_events,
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
                },
            ) => {
                let Some(audio) = media.get(asset_id) else {
                    return Err(EngineError::MissingAsset(asset_id.clone()));
                };
                let start_frame = clip.start.to_frame(tempo, target_sample_rate);
                let end_frame = clip.end().to_frame(tempo, target_sample_rate);
                let clip_len = end_frame
                    .as_i64()
                    .saturating_sub(start_frame.as_i64())
                    .max(0) as u64;
                let source_offset = scale_source_offset(
                    *source_offset_frames,
                    project,
                    asset_id,
                    target_sample_rate,
                );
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
                    audio: Arc::clone(audio),
                });
            },
            _ => {},
        }
    }

    // 同一采样帧上 `NoteOff`（is_note_on = false）严格先于 `NoteOn`（is_note_on = true），
    // 防止紧邻同音高音符的释音误杀新触发的音符。
    note_events.sort_by_key(|ev| (ev.frame, ev.is_note_on, ev.note_id));
    audio_clips.sort_by_key(|clip| clip.start_frame);
    Ok((note_events, audio_clips))
}

fn collect_clip_notes(
    clip_start: Tick,
    clip_end: Tick,
    notes: &[Note],
    tempo: Tempo,
    sample_rate: SampleRate,
    next_note_id: &mut u32,
    out: &mut Vec<ScheduledNoteEvent>,
) {
    for note in notes {
        let abs_start = clip_start.saturating_add(note.start);
        if abs_start >= clip_end {
            continue;
        }
        let abs_end = abs_start.saturating_add(note.duration).min(clip_end);
        let start_frame = abs_start.to_frame(tempo, sample_rate);
        let raw_end_frame = abs_end.to_frame(tempo, sample_rate);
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
