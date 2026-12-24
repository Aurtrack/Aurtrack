use std::path::Path;

use aurtrack_core::GroupId;
use aurtrack_doc::{AutomationLane, Bus, Clip, ClipContent, Project, Track};
use aurtrack_graph::NodeGroup;
use serde_json::{Value, json};

/// 生成省 token 的工程紧凑摘要：仅包含全局元数据、统计计数与实体骨架，绝不倾倒整棵图或全部音符。
pub(crate) fn build_project_summary(project: &Project, project_dir: Option<&Path>) -> Value {
    let mut total_clips = 0usize;
    let mut total_notes = 0usize;
    let mut total_devices = project.master_devices.len();

    let mut track_items = Vec::with_capacity(project.tracks.len());
    for track in &project.tracks {
        let note_count = count_track_notes(track);
        total_clips += track.clips.len();
        total_notes += note_count;
        total_devices += track.devices.len();
        track_items.push(summarize_track(track, note_count));
    }

    let mut bus_items = Vec::with_capacity(project.buses.len());
    for bus in &project.buses {
        total_devices += bus.devices.len();
        bus_items.push(summarize_bus(bus));
    }

    let group_ids: Vec<&str> = project.groups.keys().map(GroupId::as_str).collect();

    json!({
        "name": project.name,
        "format_version": project.format_version,
        "project_dir": project_dir.map(|dir| dir.to_string_lossy().into_owned()),
        "sample_rate": project.sample_rate,
        "tempo": project.tempo,
        "time_signature": project.time_signature,
        "length_bars": project.length_bars,
        "total_ticks": project.total_ticks(),
        "loop_enabled": project.loop_enabled,
        "loop_start": project.loop_start,
        "loop_end": project.loop_end,
        "auto_crossfade": project.auto_crossfade,
        "master": project.master,
        "master_device_count": project.master_devices.len(),
        "automation_lane_count": project.automation.len(),
        "marker_count": project.markers.len(),
        "counts": {
            "tracks": project.tracks.len(),
            "buses": project.buses.len(),
            "groups": project.groups.len(),
            "assets": project.assets.len(),
            "clips": total_clips,
            "notes": total_notes,
            "devices": total_devices,
            "tempo_event_count": project.tempo_events.len(),
            "time_sig_event_count": project.time_sig_events.len(),
        },
        "tracks": track_items,
        "buses": bus_items,
        "group_ids": group_ids,
    })
}

pub(crate) fn count_track_notes(track: &Track) -> usize {
    track
        .clips
        .iter()
        .map(|clip| match &clip.content {
            ClipContent::Midi { notes, .. } => notes.len(),
            _ => 0,
        })
        .sum()
}

pub(crate) fn summarize_track(track: &Track, note_count: usize) -> Value {
    json!({
        "id": track.id,
        "name": track.name,
        "kind": track.kind,
        "color": track.color,
        "output_bus": track.output_bus,
        "gain": track.mixer.gain,
        "pan": track.mixer.pan,
        "muted": track.mixer.muted,
        "solo": track.mixer.solo,
        "frozen": track.is_frozen(),
        "send_count": track.sends.len(),
        "device_count": track.devices.len(),
        "clip_count": track.clips.len(),
        "note_count": note_count,
    })
}

pub(crate) fn summarize_bus(bus: &Bus) -> Value {
    json!({
        "id": bus.id,
        "name": bus.name,
        "color": bus.color,
        "output_bus": bus.output_bus,
        "gain": bus.mixer.gain,
        "pan": bus.mixer.pan,
        "muted": bus.mixer.muted,
        "solo": bus.mixer.solo,
        "send_count": bus.sends.len(),
        "device_count": bus.devices.len(),
    })
}

pub(crate) fn summarize_clip(clip: &Clip) -> Value {
    match &clip.content {
        ClipContent::Midi { notes, cc_events } => json!({
            "id": clip.id,
            "name": clip.name,
            "start": clip.start,
            "duration": clip.duration,
            "muted": clip.muted,
            "loop_enabled": clip.loop_enabled,
            "loop_length": clip.loop_length,
            "type": "midi",
            "note_count": notes.len(),
            "cc_event_count": cc_events.len(),
        }),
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
        } => json!({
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
        }),
        _ => json!({
            "id": clip.id,
            "name": clip.name,
            "start": clip.start,
            "duration": clip.duration,
            "muted": clip.muted,
            "loop_enabled": clip.loop_enabled,
            "loop_length": clip.loop_length,
            "type": "unknown",
        }),
    }
}

pub(crate) fn summarize_group(group: &NodeGroup) -> Value {
    let inputs: Vec<&str> = group
        .interface
        .inputs
        .iter()
        .map(|socket| socket.id.as_str())
        .collect();
    let outputs: Vec<&str> = group
        .interface
        .outputs
        .iter()
        .map(|socket| socket.id.as_str())
        .collect();
    json!({
        "id": group.id,
        "name": group.name,
        "is_instrument": group.is_instrument,
        "inputs": inputs,
        "outputs": outputs,
        "node_count": group.graph.nodes.len(),
        "connection_count": group.graph.connections.len(),
    })
}

pub(crate) fn summarize_automation_lane(lane: &AutomationLane) -> Value {
    json!({
        "id": lane.id,
        "target": lane.target,
        "enabled": lane.enabled,
        "point_count": lane.points.len(),
    })
}
