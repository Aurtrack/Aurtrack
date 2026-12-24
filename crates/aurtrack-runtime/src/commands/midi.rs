use std::path::Path;

use aurtrack_command::args::{MidiExportArgs, MidiImportArgs};
use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{Tempo, Tick};
use aurtrack_doc::{Project, Track, TrackKind};
use aurtrack_media::{MidiFileTrack, export_midi_bytes, import_midi_bytes};
use serde_json::json;

use super::midi_io::{
    apply_imported_tracks, expand_project_bars, flatten_midi_track, read_midi_file_bounded,
    validate_midi_import_target, write_bytes_atomically,
};
use super::parse_args;
use crate::{RuntimeEvent, RuntimeSession};

impl RuntimeSession {
    pub(crate) fn execute_midi_import(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: MidiImportArgs = parse_args(request.args)?;
        let project = self.require_project_cmd()?;
        if args.path.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "MIDI 文件路径不能为空".to_owned(),
            ));
        }
        let base_tick = args.start_tick.unwrap_or(Tick::ZERO);
        if base_tick < Tick::ZERO {
            return Err(CommandError::ValidationFailed(format!(
                "MIDI 导入起始刻不能为负数：{}",
                base_tick.as_i64()
            )));
        }
        if let Some(ref tid) = args.target_track_id {
            validate_midi_import_target(project, tid)?;
        }

        let src_path = Path::new(&args.path);
        let bytes = read_midi_file_bounded(src_path)?;
        let imported = import_midi_bytes(&bytes)
            .map_err(|err| CommandError::ValidationFailed(err.to_string()))?;
        if imported.tracks.is_empty() {
            return Err(CommandError::ValidationFailed(
                "MIDI 文件中未包含任何音符".to_owned(),
            ));
        }
        let total_notes: usize = imported.tracks.iter().map(|mt| mt.notes.len()).sum();
        let total_cc_events: usize = imported.tracks.iter().map(|mt| mt.cc_events.len()).sum();

        if request.dry_run {
            let data = json!({
                "dry_run": true,
                "track_count": imported.tracks.len(),
                "total_notes": total_notes,
                "total_cc_events": total_cc_events,
                "tempo_bpm": imported.tempo_bpm,
                "source_ppq": imported.source_ppq,
            });
            return Ok(CommandResponse::ok(data, self.revision(), true));
        }

        let mut next_project = project.clone();
        let applied_tempo = if args.apply_tempo {
            apply_midi_clock(
                &mut next_project,
                imported.tempo_bpm,
                imported.time_signature,
            )
        } else {
            false
        };
        let (imported_tracks, created_clip_ids, max_end) = apply_imported_tracks(
            &mut next_project,
            src_path,
            args.target_track_id.as_ref(),
            base_tick,
            &imported.tracks,
        )?;
        expand_project_bars(&mut next_project, max_end);

        let label = format!("导入 MIDI（{} 轨）", created_clip_ids.len());
        let (_, undo_token) = self.doc.commit_external_mutation(label, next_project)?;
        let revision = self.revision();
        let warnings = self.sync_engine_session_soft()?;
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: cmd_ids::MIDI_IMPORT.to_owned(),
        });

        let data = json!({
            "imported_tracks": imported_tracks,
            "created_clip_ids": created_clip_ids,
            "total_notes": total_notes,
            "total_cc_events": total_cc_events,
            "tempo_bpm": imported.tempo_bpm,
            "applied_tempo": applied_tempo,
        });
        Ok(CommandResponse::ok(data, revision, false)
            .with_undo_token(Some(undo_token))
            .with_warnings(warnings))
    }

    pub(crate) fn execute_midi_export(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: MidiExportArgs = parse_args(request.args)?;
        let project = self.require_project_cmd()?;
        if args.output_path.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "输出 MIDI 文件路径不能为空".to_owned(),
            ));
        }
        let selected = select_export_tracks(project, args.track_id.as_ref())?;
        let tracks: Vec<MidiFileTrack> = selected
            .into_iter()
            .filter_map(flatten_midi_track)
            .collect();
        if tracks.is_empty() {
            return Err(CommandError::ValidationFailed(
                "没有可导出的 MIDI 音符".to_owned(),
            ));
        }
        let total_notes: usize = tracks.iter().map(|mt| mt.notes.len()).sum();
        let total_cc_events: usize = tracks.iter().map(|mt| mt.cc_events.len()).sum();

        if request.dry_run {
            let data = json!({
                "dry_run": true,
                "track_count": tracks.len(),
                "total_notes": total_notes,
                "total_cc_events": total_cc_events,
                "output_path": args.output_path,
            });
            return Ok(CommandResponse::ok(data, self.revision(), true));
        }

        let bytes = export_midi_bytes(&tracks, project.tempo, project.time_signature)
            .map_err(|err| CommandError::InternalError(err.to_string()))?;
        write_bytes_atomically(Path::new(&args.output_path), &bytes)?;

        let data = json!({
            "output_path": args.output_path,
            "track_count": tracks.len(),
            "total_notes": total_notes,
            "total_cc_events": total_cc_events,
            "bytes_written": bytes.len(),
        });
        Ok(CommandResponse::ok(data, self.revision(), false))
    }
}

fn apply_midi_clock(
    project: &mut Project,
    tempo_bpm: Option<f64>,
    time_sig: Option<aurtrack_core::TimeSignature>,
) -> bool {
    let mut applied = false;
    if let Some(bpm) = tempo_bpm
        && let Ok(tempo) = Tempo::new(bpm)
    {
        project.tempo = tempo;
        applied = true;
    }
    if let Some(sig) = time_sig {
        project.time_signature = sig;
    }
    applied
}

fn select_export_tracks<'a>(
    project: &'a Project,
    track_id: Option<&aurtrack_core::TrackId>,
) -> Result<Vec<&'a Track>, CommandError> {
    let Some(tid) = track_id else {
        return Ok(project
            .tracks
            .iter()
            .filter(|track| track.kind == TrackKind::Midi)
            .collect());
    };
    let track = project
        .find_track(tid)
        .ok_or_else(|| CommandError::NotFound(format!("轨道 `{tid}` 不存在")))?;
    if track.kind != TrackKind::Midi {
        return Err(CommandError::ValidationFailed(format!(
            "轨道 `{tid}` 不是 MIDI 轨道，无法导出 MIDI"
        )));
    }
    Ok(vec![track])
}
