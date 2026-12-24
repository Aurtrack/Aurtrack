//! 音频瞬态检测切分与 MIDI 鼓组律动提取（`clip.slice_transients`）。

use std::ffi::OsStr;
use std::path::Path;

use aurtrack_command::args::ClipSliceTransientsArgs;
use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{AssetId, ClipId, Frame, GroupId, NodeId, SampleRate, TempoMap, Tick, TrackId};
use aurtrack_doc::{ClipContent, Project, resolve_media_path};
use aurtrack_graph::PRESET_DRUM_KIT;
use aurtrack_media::{
    DecodedAudio, TransientSlice, decode_bytes, decode_file, detect_transients, resample_stereo,
};
use serde_json::{Value, json};

use crate::RuntimeSession;
use crate::commands::parse_args;

const GROOVE_NOTE_TICKS: i64 = 240;

struct ClipTarget {
    name: String,
    start: Tick,
    duration: Tick,
    asset_id: AssetId,
    offset: u64,
    rate: f64,
    reversed: bool,
}

impl RuntimeSession {
    /// 执行 `clip.slice_transients`：检测音频片段可见窗口瞬态，切分片段或生成 MIDI 鼓组律动。
    pub(crate) fn execute_clip_slice_transients(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: ClipSliceTransientsArgs = parse_args(request.args)?;
        let mode = args.mode.as_deref().unwrap_or("split_clips");
        if mode != "split_clips" && mode != "create_midi_groove" {
            return Err(CommandError::InvalidArgs(format!(
                "不支持的瞬态切分模式 `{mode}`（支持 \"split_clips\" 或 \"create_midi_groove\"）"
            )));
        }
        let sensitivity = args
            .sensitivity
            .filter(|v| v.is_finite())
            .unwrap_or(0.55)
            .clamp(0.0, 1.0);
        let min_gap_ms = args
            .min_gap_ms
            .filter(|v| v.is_finite())
            .unwrap_or(80.0)
            .clamp(20.0, 500.0);

        let project = self.require_project_cmd()?;
        let target = resolve_audio_clip(project, &args.track_id, &args.clip_id)?;
        let decoded = self.load_asset_audio(project, &target.asset_id)?;
        let tempo_map = project.compile_tempo_map();
        let clip_end = target.start.saturating_add(target.duration);
        let start_frame = tempo_map.tick_to_frame(target.start).as_i64().max(0);
        let end_frame = tempo_map.tick_to_frame(clip_end).as_i64().max(start_frame);
        let window = slice_clip_window(&decoded, &target, (end_frame - start_frame) as u64)?;
        let slices = detect_transients(&window, sensitivity, min_gap_ms);
        let strict = mode == "split_clips";
        let hits = map_slices_to_ticks(&slices, &tempo_map, start_frame, &target, clip_end, strict);
        let slice_ticks: Vec<Tick> = hits.iter().map(|&(tick, _)| tick).collect();

        if request.dry_run {
            let data = json!({
                "dry_run": true, "mode": mode,
                "transient_count": hits.len(), "slice_ticks": slice_ticks,
            });
            return Ok(CommandResponse::ok(data, self.revision(), true));
        }

        if strict {
            self.run_split_clips_batch(&args.track_id, &args.clip_id, &slice_ticks)
        } else {
            let has_kit =
                GroupId::new(PRESET_DRUM_KIT).is_ok_and(|gid| project.groups.contains_key(&gid));
            self.run_midi_groove_batch(&target, &hits, has_kit)
        }
    }

