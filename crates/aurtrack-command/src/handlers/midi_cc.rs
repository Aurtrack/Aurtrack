use std::collections::BTreeSet;

use aurtrack_core::{ClipId, MidiExpressionId, TrackId};
use aurtrack_doc::{ClipContent, MidiExpressionKind, MidiExpressionPoint, Project};
use serde_json::{Value, json};

use crate::args::{MidiCcAddArgs, MidiCcDeleteArgs, MidiCcUpdateArgs};
use crate::error::CommandError;

use super::{ensure_track_not_frozen, parse_args};

/// 按 `(tick, id)` 对 MIDI 表情事件序列执行稳定排序，确保文档序列化与查询顺序确定。
pub(crate) fn sort_cc_events(events: &mut [MidiExpressionPoint]) {
    events.sort_by(|a, b| {
        a.tick
            .cmp(&b.tick)
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });
}

/// 处理 `midi_cc.add`：向指定 MIDI 片段写入一条 CC 或弯音表情事件并按时间刻稳定排序。
pub(crate) fn handle_midi_cc_add(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: MidiCcAddArgs = parse_args(raw)?;
    let event_id = match args.id {
        Some(explicit) => MidiExpressionId::new(explicit.as_str())?,
        None => MidiExpressionId::generate(),
    };
    let cc_events = find_midi_cc_events_mut(project, &args.track_id, &args.clip_id)?;

    let point = match args.kind {
        MidiExpressionKind::Cc { controller } => {
            MidiExpressionPoint::cc(event_id.clone(), args.tick, controller, args.value)
        },
        MidiExpressionKind::PitchBend => {
            MidiExpressionPoint::pitch_bend(event_id.clone(), args.tick, args.value)
        },
        _ => {
            return Err(CommandError::InvalidArgs(
                "遇到未支持的 MIDI 表情事件类型".to_owned(),
            ));
        },
    };

    cc_events.push(point);
    sort_cc_events(cc_events);

    Ok(json!({
        "event_id": event_id,
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "tick": args.tick,
        "kind": args.kind,
        "value": args.value,
    }))
}

/// 处理 `midi_cc.update`：更新 MIDI 片段中指定表情事件的时间刻或数值并重新排序。
pub(crate) fn handle_midi_cc_update(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: MidiCcUpdateArgs = parse_args(raw)?;
    let cc_events = find_midi_cc_events_mut(project, &args.track_id, &args.clip_id)?;
    let Some(point) = cc_events.iter_mut().find(|ev| ev.id == args.event_id) else {
        return Err(CommandError::NotFound(format!(
            "片段 `{}` 中不存在 MIDI 表情事件 `{}`",
            args.clip_id, args.event_id
        )));
    };

    if let Some(tick) = args.tick {
        point.tick = tick;
    }
    if let Some(value) = args.value {
        point.value = value;
    }
    let updated_tick = point.tick;
    let updated_kind = point.kind;
    let updated_value = point.value;

    sort_cc_events(cc_events);

    Ok(json!({
        "event_id": args.event_id,
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "tick": updated_tick,
        "kind": updated_kind,
        "value": updated_value,
    }))
}

/// 处理 `midi_cc.delete`：支持单个 ID 或批量 ID 数组删除表情事件（全量存在性预检确保原子性）。
pub(crate) fn handle_midi_cc_delete(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: MidiCcDeleteArgs = parse_args(raw)?;
    let requested = collect_delete_ids(args.event_id, args.event_ids)?;
    let cc_events = find_midi_cc_events_mut(project, &args.track_id, &args.clip_id)?;

    let existing_ids: BTreeSet<&str> = cc_events.iter().map(|ev| ev.id.as_str()).collect();
    let mut target_set = BTreeSet::new();
    let mut deleted_ids = Vec::with_capacity(requested.len());
    for id in requested {
        if !existing_ids.contains(id.as_str()) {
            return Err(CommandError::NotFound(format!(
                "片段 `{}` 中不存在 MIDI 表情事件 `{id}`",
                args.clip_id
            )));
        }
        if target_set.insert(id.clone()) {
            deleted_ids.push(id);
        }
    }

    cc_events.retain(|ev| !target_set.contains(&ev.id));
    let remaining_count = cc_events.len();

    Ok(json!({
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "deleted_ids": deleted_ids,
        "remaining_count": remaining_count,
    }))
}

fn find_midi_cc_events_mut<'a>(
    project: &'a mut Project,
    track_id: &TrackId,
    clip_id: &ClipId,
) -> Result<&'a mut Vec<MidiExpressionPoint>, CommandError> {
    let Some(track) = project.find_track_mut(track_id) else {
        return Err(CommandError::NotFound(format!("轨道 `{track_id}` 不存在")));
    };
    ensure_track_not_frozen(track)?;
    let Some(clip) = track.clips.iter_mut().find(|clip| clip.id == *clip_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{track_id}` 中不存在片段 `{clip_id}`"
        )));
    };

    match &mut clip.content {
        ClipContent::Midi { cc_events, .. } => Ok(cc_events),
        ClipContent::Audio { .. } => Err(CommandError::InvalidArgs(format!(
            "片段 `{clip_id}` 不是 MIDI 片段，不支持 MIDI CC 或弯音表情事件操作"
        ))),
        _ => Err(CommandError::InternalError(
            "遇到未支持的片段内容变体".to_owned(),
        )),
    }
}

fn collect_delete_ids(
    single: Option<MidiExpressionId>,
    batch: Vec<MidiExpressionId>,
) -> Result<Vec<MidiExpressionId>, CommandError> {
    let mut ids = Vec::with_capacity(batch.len() + usize::from(single.is_some()));
    if let Some(id) = single {
        ids.push(id);
    }
    ids.extend(batch);
    if ids.is_empty() {
        return Err(CommandError::InvalidArgs(
            "请通过 event_id 或 event_ids 指定至少一个待删除的 MIDI 表情事件".to_owned(),
        ));
    }
    Ok(ids)
}
