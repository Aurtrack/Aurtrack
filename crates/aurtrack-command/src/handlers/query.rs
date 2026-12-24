use std::path::Path;

use aurtrack_core::{
    AssetId, AutomationLaneId, BusId, ClipId, GroupId, MarkerId, NodeId, TempoEventId,
    TimeSigEventId, TrackId,
};
use aurtrack_doc::{ClipContent, MASTER_BUS_ID, Project, Track};
use aurtrack_graph::NodeGroup;
use serde::Serialize;
use serde_json::{Value, json};

use crate::args::{EmptyArgs, ProjectQueryArgs};
use crate::error::CommandError;

use super::summary::{
    build_project_summary, count_track_notes, summarize_automation_lane, summarize_bus,
    summarize_clip, summarize_group, summarize_track,
};
use super::{paginate_bounds, parse_args, to_json};

const DEFAULT_QUERY_LIMIT: usize = 50;
const MAX_QUERY_LIMIT: usize = 500;

/// 处理 `project.summary`：返回省 token 的工程紧凑摘要。
pub(crate) fn handle_project_summary(
    project: &Project,
    project_dir: Option<&Path>,
    raw: Value,
) -> Result<Value, CommandError> {
    let _: EmptyArgs = parse_args(raw)?;
    Ok(build_project_summary(project, project_dir))
}

/// 处理 `project.query`：支持路径寻址与分页，按需精确提取局部文档数据。
pub(crate) fn handle_project_query(project: &Project, raw: Value) -> Result<Value, CommandError> {
    let args: ProjectQueryArgs = parse_args(raw)?;
    let segments = parse_query_path(&args.path)?;

    match segments.as_slice() {
        ["tracks"] => query_tracks(project, &args),
        ["tracks", track_id] => query_track(project, track_id, &args),
        ["tracks", track_id, "clips"] => query_track_clips(project, track_id, &args),
        ["tracks", track_id, "clips", clip_id] => query_clip(project, track_id, clip_id, &args),
        ["buses"] => query_buses(project, &args),
        ["buses", bus_id] => query_bus(project, bus_id, &args),
        ["master_devices"] => query_master_devices(project, &args),
        ["master_devices", device_id] => query_master_device(project, device_id, &args),
        ["groups"] => query_groups(project, &args),
        ["groups", group_id] => query_group(project, group_id, &args),
        ["assets"] => query_assets(project, &args),
        ["assets", asset_id] => query_asset(project, asset_id, &args),
        ["automation"] => query_automation(project, &args),
        ["automation", lane_id] => query_automation_lane(project, lane_id, &args),
        ["markers"] => query_slice(&project.markers, &args),
        ["markers", marker_id] => query_marker(project, marker_id, &args),
        ["tempo_events"] => query_slice(&project.tempo_events, &args),
        ["tempo_events", event_id] => query_tempo_event(project, event_id, &args),
        ["time_sig_events"] => query_slice(&project.time_sig_events, &args),
        ["time_sig_events", event_id] => query_time_sig_event(project, event_id, &args),
        _ => Err(CommandError::InvalidArgs(format!(
            "不支持的查询路径 `{}`，可用路径：/tracks、/tracks/{{id}}、/tracks/{{id}}/clips、\
             /tracks/{{id}}/clips/{{cid}}、/buses、/buses/{{id}}、/master_devices、\
             /master_devices/{{id}}、/groups、/groups/{{gid}}、/assets、/assets/{{aid}}、\
             /automation、/automation/{{id}}、/markers、/markers/{{id}}、\
             /tempo_events、/tempo_events/{{id}}、/time_sig_events、/time_sig_events/{{id}}",
            args.path
        ))),
    }
}

fn parse_query_path(path: &str) -> Result<Vec<&str>, CommandError> {
    let trimmed = path.trim();
    if !trimmed.starts_with('/') {
        return Err(CommandError::InvalidArgs(format!(
            "查询路径必须以 `/` 开头：{path}"
        )));
    }
    let segments: Vec<&str> = trimmed
        .trim_end_matches('/')
        .split('/')
        .skip(1)
        .filter(|seg| !seg.is_empty())
        .collect();
    if segments.is_empty() {
        return Err(CommandError::InvalidArgs(
            "查询路径不能为空，请指定如 /tracks、/buses、/master_devices、/groups、/assets、/automation、/markers、/tempo_events 或 /time_sig_events"
                .to_owned(),
        ));
    }
    Ok(segments)
}

fn page_bounds(
    total: usize,
    args: &ProjectQueryArgs,
) -> Result<(usize, usize, usize), CommandError> {
    paginate_bounds(
        total,
        args.offset,
        args.limit,
        DEFAULT_QUERY_LIMIT,
        MAX_QUERY_LIMIT,
    )
}

