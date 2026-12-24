use aurtrack_core::{ClipId, NodeId, TrackId};
use aurtrack_doc::{DeviceSlot, Project, Track};
use serde_json::{Value, json};

use crate::args::{TrackDuplicateArgs, TrackReorderArgs};
use crate::error::CommandError;

use super::clip::clone_clip_with_fresh_ids;
use super::{ensure_non_empty_name, parse_args};

/// 处理 `track.duplicate`：深拷贝指定轨道（含路由、标签色、设备链与可选片段），紧接原轨道之后插入。
pub(crate) fn handle_track_duplicate(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TrackDuplicateArgs = parse_args(raw)?;
    let new_track_id = match args.new_track_id {
        Some(explicit) => TrackId::new(explicit.as_str())?,
        None => TrackId::generate(),
    };

    let Some(source_index) = project
        .tracks
        .iter()
        .position(|track| track.id == args.track_id)
    else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    let source = &project.tracks[source_index];

    let new_name = match args.name {
        Some(custom) => {
            ensure_non_empty_name(&custom, "轨道名称")?;
            custom
        },
        None => format!("{} 副本", source.name),
    };

    let mut cloned = Track::new(new_track_id.clone(), new_name.clone(), source.kind)
        .with_mixer(source.mixer)
        .with_output_bus(source.output_bus.clone());
    cloned.color.clone_from(&source.color);
    cloned.sends.clone_from(&source.sends);
    // 冻结快照仅属于原轨道预渲染缓存，克隆轨道绝不复制冻结指针。
    cloned.freeze = None;

    for slot in &source.devices {
        cloned.devices.push(clone_device_slot_with_fresh_id(slot)?);
    }
    if args.include_clips.unwrap_or(true) {
        for clip in &source.clips {
            let copied =
                clone_clip_with_fresh_ids(clip, ClipId::generate(), clip.name.clone(), clip.start)?;
            cloned.clips.push(copied);
        }
    }

    let clip_count = cloned.clips.len();
    let device_count = cloned.devices.len();
    let insert_index = source_index + 1;
    project.tracks.insert(insert_index, cloned);

    Ok(json!({
        "source_track_id": args.track_id,
        "track_id": new_track_id,
        "index": insert_index,
        "name": new_name,
        "clip_count": clip_count,
        "device_count": device_count,
    }))
}

/// 处理 `track.reorder`：调整指定轨道在工程轨道列表中的排列顺序。
pub(crate) fn handle_track_reorder(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TrackReorderArgs = parse_args(raw)?;
    let Some(from_index) = project
        .tracks
        .iter()
        .position(|track| track.id == args.track_id)
    else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    if args.to_index >= project.tracks.len() {
        return Err(CommandError::ValidationFailed(format!(
            "目标轨道下标 to_index={} 超出轨道列表范围（当前共 {} 条轨道）",
            args.to_index,
            project.tracks.len()
        )));
    }
    if from_index != args.to_index {
        let track = project.tracks.remove(from_index);
        project.tracks.insert(args.to_index, track);
    }

    Ok(json!({
        "track_id": args.track_id,
        "from_index": from_index,
        "to_index": args.to_index,
    }))
}

fn clone_device_slot_with_fresh_id(slot: &DeviceSlot) -> Result<DeviceSlot, CommandError> {
    let mut cloned = slot.clone();
    match &mut cloned {
        DeviceSlot::NodeGroup { id, .. } | DeviceSlot::ClapPlugin { id, .. } => {
            *id = NodeId::generate();
            Ok(cloned)
        },
        _ => Err(CommandError::InternalError(
            "遇到未支持的设备槽变体".to_owned(),
        )),
    }
}
