use std::fs;
use std::path::Path;

use aurtrack_command::args::{
    MediaImportArgs, ProjectExportArchiveArgs, ProjectSaveArgs, RenderWavArgs,
};
use aurtrack_command::{CommandError, CommandRequest, CommandResponse};
use aurtrack_core::{Frame, SampleRate, Tick};
use aurtrack_doc::{Project, export_archive, save_folder, validate_project};
use aurtrack_engine::{RenderedAudio, render_offline_with_dsp_backend};
use aurtrack_media::write_wav_f32;
use serde_json::{Value, json};

use super::{parse_args, resolve_save_dir};
use crate::media;
use crate::plugin::{capture_project_clap_states, project_has_clap_plugins};
use crate::{RuntimeError, RuntimeEvent, RuntimeSession};

impl RuntimeSession {
    pub(crate) fn execute_render_wav(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: RenderWavArgs = parse_args(request.args)?;
        if args.output_path.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "输出 WAV 文件路径不能为空".to_owned(),
            ));
        }

        let project = self.require_project_cmd()?.clone();
        let (start_frame, total_frames, render_sr) = resolve_render_window(&project, &args)?;
        let duration_seconds = Frame(total_frames as i64).to_seconds(render_sr);

        if request.dry_run {
            validate_project(&project)
                .map_err(|err| CommandError::ValidationFailed(err.to_string()))?;
            let data = json!({
                "output_path": args.output_path,
                "sample_rate": render_sr,
                "frames": total_frames,
                "duration_seconds": duration_seconds,
                "analysis": Value::Null,
            });
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }

        let rendered =
            self.render_project_offline(&project, render_sr, start_frame, total_frames)?;

        let out_path = Path::new(&args.output_path);
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| {
                CommandError::InternalError(format!(
                    "创建导出 WAV 父目录 `{}` 失败：{err}",
                    parent.display()
                ))
            })?;
        }
        write_wav_f32(
            out_path,
            rendered.sample_rate,
            &rendered.left,
            &rendered.right,
        )
        .map_err(|err| CommandError::InternalError(err.to_string()))?;

        let analysis = args.analyze.then_some(rendered.analysis);
        let data = json!({
            "output_path": args.output_path,
            "sample_rate": rendered.sample_rate,
            "frames": rendered.frames() as u64,
            "duration_seconds": duration_seconds,
            "analysis": analysis,
        });
        Ok(CommandResponse::ok(data, self.doc.revision(), false))
    }

    pub(crate) fn execute_media_import(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: MediaImportArgs = parse_args(request.args)?;
        let project = self.require_project_cmd()?.clone();
        let prepared = media::decode_import_source(&args)?;

        if request.dry_run {
            let existing = project.find_asset_by_blake3(prepared.decoded.hash.as_str());
            let data = json!({
                "asset_id": existing.map(|asset| &asset.id),
                "name": prepared.display_name,
                "blake3": prepared.decoded.hash.as_str(),
                "sample_rate": prepared.decoded.sample_rate,
                "frames": prepared.decoded.frames() as u64,
                "channels": 2_u16,
                "deduplicated": existing.is_some(),
                "imported": false,
            });
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }

        let staged = media::stage_media_import(&project, self.doc.project_dir(), prepared)?;
        if let Some((rel_path, bytes)) = staged.pending_bytes {
            self.pending_media_bytes.insert(rel_path, bytes);
        }
        self.media_bank
            .insert_decoded(staged.asset.id.clone(), staged.decoded)
            .map_err(|err| CommandError::InternalError(err.to_string()))?;
        self.waveform_cache
            .insert(staged.asset.id.clone(), staged.peaks);

        let data = json!({
            "asset_id": staged.asset.id,
            "name": staged.asset.name,
            "relative_path": staged.asset.relative_path,
            "blake3": staged.asset.blake3,
            "sample_rate": staged.asset.sample_rate,
            "frames": staged.asset.frames,
            "channels": staged.asset.channels,
            "deduplicated": staged.deduplicated,
            "imported": true,
        });

        if staged.deduplicated {
            return Ok(CommandResponse::ok(data, self.doc.revision(), false));
        }

        let (revision, undo_token) = self
            .doc
            .commit_external_mutation("media.import", staged.next_project)?;
        let warnings = self.sync_engine_session_soft()?;
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: "media.import".to_owned(),
        });
        Ok(CommandResponse::ok(data, revision, false)
            .with_undo_token(Some(undo_token))
            .with_warnings(warnings))
    }

    pub(crate) fn execute_project_save_enriched(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: ProjectSaveArgs = parse_args(request.args)?;
        let target_dir = resolve_save_dir(args.dir.as_deref(), self.doc.project_dir())?;
        let project = self.require_project_cmd()?.clone();
        let saved_name = self.save_enriched_project(&project, &target_dir)?;

        self.doc.set_project_dir(Some(target_dir.clone()));
        self.pending_media_bytes.clear();

        let data = json!({
            "dir": target_dir.to_string_lossy(),
            "saved": true,
            "name": saved_name,
        });
        Ok(CommandResponse::ok(data, self.doc.revision(), false))
    }

    pub(crate) fn execute_project_export_archive_enriched(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: ProjectExportArchiveArgs = parse_args(request.args)?;
        if args.archive_path.trim().is_empty() {
            return Err(CommandError::ValidationFailed(
                "归档文件路径不能为空白字符串".to_owned(),
            ));
        }

        let source_dir = resolve_save_dir(args.project_dir.as_deref(), self.doc.project_dir())?;
        let same_as_session = self
            .doc
            .project_dir()
            .is_some_and(|dir| dir == source_dir.as_path());

        if same_as_session && let Some(mem_project) = self.doc.project().cloned() {
            let _ = self.save_enriched_project(&mem_project, &source_dir)?;
            self.pending_media_bytes.clear();
        }

        export_archive(&source_dir, Path::new(&args.archive_path))?;

        let data = json!({
            "project_dir": source_dir.to_string_lossy(),
            "archive_path": args.archive_path,
            "exported": true,
        });
        Ok(CommandResponse::ok(data, self.doc.revision(), false))
    }

    fn save_enriched_project(
        &self,
        project: &Project,
        target_dir: &Path,
    ) -> Result<String, CommandError> {
        let to_save = if project_has_clap_plugins(project) {
            capture_project_clap_states(project).map_err(RuntimeError::into_command_error)?
        } else {
            project.clone()
        };

        media::materialize_media_for_save(
            &to_save,
            self.doc.project_dir(),
            target_dir,
            &self.pending_media_bytes,
            &self.waveform_cache,
        )
        .map_err(RuntimeError::into_command_error)?;

        save_folder(&to_save, target_dir)?;
        Ok(to_save.name)
    }

    fn render_project_offline(
        &self,
        project: &Project,
        render_sr: SampleRate,
        start_frame: Frame,
        total_frames: u64,
    ) -> Result<RenderedAudio, CommandError> {
        if render_sr == project.sample_rate {
            return render_offline_with_dsp_backend(
                project,
                &self.media_bank,
                self.plugin_factory.as_ref(),
                self.dsp_backend_factory.as_ref(),
                start_frame,
                total_frames,
            )
            .map_err(|err| CommandError::InternalError(err.to_string()));
        }

        let mut overridden = project.clone();
        overridden.sample_rate = render_sr;
        let aligned_bank =
            media::resample_media_bank_for_rate(&overridden, &self.media_bank, render_sr)
                .map_err(RuntimeError::into_command_error)?;
        render_offline_with_dsp_backend(
            &overridden,
            &aligned_bank,
            self.plugin_factory.as_ref(),
            self.dsp_backend_factory.as_ref(),
            start_frame,
            total_frames,
        )
        .map_err(|err| CommandError::InternalError(err.to_string()))
    }
}

