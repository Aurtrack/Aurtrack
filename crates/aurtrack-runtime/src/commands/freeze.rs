use std::path::Path;

use aurtrack_command::args::TrackFreezeArgs;
use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{Frame, SampleRate, Tick, TrackId};
use aurtrack_doc::{DeviceSlot, Project, TrackFreezeState};
use aurtrack_engine::{LoadedMediaBank, RenderedAudio, render_track_pre_fader_with_dsp_backend};
use aurtrack_media::{DecodedAudio, WaveformPeaks, encode_wav_f32_bytes, hash_bytes};
use serde_json::json;

use super::parse_args;
use crate::media::{self, CommittedMediaImport, DecodedImport};
use crate::{RecordingPhase, RuntimeError, RuntimeEvent, RuntimeSession};

/// 轨道冻结默认与最大尾音渲染时长（秒）。
const DEFAULT_TAIL_SECONDS: f64 = 2.0;
const MAX_TAIL_SECONDS: f64 = 30.0;

struct FreezePlan {
    track_name: String,
    sample_rate: SampleRate,
    tail_frames: u64,
    total_frames: u64,
}

impl RuntimeSession {
    pub(crate) fn execute_track_freeze(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: TrackFreezeArgs = parse_args(request.args)?;
        if self.recording.phase != RecordingPhase::Idle {
            return Err(CommandError::ValidationFailed(
                "当前正在录音或预备拍期间，请先停止录音后再冻结轨道".to_owned(),
            ));
        }
        let plan = build_freeze_plan(self.require_project_cmd()?, &args)?;
        if request.dry_run {
            let data = json!({
                "dry_run": true,
                "track_id": args.track_id,
                "frames": plan.total_frames,
                "tail_frames": plan.tail_frames,
                "sample_rate": plan.sample_rate.as_u32(),
            });
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }

        let project = self.require_project_cmd()?.clone();
        let (rendered, mut next_bank) = self.render_freeze_stem(&project, &args.track_id, &plan)?;
        let peak_db = rendered.analysis.peak_db;
        let rendered_sr = rendered.sample_rate;
        let mut staged =
            stage_freeze_asset(&project, self.doc.project_dir(), &args.track_id, rendered)?;
        let asset_id = staged.asset.id.clone();
        let target_track = staged
            .next_project
            .find_track_mut(&args.track_id)
            .ok_or_else(|| CommandError::NotFound(format!("轨道 `{}` 不存在", args.track_id)))?;
        target_track.freeze = Some(TrackFreezeState::new(
            asset_id.clone(),
            plan.total_frames,
            rendered_sr,
            plan.tail_frames,
        ));
        next_bank
            .insert_decoded(asset_id.clone(), staged.decoded)
            .map_err(internal_err)?;

        let label = format!("冻结轨道「{}」", plan.track_name);
        let (_, undo_token) = self
            .doc
            .commit_external_mutation(label, staged.next_project)?;
        self.media_bank = next_bank;
        self.waveform_cache.insert(asset_id.clone(), staged.peaks);
        if let Some((rel_path, bytes)) = staged.pending_bytes {
            self.pending_media_bytes.insert(rel_path, bytes);
        }
        if self.recording.armed_track().as_ref() == Some(&args.track_id) {
            self.recording.set_armed(None);
        }
        self.close_track_clap_guis(&args.track_id);

        let warnings = self.sync_engine_session_soft()?;
        let revision = self.revision();
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: cmd_ids::TRACK_FREEZE.to_owned(),
        });
        let data = json!({
            "track_id": args.track_id,
            "asset_id": asset_id,
            "frames": plan.total_frames,
            "tail_frames": plan.tail_frames,
            "sample_rate": rendered_sr.as_u32(),
            "peak_db": peak_db,
        });
        Ok(CommandResponse::ok(data, revision, false)
            .with_undo_token(Some(undo_token))
            .with_warnings(warnings))
    }

    fn render_freeze_stem(
        &self,
        project: &Project,
        track_id: &TrackId,
        plan: &FreezePlan,
    ) -> Result<(RenderedAudio, LoadedMediaBank), CommandError> {
        let (bank, owned_bank) = if self.media_bank.sample_rate() == plan.sample_rate {
            (&self.media_bank, None)
        } else {
            let aligned =
                media::resample_media_bank_for_rate(project, &self.media_bank, plan.sample_rate)
                    .map_err(RuntimeError::into_command_error)?;
            (self.media_bank(), Some(aligned))
        };
        let active_bank = owned_bank.as_ref().unwrap_or(bank);
        let rendered = render_track_pre_fader_with_dsp_backend(
            project,
            active_bank,
            self.plugin_factory.as_ref(),
            self.dsp_backend_factory.as_ref(),
            track_id,
            Frame::ZERO,
            plan.total_frames,
        )
        .map_err(internal_err)?;
        let next_bank = owned_bank.unwrap_or_else(|| self.media_bank.clone());
        Ok((rendered, next_bank))
    }

    fn close_track_clap_guis(&self, track_id: &TrackId) {
        let Some(track) = self.doc.project().and_then(|p| p.find_track(track_id)) else {
            return;
        };
        for slot in &track.devices {
            if let DeviceSlot::ClapPlugin { id, .. } = slot
                && let Some(handle) = self.resolve_clap_gui(id)
            {
                handle.close();
            }
        }
    }
}

fn build_freeze_plan(
    project: &Project,
    args: &TrackFreezeArgs,
) -> Result<FreezePlan, CommandError> {
    let tail_seconds = args.tail_seconds.unwrap_or(DEFAULT_TAIL_SECONDS);
    if !tail_seconds.is_finite() || !(0.0..=MAX_TAIL_SECONDS).contains(&tail_seconds) {
        return Err(CommandError::InvalidArgs(format!(
            "尾音渲染时长 tail_seconds 必须落在 0.0..={MAX_TAIL_SECONDS} 秒之间：{tail_seconds}"
        )));
    }
    let track = project
        .find_track(&args.track_id)
        .ok_or_else(|| CommandError::NotFound(format!("轨道 `{}` 不存在", args.track_id)))?;
    if track.is_frozen() {
        return Err(CommandError::ValidationFailed(format!(
            "轨道「{}」已处于冻结状态",
            track.name
        )));
    }
    let max_end_tick = track
        .clips
        .iter()
        .map(|clip| clip.start.as_i64().saturating_add(clip.duration.as_i64()))
        .max()
        .unwrap_or(0);
    if max_end_tick <= 0 {
        return Err(CommandError::ValidationFailed(
            "该轨道为空，无需冻结".to_owned(),
        ));
    }
    let sample_rate = project.sample_rate;
    let tempo_map = project.compile_tempo_map();
    let base_frames = tempo_map.tick_to_frame(Tick(max_end_tick)).as_i64().max(1) as u64;
    let tail_frames = (tail_seconds * sample_rate.as_f64()).round() as u64;
    Ok(FreezePlan {
        track_name: track.name.clone(),
        sample_rate,
        tail_frames,
        total_frames: base_frames.saturating_add(tail_frames),
    })
}

fn stage_freeze_asset(
    project: &Project,
    project_dir: Option<&Path>,
    track_id: &TrackId,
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
        display_name: format!("freeze-{}.wav", track_id.as_str()),
        decoded,
        peaks,
    };
    media::stage_media_import(project, project_dir, prepared)
}

fn internal_err(err: impl std::fmt::Display) -> CommandError {
    CommandError::InternalError(err.to_string())
}
