use std::collections::BTreeSet;

use aurtrack_core::{ClipId, MidiExpressionId, MidiPitch, NoteId, Tick, TrackId};
use aurtrack_doc::{Clip, ClipContent, Note, Project, TrackKind};
use serde_json::{Value, json};

use crate::args::{
    ClipCreateArgs, ClipDeleteArgs, ClipDuplicateArgs, ClipUpdateArgs, NoteAddArgs, NoteDeleteArgs,
    NoteInput, NoteUpdateArgs,
};
use crate::error::CommandError;

use super::{ensure_non_empty_name, ensure_track_not_frozen, parse_args};

/// 处理 `clip.create`：在指定轨道时间线上创建 MIDI 或音频片段。
pub(crate) fn handle_clip_create(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: ClipCreateArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.name, "片段名称")?;

    let clip_id = match args.id {
        Some(explicit) => ClipId::new(explicit.as_str())?,
        None => ClipId::generate(),
    };
    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    ensure_track_not_frozen(track)?;

    let clip = match track.kind {
        TrackKind::Midi => {
            if args.asset_id.is_some() || args.source_offset_frames.is_some() || args.gain.is_some()
            {
                return Err(CommandError::InvalidArgs(
                    "MIDI 轨道片段不支持 asset_id、source_offset_frames 或 gain 参数".to_owned(),
                ));
            }
            Clip::new_midi(
                clip_id.clone(),
                args.name,
                args.start,
                args.duration,
                Vec::new(),
            )
        },
        TrackKind::Audio => {
            let Some(asset_id) = args.asset_id else {
                return Err(CommandError::InvalidArgs(
                    "在音频轨道上创建片段必须提供 asset_id".to_owned(),
                ));
            };
            let mut content = ClipContent::audio(asset_id);
            if let Some(offset) = args.source_offset_frames {
                content = content.with_source_offset_frames(offset);
            }
            if let Some(gain) = args.gain {
                content = content.with_gain(gain);
            }
            Clip::new(
                clip_id.clone(),
                args.name,
                args.start,
                args.duration,
                content,
            )
        },
        _ => {
            return Err(CommandError::InternalError(
                "遇到未支持的轨道类型变体".to_owned(),
            ));
        },
    };

    let response = json!({
        "track_id": track.id,
        "clip_id": clip.id,
        "name": clip.name,
        "start": clip.start,
        "duration": clip.duration,
    });
    track.clips.push(clip);
    Ok(response)
}

/// 处理 `clip.delete`：删除指定轨道上的单个片段。
pub(crate) fn handle_clip_delete(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: ClipDeleteArgs = parse_args(raw)?;
    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    ensure_track_not_frozen(track)?;
    let Some(pos) = track.clips.iter().position(|clip| clip.id == args.clip_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 中不存在片段 `{}`",
            args.track_id, args.clip_id
        )));
    };
    track.clips.remove(pos);

    Ok(json!({
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "deleted": true,
    }))
}

/// 处理 `clip.update`：更新片段名称、时间范围、静音、循环及音频片段特有属性。
pub(crate) fn handle_clip_update(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: ClipUpdateArgs = parse_args(raw)?;
    if args.clear_loop_length == Some(true) && args.loop_length.is_some() {
        return Err(CommandError::InvalidArgs(
            "请勿同时传入 loop_length 与 clear_loop_length: true".to_owned(),
        ));
    }
    let clip = find_clip_mut(project, &args.track_id, &args.clip_id)?;

    if let Some(name) = args.name.clone() {
        ensure_non_empty_name(&name, "片段名称")?;
        clip.name = name;
    }
    if let Some(start) = args.start {
        clip.start = start;
    }
    if let Some(duration) = args.duration {
        clip.duration = duration;
    }
    if let Some(muted) = args.muted {
        clip.muted = muted;
    }
    if let Some(loop_enabled) = args.loop_enabled {
        clip.loop_enabled = loop_enabled;
    }
    if args.clear_loop_length == Some(true) {
        clip.loop_length = None;
    } else if let Some(loop_length) = args.loop_length {
        clip.loop_length = Some(loop_length);
    }

    apply_audio_clip_update(clip, &args)?;

    Ok(json!({
        "track_id": args.track_id,
        "clip_id": clip.id,
        "name": clip.name,
        "start": clip.start,
        "duration": clip.duration,
        "muted": clip.muted,
        "loop_enabled": clip.loop_enabled,
        "loop_length": clip.loop_length,
    }))
}