fn resolve_render_window(
    project: &Project,
    args: &RenderWavArgs,
) -> Result<(Frame, u64, SampleRate), CommandError> {
    let start_tick = args.start_tick.unwrap_or(Tick::ZERO);
    let end_tick = args.end_tick.unwrap_or_else(|| project.total_ticks());
    if start_tick < Tick::ZERO {
        return Err(CommandError::ValidationFailed(format!(
            "渲染起始音乐刻不能为负数：{}",
            start_tick.as_i64()
        )));
    }
    if end_tick <= start_tick {
        return Err(CommandError::ValidationFailed(format!(
            "渲染结束音乐刻（{}）必须严格大于起始音乐刻（{}）",
            end_tick.as_i64(),
            start_tick.as_i64()
        )));
    }

    let render_sr = match args.sample_rate {
        Some(rate) => SampleRate::new(rate.as_u32())?,
        None => project.sample_rate,
    };
    let start_frame = start_tick.to_frame(project.tempo, render_sr);
    let end_frame = end_tick.to_frame(project.tempo, render_sr);
    if end_frame <= start_frame {
        return Err(CommandError::ValidationFailed(
            "换算后的渲染采样帧区间为空，请增大起止音乐刻差值".to_owned(),
        ));
    }

    let total_frames = (end_frame.as_i64() - start_frame.as_i64()) as u64;
    Ok((start_frame, total_frames, render_sr))
}