fn query_tracks(project: &Project, args: &ProjectQueryArgs) -> Result<Value, CommandError> {
    let total = project.tracks.len();
    let (start, end, limit) = page_bounds(total, args)?;
    let items: Vec<Value> = project.tracks[start..end]
        .iter()
        .map(|track| summarize_track(track, count_track_notes(track)))
        .collect();

    Ok(json!({
        "path": args.path,
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "items": items,
    }))
}

fn query_track(
    project: &Project,
    raw_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let track = find_track_by_str(project, raw_id)?;
    let clips = if args.detailed {
        to_json(&track.clips)?
    } else {
        Value::Array(track.clips.iter().map(summarize_clip).collect())
    };
    Ok(json!({
        "path": args.path,
        "track": {
            "id": track.id,
            "name": track.name,
            "kind": track.kind,
            "color": track.color,
            "mixer": track.mixer,
            "output_bus": track.output_bus,
            "sends": track.sends,
            "devices": track.devices,
            "clips": clips,
        }
    }))
}

fn query_track_clips(
    project: &Project,
    raw_track_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let track = find_track_by_str(project, raw_track_id)?;
    let total = track.clips.len();
    let (start, end, limit) = page_bounds(total, args)?;
    let items: Vec<Value> = track.clips[start..end].iter().map(summarize_clip).collect();

    Ok(json!({
        "path": args.path,
        "track_id": track.id,
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "items": items,
    }))
}

fn query_clip(
    project: &Project,
    raw_track_id: &str,
    raw_clip_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let track = find_track_by_str(project, raw_track_id)?;
    let clip_id = ClipId::new(raw_clip_id)?;
    let Some(clip) = track.clips.iter().find(|item| item.id == clip_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 中不存在片段 `{clip_id}`",
            track.id
        )));
    };

    match &clip.content {
        ClipContent::Midi { notes, cc_events } => {
            let total = notes.len();
            let (start, end, limit) = page_bounds(total, args)?;
            Ok(json!({
                "path": args.path,
                "track_id": track.id,
                "clip": {
                    "id": clip.id,
                    "name": clip.name,
                    "start": clip.start,
                    "duration": clip.duration,
                    "muted": clip.muted,
                    "loop_enabled": clip.loop_enabled,
                    "loop_length": clip.loop_length,
                    "type": "midi",
                    "notes_total": total,
                    "offset": args.offset,
                    "limit": limit,
                    "notes": &notes[start..end],
                    "cc_events": cc_events,
                }
            }))
        },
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
        } => Ok(json!({
            "path": args.path,
            "track_id": track.id,
            "clip": {
                "id": clip.id,
                "name": clip.name,
                "start": clip.start,
                "duration": clip.duration,
                "muted": clip.muted,
                "loop_enabled": clip.loop_enabled,
                "loop_length": clip.loop_length,
                "type": "audio",
                "asset_id": asset_id,
                "source_offset_frames": source_offset_frames,
                "gain": gain,
                "fade_in_frames": fade_in_frames,
                "fade_out_frames": fade_out_frames,
                "fade_in_curve": fade_in_curve,
                "fade_out_curve": fade_out_curve,
                "reversed": reversed,
                "playback_rate": playback_rate,
                "pitch_semitones": pitch_semitones,
                "preserve_pitch": preserve_pitch,
            }
        })),
        _ => Err(CommandError::InternalError(
            "遇到未支持的片段内容变体".to_owned(),
        )),
    }
}

fn query_buses(project: &Project, args: &ProjectQueryArgs) -> Result<Value, CommandError> {
    let total = project.buses.len();
    let (start, end, limit) = page_bounds(total, args)?;
    let items: Vec<Value> = project.buses[start..end]
        .iter()
        .map(summarize_bus)
        .collect();

    Ok(json!({
        "path": args.path,
        "master": {
            "id": MASTER_BUS_ID,
            "mixer": project.master,
            "device_count": project.master_devices.len(),
        },
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "items": items,
    }))
}

fn query_bus(
    project: &Project,
    raw_bus_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    if raw_bus_id == MASTER_BUS_ID {
        return Ok(json!({
            "path": args.path,
            "bus": {
                "id": MASTER_BUS_ID,
                "name": "主总线",
                "is_master": true,
                "mixer": project.master,
                "devices": project.master_devices,
            }
        }));
    }
    let bus_id = BusId::new(raw_bus_id)?;
    let Some(bus) = project.find_bus(&bus_id) else {
        return Err(CommandError::NotFound(format!("总线 `{bus_id}` 不存在")));
    };
    Ok(json!({
        "path": args.path,
        "bus": to_json(bus)?,
    }))
}

fn query_master_devices(project: &Project, args: &ProjectQueryArgs) -> Result<Value, CommandError> {
    query_slice(&project.master_devices, args)
}

fn query_master_device(
    project: &Project,
    raw_device_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let device_id = NodeId::new(raw_device_id)?;
    let Some(device) = project
        .master_devices
        .iter()
        .find(|slot| slot.id() == &device_id)
    else {
        return Err(CommandError::NotFound(format!(
            "主总线设备槽 `{device_id}` 不存在"
        )));
    };
    Ok(json!({
        "path": args.path,
        "device": to_json(device)?,
    }))
}