fn apply_audio_clip_update(clip: &mut Clip, args: &ClipUpdateArgs) -> Result<(), CommandError> {
    let has_fade_args = args.fade_in_frames.is_some()
        || args.fade_out_frames.is_some()
        || args.fade_in_curve.is_some()
        || args.fade_out_curve.is_some();
    let has_warp_args = args.reversed.is_some()
        || args.playback_rate.is_some()
        || args.pitch_semitones.is_some()
        || args.preserve_pitch.is_some();
    if args.source_offset_frames.is_none()
        && args.gain.is_none()
        && !has_fade_args
        && !has_warp_args
    {
        return Ok(());
    }

    match &mut clip.content {
        ClipContent::Audio {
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
            ..
        } => {
            if let Some(offset) = args.source_offset_frames {
                *source_offset_frames = offset;
            }
            if let Some(clip_gain) = args.gain {
                *gain = clip_gain;
            }
            if let Some(frames) = args.fade_in_frames {
                *fade_in_frames = frames;
            }
            if let Some(frames) = args.fade_out_frames {
                *fade_out_frames = frames;
            }
            if let Some(curve) = args.fade_in_curve {
                *fade_in_curve = curve;
            }
            if let Some(curve) = args.fade_out_curve {
                *fade_out_curve = curve;
            }
            if let Some(rev) = args.reversed {
                *reversed = rev;
            }
            if let Some(rate) = args.playback_rate {
                *playback_rate = rate;
            }
            if let Some(semitones) = args.pitch_semitones {
                *pitch_semitones = semitones;
            }
            if let Some(preserve) = args.preserve_pitch {
                *preserve_pitch = preserve;
            }
            Ok(())
        },
        ClipContent::Midi { .. } if has_warp_args => Err(CommandError::InvalidArgs(format!(
            "MIDI 片段 `{}` 不支持 reversed、playback_rate、pitch_semitones 或 preserve_pitch 等音频专用参数",
            clip.id
        ))),
        ClipContent::Midi { .. } if has_fade_args => Err(CommandError::ValidationFailed(
            "MIDI 片段不支持音频淡入淡出参数".to_owned(),
        )),
        ClipContent::Midi { .. } => Err(CommandError::ValidationFailed(format!(
            "MIDI 片段 `{}` 不支持修改 source_offset_frames 或 gain",
            clip.id
        ))),
        _ => Err(CommandError::InternalError(
            "遇到未支持的片段内容变体".to_owned(),
        )),
    }
}

/// 处理 `clip.duplicate`：深拷贝指定轨道上的单个片段（保留内容、静音、循环、淡变与变速参数并重生成内部 ID）。
pub(crate) fn handle_clip_duplicate(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: ClipDuplicateArgs = parse_args(raw)?;
    let new_clip_id = match args.new_clip_id {
        Some(explicit) => ClipId::new(explicit.as_str())?,
        None => ClipId::generate(),
    };

    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    ensure_track_not_frozen(track)?;

    let Some(source) = track.clips.iter().find(|clip| clip.id == args.clip_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 中不存在片段 `{}`",
            args.track_id, args.clip_id
        )));
    };

    let new_name = match args.name {
        Some(custom) => {
            ensure_non_empty_name(&custom, "片段名称")?;
            custom
        },
        None => format!("{} 副本", source.name),
    };
    let target_start = args.target_start.unwrap_or_else(|| source.end());
    let duplicated = clone_clip_with_fresh_ids(source, new_clip_id, new_name, target_start)?;

    let response = json!({
        "track_id": args.track_id,
        "source_clip_id": args.clip_id,
        "clip_id": duplicated.id,
        "start": duplicated.start,
        "duration": duplicated.duration,
        "name": duplicated.name,
    });
    track.clips.push(duplicated);
    Ok(response)
}

/// 深拷贝片段并为 MIDI 音符与表情事件生成全新全局唯一标识，保留静音、循环、淡变与变速移调等全部属性。
pub(crate) fn clone_clip_with_fresh_ids(
    source: &Clip,
    new_id: ClipId,
    new_name: String,
    new_start: Tick,
) -> Result<Clip, CommandError> {
    let mut cloned_content = source.content.clone();
    match &mut cloned_content {
        ClipContent::Midi { notes, cc_events } => {
            for note in notes.iter_mut() {
                note.id = NoteId::generate();
            }
            for event in cc_events.iter_mut() {
                event.id = MidiExpressionId::generate();
            }
        },
        ClipContent::Audio { .. } => {},
        _ => {
            return Err(CommandError::InternalError(
                "遇到未支持的片段内容变体".to_owned(),
            ));
        },
    }

    Ok(
        Clip::new(new_id, new_name, new_start, source.duration, cloned_content)
            .with_muted(source.muted)
            .with_loop(source.loop_enabled, source.loop_length),
    )
}

/// 处理 `note.add`：支持单条或批量数组写入 MIDI 音符。
pub(crate) fn handle_note_add(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: NoteAddArgs = parse_args(raw)?;
    let inputs = collect_note_inputs(args.note, args.notes)?;
    let notes = find_midi_notes_mut(project, &args.track_id, &args.clip_id)?;

    let mut added_ids = Vec::with_capacity(inputs.len());
    for item in inputs {
        let note_id = match item.id {
            Some(explicit) => NoteId::new(explicit.as_str())?,
            None => NoteId::generate(),
        };
        let pitch = MidiPitch::new(item.pitch.as_u8())?;
        let mut note = Note::new(note_id.clone(), pitch, item.start, item.duration);
        if let Some(velocity) = item.velocity {
            // 保留原始力度值交由 `validate_project` 统一拦截越界或 NaN，避免静默钳制掩盖错误。
            note.velocity = velocity;
        }
        added_ids.push(note_id);
        notes.push(note);
    }

    Ok(json!({
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "added_count": added_ids.len(),
        "note_ids": added_ids,
    }))
}