    fn run_split_clips_batch(
        &mut self,
        track_id: &TrackId,
        clip_id: &ClipId,
        slice_ticks: &[Tick],
    ) -> Result<CommandResponse, CommandError> {
        if slice_ticks.is_empty() {
            let data = json!({
                "mode": "split_clips", "transient_count": 0_usize,
                "created_clips": 0_usize, "created_clip_ids": [], "slice_ticks": [],
            });
            return Ok(CommandResponse::ok(data, self.revision(), false));
        }
        let mut current = clip_id.clone();
        let mut created_ids = Vec::with_capacity(slice_ticks.len());
        let mut commands = Vec::with_capacity(slice_ticks.len());
        for &split_tick in slice_ticks {
            let right_id = ClipId::generate();
            commands.push(json!({
                "cmd": cmd_ids::CLIP_SPLIT,
                "args": { "track_id": track_id, "clip_id": current, "split_tick": split_tick, "right_clip_id": right_id }
            }));
            created_ids.push(right_id.clone());
            current = right_id;
        }
        let label = format!("瞬态切分片段（{} 处）", slice_ticks.len());
        let batch = self.execute(CommandRequest::new(
            cmd_ids::TRANSACTION_BATCH,
            json!({ "commands": commands, "label": label }),
        ))?;
        let data = json!({
            "mode": "split_clips", "transient_count": slice_ticks.len(),
            "created_clips": created_ids.len(), "created_clip_ids": created_ids, "slice_ticks": slice_ticks,
        });
        Ok(CommandResponse::ok(data, batch.revision, false)
            .with_undo_token(batch.undo_token)
            .with_warnings(batch.warnings))
    }

    fn run_midi_groove_batch(
        &mut self,
        target: &ClipTarget,
        hits: &[(Tick, f32)],
        has_drum_kit: bool,
    ) -> Result<CommandResponse, CommandError> {
        let track_id = TrackId::generate();
        let clip_id = ClipId::generate();
        let mut commands = Vec::with_capacity(4);
        commands.push(json!({ "cmd": cmd_ids::TRACK_CREATE, "args": { "id": track_id, "name": format!("{} 鼓组", target.name), "kind": "midi" } }));
        if has_drum_kit {
            commands.push(json!({ "cmd": cmd_ids::DEVICE_ADD_GROUP, "args": { "id": NodeId::generate(), "track_id": track_id, "group_id": PRESET_DRUM_KIT } }));
        }
        commands.push(json!({
            "cmd": cmd_ids::CLIP_CREATE,
            "args": { "id": clip_id, "track_id": track_id, "name": format!("{} 律动", target.name), "start": target.start, "duration": target.duration }
        }));
        let clip_dur = target.duration.as_i64();
        let notes: Vec<Value> = hits
            .iter()
            .map(|&(tick, peak)| {
                let rel = tick.as_i64().saturating_sub(target.start.as_i64()).max(0);
                let dur = GROOVE_NOTE_TICKS.min(clip_dur.saturating_sub(rel).max(1));
                let pitch = if peak >= 0.78 { 36_u8 } else if peak >= 0.48 { 38 } else { 42 };
                json!({ "pitch": pitch, "start": rel, "duration": dur, "velocity": peak.clamp(0.05, 1.0) })
            })
            .collect();
        let note_count = notes.len();
        if !notes.is_empty() {
            commands.push(json!({ "cmd": cmd_ids::NOTE_ADD, "args": { "track_id": track_id, "clip_id": clip_id, "notes": notes } }));
        }
        let batch = self.execute(CommandRequest::new(
            cmd_ids::TRANSACTION_BATCH,
            json!({ "commands": commands, "label": format!("提取瞬态鼓组律动（{note_count} 个音符）") }),
        ))?;
        let slice_ticks: Vec<Tick> = hits.iter().map(|&(tick, _)| tick).collect();
        let data = json!({
            "mode": "create_midi_groove", "transient_count": hits.len(),
            "created_track_id": track_id, "created_clip_id": clip_id,
            "note_count": note_count, "slice_ticks": slice_ticks,
        });
        Ok(CommandResponse::ok(data, batch.revision, false)
            .with_undo_token(batch.undo_token)
            .with_warnings(batch.warnings))
    }