fn query_groups(project: &Project, args: &ProjectQueryArgs) -> Result<Value, CommandError> {
    let all: Vec<&NodeGroup> = project.groups.values().collect();
    let total = all.len();
    let (start, end, limit) = page_bounds(total, args)?;
    let items: Vec<Value> = all[start..end]
        .iter()
        .copied()
        .map(summarize_group)
        .collect();

    Ok(json!({
        "path": args.path,
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "items": items,
    }))
}

fn query_group(
    project: &Project,
    raw_group_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let group_id = GroupId::new(raw_group_id)?;
    let Some(group) = project.groups.get(&group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{group_id}` 不存在"
        )));
    };
    Ok(json!({
        "path": args.path,
        "group": to_json(group)?,
    }))
}

fn query_assets(project: &Project, args: &ProjectQueryArgs) -> Result<Value, CommandError> {
    let all: Vec<_> = project.assets.values().collect();
    let total = all.len();
    let (start, end, limit) = page_bounds(total, args)?;
    let mut items = Vec::with_capacity(end - start);
    for asset in &all[start..end] {
        items.push(to_json(*asset)?);
    }

    Ok(json!({
        "path": args.path,
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "items": items,
    }))
}

fn query_asset(
    project: &Project,
    raw_asset_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let asset_id = AssetId::new(raw_asset_id)?;
    let Some(asset) = project.assets.get(&asset_id) else {
        return Err(CommandError::NotFound(format!(
            "媒体素材 `{asset_id}` 不存在"
        )));
    };
    Ok(json!({
        "path": args.path,
        "asset": to_json(asset)?,
    }))
}

fn query_automation(project: &Project, args: &ProjectQueryArgs) -> Result<Value, CommandError> {
    let total = project.automation.len();
    let (start, end, limit) = page_bounds(total, args)?;
    let mut items = Vec::with_capacity(end - start);
    for lane in &project.automation[start..end] {
        if args.detailed {
            items.push(to_json(lane)?);
        } else {
            items.push(summarize_automation_lane(lane));
        }
    }

    Ok(json!({
        "path": args.path,
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "items": items,
    }))
}

fn query_automation_lane(
    project: &Project,
    raw_lane_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let lane_id = AutomationLaneId::new(raw_lane_id)?;
    let Some(lane) = project.find_automation_lane(&lane_id) else {
        return Err(CommandError::NotFound(format!(
            "自动化通道 `{lane_id}` 不存在"
        )));
    };
    let total = lane.points.len();
    let (start, end, limit) = page_bounds(total, args)?;
    Ok(json!({
        "path": args.path,
        "lane": {
            "id": lane.id,
            "target": lane.target,
            "enabled": lane.enabled,
            "points_total": total,
            "offset": args.offset,
            "limit": limit,
            "points": &lane.points[start..end],
        }
    }))
}

fn query_slice<T: Serialize>(slice: &[T], args: &ProjectQueryArgs) -> Result<Value, CommandError> {
    let total = slice.len();
    let (start, end, limit) = page_bounds(total, args)?;
    let mut items = Vec::with_capacity(end - start);
    for item in &slice[start..end] {
        items.push(to_json(item)?);
    }

    Ok(json!({
        "path": args.path,
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "items": items,
    }))
}

fn query_marker(
    project: &Project,
    raw_marker_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let marker_id = MarkerId::new(raw_marker_id)?;
    let Some(marker) = project.find_marker(&marker_id) else {
        return Err(CommandError::NotFound(format!(
            "段落标记 `{marker_id}` 不存在"
        )));
    };
    Ok(json!({
        "path": args.path,
        "marker": to_json(marker)?,
    }))
}

fn query_tempo_event(
    project: &Project,
    raw_event_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let event_id = TempoEventId::new(raw_event_id)?;
    let Some(event) = project.find_tempo_event(&event_id) else {
        return Err(CommandError::NotFound(format!(
            "速度事件 `{event_id}` 不存在"
        )));
    };
    Ok(json!({
        "path": args.path,
        "tempo_event": to_json(event)?,
    }))
}

fn query_time_sig_event(
    project: &Project,
    raw_event_id: &str,
    args: &ProjectQueryArgs,
) -> Result<Value, CommandError> {
    let event_id = TimeSigEventId::new(raw_event_id)?;
    let Some(event) = project.find_time_sig_event(&event_id) else {
        return Err(CommandError::NotFound(format!(
            "拍号事件 `{event_id}` 不存在"
        )));
    };
    Ok(json!({
        "path": args.path,
        "time_sig_event": to_json(event)?,
    }))
}

fn find_track_by_str<'a>(project: &'a Project, raw_id: &str) -> Result<&'a Track, CommandError> {
    let track_id = TrackId::new(raw_id)?;
    project
        .find_track(&track_id)
        .ok_or_else(|| CommandError::NotFound(format!("轨道 `{track_id}` 不存在")))
}
