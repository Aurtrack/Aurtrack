use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use aurtrack_command::CommandError;
use aurtrack_core::{
    ClipId, GroupId, MidiExpressionId, NodeId, NoteId, TICKS_PER_QUARTER, Tick, TrackId,
};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, MidiExpressionKind, MidiExpressionPoint, Note, Project, Track,
    TrackKind,
};
use aurtrack_graph::PRESET_PIANO_TRANSPARENT;
use aurtrack_media::{MidiFileExpression, MidiFileExpressionKind, MidiFileNote, MidiFileTrack};

/// 允许读取的单个 MIDI 文件最大字节数（16 MiB），与 `aurtrack-media` 解析上限一致。
const MAX_MIDI_FILE_BYTES: u64 = 16 * 1024 * 1024;
static TEMP_EXPORT_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn validate_midi_import_target(
    project: &Project,
    tid: &TrackId,
) -> Result<(), CommandError> {
    let track = project
        .find_track(tid)
        .ok_or_else(|| CommandError::NotFound(format!("轨道 `{tid}` 不存在")))?;
    if track.kind != TrackKind::Midi {
        return Err(CommandError::ValidationFailed(format!(
            "轨道 `{tid}` 不是 MIDI 轨道，无法导入 MIDI"
        )));
    }
    if track.is_frozen() {
        return Err(CommandError::ValidationFailed(format!(
            "轨道「{}」已冻结，请先解冻后再导入 MIDI",
            track.name
        )));
    }
    Ok(())
}

pub(super) fn read_midi_file_bounded(path: &Path) -> Result<Vec<u8>, CommandError> {
    let meta = fs::metadata(path).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            CommandError::NotFound(format!("MIDI 文件不存在：{}", path.display()))
        } else {
            io_err("读取 MIDI 文件信息", path, &err)
        }
    })?;
    if !meta.is_file() {
        return Err(CommandError::InvalidArgs(format!(
            "MIDI 路径不是常规文件：{}",
            path.display()
        )));
    }
    if meta.len() > MAX_MIDI_FILE_BYTES {
        return Err(too_large_err(meta.len()));
    }
    let file = File::open(path).map_err(|err| io_err("打开 MIDI 文件", path, &err))?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_MIDI_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| io_err("读取 MIDI 文件", path, &err))?;
    if bytes.len() as u64 > MAX_MIDI_FILE_BYTES {
        return Err(too_large_err(bytes.len() as u64));
    }
    Ok(bytes)
}

pub(super) fn apply_imported_tracks(
    project: &mut Project,
    src_path: &Path,
    target_track_id: Option<&TrackId>,
    base_tick: Tick,
    tracks: &[MidiFileTrack],
) -> Result<(Vec<TrackId>, Vec<ClipId>, Tick), CommandError> {
    let mut imported_tracks = Vec::new();
    let mut created_clip_ids = Vec::new();
    let mut max_end = Tick::ZERO;
    if let Some(tid) = target_track_id {
        let clip_name = merged_clip_name(src_path, tracks);
        let clip = build_midi_clip(
            clip_name,
            base_tick,
            tracks.iter().flat_map(|mt| mt.notes.iter()),
            tracks.iter().flat_map(|mt| mt.cc_events.iter()),
        );
        max_end = clip.end();
        created_clip_ids.push(clip.id.clone());
        let track = project
            .find_track_mut(tid)
            .ok_or_else(|| CommandError::NotFound(format!("轨道 `{tid}` 不存在")))?;
        track.clips.push(clip);
        imported_tracks.push(tid.clone());
        return Ok((imported_tracks, created_clip_ids, max_end));
    }

    let piano_id = GroupId::new(PRESET_PIANO_TRANSPARENT)
        .ok()
        .filter(|gid| project.groups.contains_key(gid));
    for mt in tracks {
        let mut track = Track::new(TrackId::generate(), &mt.name, TrackKind::Midi);
        if let Some(ref gid) = piano_id {
            track
                .devices
                .push(DeviceSlot::node_group(NodeId::generate(), gid.clone()));
        }
        let clip = build_midi_clip(&mt.name, base_tick, mt.notes.iter(), mt.cc_events.iter());
        max_end = max_end.max(clip.end());
        created_clip_ids.push(clip.id.clone());
        imported_tracks.push(track.id.clone());
        track.clips.push(clip);
        project.tracks.push(track);
    }
    Ok((imported_tracks, created_clip_ids, max_end))
}

pub(super) fn expand_project_bars(project: &mut Project, min_end_tick: Tick) {
    let required = if project.loop_enabled {
        min_end_tick.max(project.loop_end)
    } else {
        min_end_tick
    };
    let req = required.as_i64().max(0) as u64;
    let current = project.total_ticks().as_i64().max(0) as u64;
    if req > current {
        let bar_ticks = project.time_signature.ticks_per_bar().as_i64().max(1) as u64;
        project.length_bars = u32::try_from(req.div_ceil(bar_ticks))
            .unwrap_or(u32::MAX)
            .max(1);
    }
}