    fn load_asset_audio(
        &self,
        project: &Project,
        id: &AssetId,
    ) -> Result<DecodedAudio, CommandError> {
        let decoded = if let Some(cached) = self.media_bank.get(id) {
            (**cached).clone()
        } else {
            let Some(asset) = project.assets.get(id) else {
                return Err(CommandError::NotFound(format!("音频素材 `{id}` 不存在")));
            };
            if let Some(bytes) = self.pending_media_bytes.get(&asset.relative_path) {
                let ext = Path::new(&asset.relative_path)
                    .extension()
                    .and_then(OsStr::to_str);
                decode_bytes(bytes, ext).map_err(|e| CommandError::InternalError(e.to_string()))?
            } else if let Some(dir) = self.doc.project_dir() {
                let path = resolve_media_path(dir, asset)?;
                decode_file(&path).map_err(|e| CommandError::InternalError(e.to_string()))?
            } else {
                return Err(CommandError::NotFound(format!(
                    "音频素材 `{id}` 尚未加载到运行时媒体仓库"
                )));
            }
        };
        align_rate(decoded, project.sample_rate)
    }
}

fn resolve_audio_clip(
    project: &Project,
    tid: &TrackId,
    cid: &ClipId,
) -> Result<ClipTarget, CommandError> {
    let Some(track) = project.find_track(tid) else {
        return Err(CommandError::NotFound(format!("轨道 `{tid}` 不存在")));
    };
    if track.is_frozen() {
        return Err(CommandError::ValidationFailed(format!(
            "轨道「{}」已冻结，请先解冻后再执行瞬态切分",
            track.name
        )));
    }
    let Some(clip) = track.clips.iter().find(|item| &item.id == cid) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{tid}` 中不存在片段 `{cid}`"
        )));
    };
    let ClipContent::Audio {
        asset_id,
        source_offset_frames,
        playback_rate,
        reversed,
        ..
    } = &clip.content
    else {
        return Err(CommandError::ValidationFailed(format!(
            "片段 `{cid}` 不是音频片段，不支持瞬态检测切分"
        )));
    };
    Ok(ClipTarget {
        name: clip.name.clone(),
        start: clip.start,
        duration: clip.duration,
        asset_id: asset_id.clone(),
        offset: *source_offset_frames,
        rate: (*playback_rate).max(ClipContent::MIN_PLAYBACK_RATE),
        reversed: *reversed,
    })
}

fn slice_clip_window(
    decoded: &DecodedAudio,
    target: &ClipTarget,
    tl_frames: u64,
) -> Result<DecodedAudio, CommandError> {
    let total = decoded.frames();
    let start = (target.offset as usize).min(total);
    let src_len = ((tl_frames as f64) * target.rate).round().max(0.0) as usize;
    let end = start.saturating_add(src_len).min(total);
    let (mut left, mut right) = (
        decoded.left[start..end].to_vec(),
        decoded.right[start..end].to_vec(),
    );
    if target.reversed {
        left.reverse();
        right.reverse();
    }
    DecodedAudio::new(decoded.sample_rate, left, right, decoded.hash.clone())
        .map_err(|e| CommandError::InternalError(e.to_string()))
}

fn map_slices_to_ticks(
    slices: &[TransientSlice],
    tempo_map: &TempoMap,
    start_frame: i64,
    target: &ClipTarget,
    clip_end: Tick,
    strict_interior: bool,
) -> Vec<(Tick, f32)> {
    let mut mapped: Vec<(Tick, f32)> = Vec::with_capacity(slices.len());
    for slice in slices {
        let delta = (slice.frame as f64 / target.rate).round() as i64;
        let tick = tempo_map.frame_to_tick(Frame(start_frame.saturating_add(delta)));
        let valid = if strict_interior {
            tick > target.start && tick < clip_end
        } else {
            tick >= target.start && tick < clip_end
        };
        if !valid {
            continue;
        }
        if let Some(last) = mapped.last_mut()
            && last.0 == tick
        {
            last.1 = last.1.max(slice.peak);
        } else {
            mapped.push((tick, slice.peak));
        }
    }
    mapped
}

fn align_rate(decoded: DecodedAudio, target_sr: SampleRate) -> Result<DecodedAudio, CommandError> {
    if decoded.sample_rate == target_sr {
        Ok(decoded)
    } else {
        resample_stereo(&decoded, target_sr).map_err(|e| CommandError::InternalError(e.to_string()))
    }
}