/// 处理 `note.update`：更新单个 MIDI 音符的音高、起止刻或力度。
pub(crate) fn handle_note_update(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: NoteUpdateArgs = parse_args(raw)?;
    let notes = find_midi_notes_mut(project, &args.track_id, &args.clip_id)?;
    let Some(note) = notes.iter_mut().find(|item| item.id == args.note_id) else {
        return Err(CommandError::NotFound(format!(
            "片段 `{}` 中不存在音符 `{}`",
            args.clip_id, args.note_id
        )));
    };

    if let Some(pitch) = args.pitch {
        note.pitch = MidiPitch::new(pitch.as_u8())?;
    }
    if let Some(start) = args.start {
        note.start = start;
    }
    if let Some(duration) = args.duration {
        note.duration = duration;
    }
    if let Some(velocity) = args.velocity {
        note.velocity = velocity;
    }

    Ok(json!({
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "note": note,
    }))
}

/// 处理 `note.delete`：支持单个 ID 或批量 ID 数组删除音符（全量存在性预检确保原子性）。
pub(crate) fn handle_note_delete(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: NoteDeleteArgs = parse_args(raw)?;
    let raw_ids = collect_note_delete_ids(args.note_id, args.note_ids)?;
    let notes = find_midi_notes_mut(project, &args.track_id, &args.clip_id)?;

    let existing_ids: BTreeSet<&str> = notes.iter().map(|note| note.id.as_str()).collect();
    let mut target_set = BTreeSet::new();
    for id in raw_ids {
        if !existing_ids.contains(id.as_str()) {
            return Err(CommandError::NotFound(format!(
                "片段 `{}` 中不存在音符 `{id}`",
                args.clip_id
            )));
        }
        target_set.insert(id);
    }

    notes.retain(|note| !target_set.contains(&note.id));
    let deleted_ids: Vec<NoteId> = target_set.into_iter().collect();

    Ok(json!({
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "deleted_count": deleted_ids.len(),
        "note_ids": deleted_ids,
    }))
}

fn find_clip_mut<'a>(
    project: &'a mut Project,
    track_id: &TrackId,
    clip_id: &ClipId,
) -> Result<&'a mut Clip, CommandError> {
    let Some(track) = project.find_track_mut(track_id) else {
        return Err(CommandError::NotFound(format!("轨道 `{track_id}` 不存在")));
    };
    ensure_track_not_frozen(track)?;
    track
        .clips
        .iter_mut()
        .find(|clip| clip.id == *clip_id)
        .ok_or_else(|| {
            CommandError::NotFound(format!("轨道 `{track_id}` 中不存在片段 `{clip_id}`"))
        })
}

fn find_midi_notes_mut<'a>(
    project: &'a mut Project,
    track_id: &TrackId,
    clip_id: &ClipId,
) -> Result<&'a mut Vec<Note>, CommandError> {
    let clip = find_clip_mut(project, track_id, clip_id)?;
    match &mut clip.content {
        ClipContent::Midi { notes, .. } => Ok(notes),
        ClipContent::Audio { .. } => Err(CommandError::ValidationFailed(format!(
            "片段 `{clip_id}` 为音频片段，不支持音符操作"
        ))),
        _ => Err(CommandError::InternalError(
            "遇到未支持的片段内容变体".to_owned(),
        )),
    }
}

fn collect_note_inputs(
    single: Option<NoteInput>,
    batch: Option<Vec<NoteInput>>,
) -> Result<Vec<NoteInput>, CommandError> {
    match (single, batch) {
        (Some(note), None) => Ok(vec![note]),
        (None, Some(notes)) if !notes.is_empty() => Ok(notes),
        (None, Some(_)) => Err(CommandError::InvalidArgs(
            "批量写入音符的 notes 数组不能为空".to_owned(),
        )),
        (Some(_), Some(_)) => Err(CommandError::InvalidArgs(
            "请勿同时传入 note 与 notes，请二选一".to_owned(),
        )),
        (None, None) => Err(CommandError::InvalidArgs(
            "请通过 note（单条）或 notes（批量数组）至少提供一个音符".to_owned(),
        )),
    }
}

fn collect_note_delete_ids(
    single: Option<NoteId>,
    batch: Option<Vec<NoteId>>,
) -> Result<Vec<NoteId>, CommandError> {
    match (single, batch) {
        (Some(id), None) => Ok(vec![id]),
        (None, Some(ids)) if !ids.is_empty() => Ok(ids),
        (None, Some(_)) => Err(CommandError::InvalidArgs(
            "批量删除音符的 note_ids 数组不能为空".to_owned(),
        )),
        (Some(_), Some(_)) => Err(CommandError::InvalidArgs(
            "请勿同时传入 note_id 与 note_ids，请二选一".to_owned(),
        )),
        (None, None) => Err(CommandError::InvalidArgs(
            "请通过 note_id 或 note_ids 指定至少一个待删除音符".to_owned(),
        )),
    }
}