pub(super) fn flatten_midi_track(track: &Track) -> Option<MidiFileTrack> {
    let mut notes = Vec::new();
    let mut cc_events = Vec::new();
    for clip in &track.clips {
        let ClipContent::Midi {
            notes: clip_notes,
            cc_events: clip_cc,
        } = &clip.content
        else {
            continue;
        };
        let clip_start = clip.start.as_i64().max(0);
        let clip_dur = clip.duration.as_i64();
        if clip_dur <= 0 {
            continue;
        }
        for note in clip_notes {
            let rel_start = note.start.as_i64();
            if rel_start < 0 || rel_start >= clip_dur {
                continue;
            }
            let dur = rel_start
                .saturating_add(note.duration.as_i64())
                .min(clip_dur)
                .saturating_sub(rel_start);
            if dur > 0 {
                notes.push(MidiFileNote::new(
                    note.pitch,
                    Tick(clip_start.saturating_add(rel_start)),
                    Tick(dur),
                    note.velocity,
                ));
            }
        }
        for ev in clip_cc {
            let rel_tick = ev.tick.as_i64();
            if rel_tick < 0 || rel_tick >= clip_dur {
                continue;
            }
            let abs_tick = Tick(clip_start.saturating_add(rel_tick));
            let file_ev = match ev.kind {
                MidiExpressionKind::Cc { controller } => {
                    MidiFileExpression::cc(abs_tick, controller, ev.value)
                },
                MidiExpressionKind::PitchBend => MidiFileExpression::pitch_bend(abs_tick, ev.value),
                _ => continue,
            };
            cc_events.push(file_ev);
        }
    }
    if notes.is_empty() && cc_events.is_empty() {
        return None;
    }
    notes.sort_by_key(|note| (note.start_tick, note.pitch.as_u8(), note.duration_tick));
    cc_events.sort_by_key(|ev| ev.tick);
    Some(MidiFileTrack::new(&track.name, notes).with_cc_events(cc_events))
}

pub(super) fn write_bytes_atomically(dest: &Path, bytes: &[u8]) -> Result<(), CommandError> {
    if dest.is_dir() {
        return Err(CommandError::InvalidArgs(format!(
            "输出路径不能是目录：{}",
            dest.display()
        )));
    }
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| io_err("创建导出目录", parent, &err))?;
    }
    let name = dest
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("export.mid");
    let seq = TEMP_EXPORT_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dest.with_file_name(format!(".{name}.tmp.{}.{seq}", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, dest)
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(io_err("写入导出 MIDI 文件", dest, &err));
    }
    Ok(())
}

fn merged_clip_name<'a>(src_path: &'a Path, tracks: &'a [MidiFileTrack]) -> &'a str {
    if tracks.len() == 1 {
        return tracks[0].name.as_str();
    }
    src_path
        .file_stem()
        .and_then(OsStr::to_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("MIDI 导入")
}

fn build_midi_clip<'a>(
    name: &str,
    start: Tick,
    file_notes: impl IntoIterator<Item = &'a MidiFileNote>,
    file_cc: impl IntoIterator<Item = &'a MidiFileExpression>,
) -> Clip {
    let mut notes = Vec::new();
    let mut max_end = 0_i64;
    for item in file_notes {
        let note_start = Tick(item.start_tick.as_i64().max(0));
        let note_dur = Tick(item.duration_tick.as_i64().max(1));
        max_end = max_end.max(note_start.as_i64().saturating_add(note_dur.as_i64()));
        notes.push(
            Note::new(NoteId::generate(), item.pitch, note_start, note_dur)
                .with_velocity(item.velocity),
        );
    }
    let mut cc_events = Vec::new();
    for item in file_cc {
        let tick = Tick(item.tick.as_i64().max(0));
        max_end = max_end.max(tick.as_i64().saturating_add(1));
        let point = match item.kind {
            MidiFileExpressionKind::Cc { controller } => {
                let value = if item.value.is_finite() {
                    item.value.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                MidiExpressionPoint::cc(
                    MidiExpressionId::generate(),
                    tick,
                    controller & 0x7F,
                    value,
                )
            },
            MidiFileExpressionKind::PitchBend => {
                let value = if item.value.is_finite() {
                    item.value.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                MidiExpressionPoint::pitch_bend(MidiExpressionId::generate(), tick, value)
            },
            _ => continue,
        };
        cc_events.push(point);
    }
    notes.sort_by_key(|note| (note.start, note.pitch, note.duration));
    cc_events.sort_by(|a, b| {
        a.tick
            .cmp(&b.tick)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });
    let content = ClipContent::midi(notes).with_cc_events(cc_events);
    Clip::new(
        ClipId::generate(),
        name,
        start,
        Tick(max_end.max(TICKS_PER_QUARTER)),
        content,
    )
}

fn too_large_err(size: u64) -> CommandError {
    CommandError::ValidationFailed(format!(
        "MIDI 文件过大（{size} 字节），超过上限 {MAX_MIDI_FILE_BYTES} 字节"
    ))
}

fn io_err(action: &str, path: &Path, err: &std::io::Error) -> CommandError {
    CommandError::InternalError(format!("{action} `{}` 失败：{err}", path.display()))
}
