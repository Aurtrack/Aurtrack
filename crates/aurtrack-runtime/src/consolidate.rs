//! 轨道片段并轨合并命令（`clip.consolidate`）：支持 MIDI 展平并轨与音频隔离离线并轨。

use std::collections::BTreeSet;
use std::path::Path;

use aurtrack_command::args::ClipConsolidateArgs;
use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{ClipId, MidiExpressionId, NoteId, Tick, TrackId};
use aurtrack_doc::{
    Bus, Clip, ClipContent, MidiExpressionKind, MidiExpressionPoint, Note, Project, Track,
    TrackKind,
};
use aurtrack_engine::{RenderedAudio, render_offline_with_dsp_backend};
use aurtrack_media::{DecodedAudio, WaveformPeaks, encode_wav_f32_bytes, hash_bytes};
use serde_json::json;

use crate::commands::parse_args;
use crate::media::{self, CommittedMediaImport, DecodedImport};
use crate::{RuntimeError, RuntimeEvent, RuntimeSession};

struct ConsolidatePlan {
    track_id: TrackId,
    track_kind: TrackKind,
    source_clip_ids: Vec<ClipId>,
    selected_clips: Vec<Clip>,
    min_start: Tick,
    max_end: Tick,
    total_duration: Tick,
    name: String,
}

impl RuntimeSession {
    /// 执行 `clip.consolidate`：将同一轨道上的一个或多个片段并轨合并为单个新片段（单步可撤销）。
    pub(crate) fn execute_clip_consolidate(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: ClipConsolidateArgs = parse_args(request.args)?;
        let project = self.require_project_cmd()?;
        let plan = build_consolidate_plan(project, &args)?;
        let kind_str = match plan.track_kind {
            TrackKind::Midi => "midi",
            TrackKind::Audio => "audio",
            _ => {
                return Err(CommandError::ValidationFailed(
                    "遇到未支持的轨道类型，无法执行片段并轨".to_owned(),
                ));
            },
        };

        if request.dry_run {
            let data = json!({
                "dry_run": true,
                "track_id": plan.track_id,
                "kind": kind_str,
                "source_clip_ids": plan.source_clip_ids,
                "start": plan.min_start,
                "duration": plan.total_duration,
                "name": plan.name,
            });
            return Ok(CommandResponse::ok(data, self.revision(), true));
        }

        match plan.track_kind {
            TrackKind::Midi => self.consolidate_midi_clips(&plan),
            TrackKind::Audio => self.consolidate_audio_clips(&plan),
            _ => Err(CommandError::ValidationFailed(
                "遇到未支持的轨道类型，无法执行片段并轨".to_owned(),
            )),
        }
    }

