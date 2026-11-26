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
) -> Result<(Vec<ScheduledNoteEvent>, Vec<ScheduledAudioClip>), EngineError> {
    let tempo = project.tempo;
    let sample_rate = project.sample_rate;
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
                    sample_rate,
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
                },
            ) => {
                let Some(audio) = media.get(asset_id) else {
                    return Err(EngineError::MissingAsset(asset_id.clone()));
                };
                let start_frame = clip.start.to_frame(tempo, sample_rate);
                let end_frame = clip.end().to_frame(tempo, sample_rate);
                let source_offset =
                    scale_source_offset(*source_offset_frames, project, asset_id, sample_rate);
                let linear_gain =
                    safe_clamp_f32(gain.linear(), 0.0, aurtrack_core::Gain::MAX_LINEAR);
                audio_clips.push(ScheduledAudioClip {
                    start_frame,
                    end_frame,
                    source_offset,
                    gain: linear_gain,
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
    if meta.sample_rate == target_rate {
        return source_offset_frames as usize;
    }
    let src = u128::from(meta.sample_rate.as_u32());
    let dst = u128::from(target_rate.as_u32());
    let scaled = (u128::from(source_offset_frames) * dst + (src / 2)) / src;
    scaled as usize
}