    fn consolidate_midi_clips(
        &mut self,
        plan: &ConsolidatePlan,
    ) -> Result<CommandResponse, CommandError> {
        let (notes, cc_events) = flatten_midi_clips(&plan.selected_clips, plan.min_start);
        let note_count = notes.len();
        let cc_count = cc_events.len();
        let new_clip_id = ClipId::generate();
        let consolidated = Clip::new(
            new_clip_id.clone(),
            plan.name.clone(),
            plan.min_start,
            plan.total_duration,
            ClipContent::midi(notes).with_cc_events(cc_events),
        );

        let mut next_project = self.require_project_cmd()?.clone();
        let replaced_set: BTreeSet<ClipId> = plan.source_clip_ids.iter().cloned().collect();
        let target_track = next_project
            .find_track_mut(&plan.track_id)
            .ok_or_else(|| CommandError::NotFound(format!("轨道 `{}` 不存在", plan.track_id)))?;
        replace_clips_with_consolidated(target_track, &replaced_set, consolidated);

        let label = format!("并轨 MIDI 片段「{}」", plan.name);
        let (_, undo_token) = self.doc.commit_external_mutation(label, next_project)?;
        let warnings = self.sync_engine_session_soft()?;
        let revision = self.revision();
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: cmd_ids::CLIP_CONSOLIDATE.to_owned(),
        });

        let data = json!({
            "track_id": plan.track_id,
            "kind": "midi",
            "clip_id": new_clip_id,
            "replaced_clip_ids": plan.source_clip_ids,
            "start": plan.min_start,
            "duration": plan.total_duration,
            "note_count": note_count,
            "cc_count": cc_count,
            "name": plan.name,
        });
        Ok(CommandResponse::ok(data, revision, false)
            .with_undo_token(Some(undo_token))
            .with_warnings(warnings))
    }

    fn consolidate_audio_clips(
        &mut self,
        plan: &ConsolidatePlan,
    ) -> Result<CommandResponse, CommandError> {
        let project = self.require_project_cmd()?.clone();
        let isolated = build_isolated_audio_project(&project, plan);
        let tempo_map = project.compile_tempo_map();
        let start_frame = tempo_map.tick_to_frame(plan.min_start);
        let end_frame = tempo_map.tick_to_frame(plan.max_end);
        let total_frames = end_frame
            .as_i64()
            .saturating_sub(start_frame.as_i64())
            .max(1) as u64;

        let owned_bank = if self.media_bank.sample_rate() == project.sample_rate {
            None
        } else {
            Some(
                media::resample_media_bank_for_rate(
                    &project,
                    &self.media_bank,
                    project.sample_rate,
                )
                .map_err(RuntimeError::into_command_error)?,
            )
        };
        let active_bank = owned_bank.as_ref().unwrap_or(&self.media_bank);
        let rendered = render_offline_with_dsp_backend(
            &isolated,
            active_bank,
            self.plugin_factory.as_ref(),
            self.dsp_backend_factory.as_ref(),
            start_frame,
            total_frames,
        )
        .map_err(internal_err)?;

        let mut staged =
            stage_consolidated_audio_asset(&project, self.doc.project_dir(), &plan.name, rendered)?;
        let asset_id = staged.asset.id.clone();
        let new_clip_id = ClipId::generate();
        let consolidated = Clip::new_audio(
            new_clip_id.clone(),
            plan.name.clone(),
            plan.min_start,
            plan.total_duration,
            asset_id.clone(),
        );

        let replaced_set: BTreeSet<ClipId> = plan.source_clip_ids.iter().cloned().collect();
        let target_track = staged
            .next_project
            .find_track_mut(&plan.track_id)
            .ok_or_else(|| CommandError::NotFound(format!("轨道 `{}` 不存在", plan.track_id)))?;
        replace_clips_with_consolidated(target_track, &replaced_set, consolidated);

        let mut next_bank = self.media_bank.clone();
        next_bank
            .insert_decoded(asset_id.clone(), staged.decoded)
            .map_err(internal_err)?;

        let label = format!("并轨音频片段「{}」", plan.name);
        let (_, undo_token) = self
            .doc
            .commit_external_mutation(label, staged.next_project)?;
        self.media_bank = next_bank;
        self.waveform_cache.insert(asset_id.clone(), staged.peaks);
        if let Some((rel_path, bytes)) = staged.pending_bytes {
            self.pending_media_bytes.insert(rel_path, bytes);
        }

        let warnings = self.sync_engine_session_soft()?;
        let revision = self.revision();
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: cmd_ids::CLIP_CONSOLIDATE.to_owned(),
        });

        let data = json!({
            "track_id": plan.track_id,
            "kind": "audio",
            "clip_id": new_clip_id,
            "asset_id": asset_id,
            "frames": total_frames,
            "replaced_clip_ids": plan.source_clip_ids,
            "start": plan.min_start,
            "duration": plan.total_duration,
            "name": plan.name,
        });
        Ok(CommandResponse::ok(data, revision, false)
            .with_undo_token(Some(undo_token))
            .with_warnings(warnings))
    }
}

fn build_consolidate_plan(
    project: &Project,
    args: &ClipConsolidateArgs,
) -> Result<ConsolidatePlan, CommandError> {
    if args.clip_ids.is_empty() {
        return Err(CommandError::InvalidArgs(
            "待并轨片段列表 clip_ids 不能为空".to_owned(),
        ));
    }

    let mut seen = BTreeSet::new();
    let mut source_clip_ids = Vec::with_capacity(args.clip_ids.len());
    for cid in &args.clip_ids {
        if seen.insert(cid.clone()) {
            source_clip_ids.push(cid.clone());
        }
    }

    let track = project
        .find_track(&args.track_id)
        .ok_or_else(|| CommandError::NotFound(format!("轨道 `{}` 不存在", args.track_id)))?;
    if track.is_frozen() {
        return Err(CommandError::ValidationFailed(format!(
            "轨道「{}」已冻结，请先解冻后再执行片段并轨",
            track.name
        )));
    }

    let mut selected_clips = Vec::with_capacity(source_clip_ids.len());
    let mut min_start = Tick(i64::MAX);
    let mut max_end = Tick(i64::MIN);
    for cid in &source_clip_ids {
        let Some(clip) = track.clips.iter().find(|item| &item.id == cid) else {
            return Err(CommandError::NotFound(format!(
                "轨道 `{}` 中不存在片段 `{cid}`",
                args.track_id
            )));
        };
        let content_matches = matches!(
            (track.kind, &clip.content),
            (TrackKind::Midi, ClipContent::Midi { .. })
                | (TrackKind::Audio, ClipContent::Audio { .. })
        );
        if !content_matches {
            return Err(CommandError::ValidationFailed(format!(
                "片段 `{cid}` 的内容类型与轨道 `{}` 不匹配",
                args.track_id
            )));
        }
        min_start = min_start.min(clip.start);
        max_end = max_end.max(clip.end());
        selected_clips.push(clip.clone());
    }

    if min_start < Tick::ZERO {
        return Err(CommandError::ValidationFailed(format!(
            "并轨区间起始刻不能为负数：{}",
            min_start.as_i64()
        )));
    }
    let total_duration = Tick(max_end.as_i64().saturating_sub(min_start.as_i64()));
    if total_duration <= Tick::ZERO {
        return Err(CommandError::ValidationFailed(
            "所选片段的时间并集总时长必须大于 0".to_owned(),
        ));
    }

    let first_name = selected_clips
        .first()
        .map_or("片段", |clip| clip.name.as_str());
    let name = args
        .name
        .as_deref()
        .map(str::trim)
        .filter(|trimmed| !trimmed.is_empty())
        .map_or_else(|| format!("{first_name} 并轨"), ToOwned::to_owned);

    Ok(ConsolidatePlan {
        track_id: args.track_id.clone(),
        track_kind: track.kind,
        source_clip_ids,
        selected_clips,
        min_start,
        max_end,
        total_duration,
        name,
    })
}

fn flatten_midi_clips(clips: &[Clip], min_start: Tick) -> (Vec<Note>, Vec<MidiExpressionPoint>) {
    let mut active: Vec<&Clip> = clips.iter().filter(|clip| !clip.muted).collect();
    active.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.id.cmp(&b.id)));

    let mut out_notes = Vec::new();
    let mut out_cc = Vec::new();
    for clip in active {
        let ClipContent::Midi { notes, cc_events } = &clip.content else {
            continue;
        };
        if let Some(period) = clip.effective_loop_length()
            && period < clip.duration
        {
            let mut iter_start = Tick::ZERO;
            while iter_start < clip.duration {
                let iter_end = iter_start.saturating_add(period).min(clip.duration);
                let window_start = clip.start.saturating_add(iter_start);
                let window_end = clip.start.saturating_add(iter_end);
                append_midi_window(
                    window_start,
                    window_end,
                    Some(period),
                    min_start,
                    notes,
                    cc_events,
                    &mut out_notes,
                    &mut out_cc,
                );
                let next_iter = iter_start.saturating_add(period);
                if next_iter <= iter_start {
                    break;
                }
                iter_start = next_iter;
            }
        } else {
            append_midi_window(
                clip.start,
                clip.end(),
                None,
                min_start,
                notes,
                cc_events,
                &mut out_notes,
                &mut out_cc,
            );
        }
    }

    out_notes.sort_by_key(|note| (note.start, note.pitch, note.duration));
    out_cc.sort_by(|a, b| {
        a.tick
            .cmp(&b.tick)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });
    (out_notes, out_cc)
}

#[allow(clippy::too_many_arguments)]
fn append_midi_window(
    window_start: Tick,
    window_end: Tick,
    max_rel_tick: Option<Tick>,
    origin: Tick,
    notes: &[Note],
    cc_events: &[MidiExpressionPoint],
    out_notes: &mut Vec<Note>,
    out_cc: &mut Vec<MidiExpressionPoint>,
) {
    for note in notes {
        if note.start < Tick::ZERO {
            continue;
        }
        if let Some(period) = max_rel_tick
            && note.start >= period
        {
            continue;
        }
        let abs_start = window_start.saturating_add(note.start);
        if abs_start >= window_end {
            continue;
        }
        let abs_end = abs_start.saturating_add(note.duration).min(window_end);
        let dur_ticks = abs_end.as_i64().saturating_sub(abs_start.as_i64());
        if dur_ticks <= 0 {
            continue;
        }
        let rel_start = Tick(abs_start.as_i64().saturating_sub(origin.as_i64()));
        out_notes.push(
            Note::new(NoteId::generate(), note.pitch, rel_start, Tick(dur_ticks))
                .with_velocity(note.velocity),
        );
    }

    for point in cc_events {
        if point.tick < Tick::ZERO {
            continue;
        }
        if let Some(period) = max_rel_tick
            && point.tick >= period
        {
            continue;
        }
        let abs_tick = window_start.saturating_add(point.tick);
        if abs_tick >= window_end {
            continue;
        }
        let rel_tick = Tick(abs_tick.as_i64().saturating_sub(origin.as_i64()));
        let cloned = match point.kind {
            MidiExpressionKind::Cc { controller } => MidiExpressionPoint::cc(
                MidiExpressionId::generate(),
                rel_tick,
                controller,
                point.value,
            ),
            MidiExpressionKind::PitchBend => {
                MidiExpressionPoint::pitch_bend(MidiExpressionId::generate(), rel_tick, point.value)
            },
            _ => continue,
        };
        out_cc.push(cloned);
    }
}

fn build_isolated_audio_project(project: &Project, plan: &ConsolidatePlan) -> Project {
    let bar_ticks = project.time_signature.ticks_per_bar().as_i64().max(1) as u64;
    let req_ticks = plan.max_end.as_i64().max(1) as u64;
    let required_bars = u32::try_from(req_ticks.div_ceil(bar_ticks))
        .unwrap_or(u32::MAX)
        .max(project.length_bars)
        .max(1);

    let mut isolated_track = Track::new(
        plan.track_id.clone(),
        "consolidate-source",
        TrackKind::Audio,
    )
    .with_output_bus(Bus::master_id());
    isolated_track.clips.clone_from(&plan.selected_clips);

    let mut isolated = Project::new("consolidate-isolated")
        .with_sample_rate(project.sample_rate)
        .with_tempo(project.tempo)
        .with_time_signature(project.time_signature)
        .with_length_bars(required_bars)
        .with_auto_crossfade(project.auto_crossfade)
        .with_track(isolated_track);
    let total_ticks = isolated.total_ticks();
    isolated = isolated.with_loop_range(false, Tick::ZERO, total_ticks);
    isolated.tempo_events.clone_from(&project.tempo_events);
    isolated
        .time_sig_events
        .clone_from(&project.time_sig_events);
    isolated.assets.clone_from(&project.assets);
    isolated.groups.clear();
    isolated
}

fn stage_consolidated_audio_asset(
    project: &Project,
    project_dir: Option<&Path>,
    name: &str,
    rendered: RenderedAudio,
) -> Result<CommittedMediaImport, CommandError> {
    let sample_rate = rendered.sample_rate;
    let wav_bytes =
        encode_wav_f32_bytes(sample_rate, &rendered.left, &rendered.right).map_err(internal_err)?;
    let hash = hash_bytes(&wav_bytes);
    let decoded = DecodedAudio::new(sample_rate, rendered.left, rendered.right, hash)
        .map_err(internal_err)?;
    let peaks = WaveformPeaks::from_audio(&decoded).map_err(internal_err)?;
    let prepared = DecodedImport {
        raw_bytes: wav_bytes,
        ext: "wav".to_owned(),
        display_name: format!("{name}.wav"),
        decoded,
        peaks,
    };
    media::stage_media_import(project, project_dir, prepared)
}

fn replace_clips_with_consolidated(
    track: &mut Track,
    replaced_ids: &BTreeSet<ClipId>,
    consolidated: Clip,
) {
    let insert_pos = track
        .clips
        .iter()
        .position(|clip| replaced_ids.contains(&clip.id))
        .unwrap_or(track.clips.len());
    track.clips.retain(|clip| !replaced_ids.contains(&clip.id));
    let bounded = insert_pos.min(track.clips.len());
    track.clips.insert(bounded, consolidated);
}

fn internal_err(err: impl std::fmt::Display) -> CommandError {
    CommandError::InternalError(err.to_string())
}
