use std::ffi::OsStr;
use std::path::Path;

use aurtrack_command::args::{PresetExportArgs, PresetImportArgs};
use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::AssetId;
use aurtrack_doc::{
    ImportedPresetMedia, Project, export_preset, import_preset, inspect_preset_archive,
};
use aurtrack_engine::LoadedMediaBank;
use aurtrack_media::{WaveformPeaks, decode_bytes};
use serde_json::json;

use super::parse_args;
use crate::presets::{
    attach_mounted_device, build_export_options, extract_slot_defaults, resolve_mount_target,
};
use crate::{RuntimeError, RuntimeEvent, RuntimeSession, media};

type StagedMedia = (Option<LoadedMediaBank>, Vec<(AssetId, WaveformPeaks)>);

impl RuntimeSession {
    pub(crate) fn execute_preset_export(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: PresetExportArgs = parse_args(request.args)?;
        if args.output_path.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "输出预设归档文件路径不能为空".to_owned(),
            ));
        }

        let project = self.require_project_cmd()?;
        if !project.groups.contains_key(&args.group_id) {
            return Err(CommandError::NotFound(format!(
                "节点组 `{}` 不存在",
                args.group_id
            )));
        }
        let slot_defaults = args
            .device_id
            .as_ref()
            .map(|slot_id| extract_slot_defaults(project, slot_id))
            .transpose()?;

        if request.dry_run {
            let data = json!({
                "dry_run": true,
                "group_id": args.group_id,
                "output_path": args.output_path,
            });
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }

        let project_dir = self.doc.project_dir();
        let output_path = args.output_path.clone();
        let options = build_export_options(args, slot_defaults, project_dir);
        let report = export_preset(
            project,
            project_dir,
            &self.pending_media_bytes,
            &options,
            Path::new(&output_path),
        )?;

        let data = json!({
            "group_id": report.root_group_id,
            "output_path": output_path,
            "group_count": report.group_count,
            "asset_count": report.asset_count,
            "total_bytes": report.total_bytes,
            "has_ui_layout": report.has_ui_layout,
        });
        Ok(CommandResponse::ok(data, self.doc.revision(), false))
    }

    pub(crate) fn execute_preset_import(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: PresetImportArgs = parse_args(request.args)?;
        if args.archive_path.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "预设归档文件路径不能为空".to_owned(),
            ));
        }

        let project = self.require_project_cmd()?;
        let archive_path = Path::new(&args.archive_path);
        if !archive_path.is_file() {
            return Err(CommandError::NotFound(format!(
                "预设归档文件不存在：{}",
                archive_path.display()
            )));
        }
        let mount_target = args
            .mount_target_id
            .as_deref()
            .map(|raw_id| resolve_mount_target(project, raw_id))
            .transpose()?;

        if request.dry_run {
            return preview_preset_import(archive_path, self.doc.revision());
        }

        let mut next_project = project.clone();
        let report = import_preset(archive_path, &mut next_project, self.doc.project_dir())?;
        let staged_media =
            stage_imported_media(&next_project, &self.media_bank, &report.imported_media)?;

        let defaults = (
            report.default_params,
            report.default_polyphony,
            report.default_asset_id,
        );
        let mounted_device_id = mount_target
            .map(|target| {
                attach_mounted_device(&mut next_project, &target, &report.root_group_id, defaults)
            })
            .transpose()?;

        let (_, undo_token) = self
            .doc
            .commit_external_mutation(format!("导入预设「{}」", report.name), next_project)?;
        let revision = self.revision();
        self.apply_staged_preset_media(staged_media, report.imported_media);

        let mut warnings = report.warnings;
        warnings.extend(self.sync_engine_session_soft()?);
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: cmd_ids::PRESET_IMPORT.to_owned(),
        });

        let data = json!({
            "root_group_id": report.root_group_id,
            "original_root_group_id": report.original_root_group_id,
            "name": report.name,
            "is_instrument": report.is_instrument,
            "group_count": report.group_count,
            "asset_count": report.asset_count,
            "renamed_groups": report.renamed_groups,
            "mounted_device_id": mounted_device_id,
            "ui_layout_json": report.ui_layout_json,
            "warnings": warnings,
        });
        Ok(CommandResponse::ok(data, revision, false)
            .with_undo_token(Some(undo_token))
            .with_warnings(warnings))
    }

    fn apply_staged_preset_media(
        &mut self,
        (staged_bank, staged_peaks): StagedMedia,
        imported_media: Vec<ImportedPresetMedia>,
    ) {
        if let Some(next_bank) = staged_bank {
            self.media_bank = next_bank;
        }
        let peaks_dir = self.doc.project_dir().map(media::peaks_cache_dir);
        for (asset_id, peaks) in staged_peaks {
            if let Some(dir) = peaks_dir.as_deref() {
                let _ = peaks.save_to_cache(dir);
            }
            self.waveform_cache.insert(asset_id, peaks);
        }
        if self.doc.project_dir().is_none() {
            for item in imported_media {
                self.pending_media_bytes
                    .insert(item.relative_path, item.bytes);
            }
        }
    }
}

fn preview_preset_import(
    archive_path: &Path,
    revision: u64,
) -> Result<CommandResponse, CommandError> {
    let summary = inspect_preset_archive(archive_path)?;
    let data = json!({
        "dry_run": true,
        "name": summary.name,
        "is_instrument": summary.is_instrument,
        "group_count": summary.group_count,
        "node_count": summary.node_count,
        "has_repeat_zone": summary.has_repeat_zone,
        "has_samples": summary.has_samples,
    });
    Ok(CommandResponse::ok(data, revision, true))
}

fn stage_imported_media(
    project: &Project,
    current_bank: &LoadedMediaBank,
    imported: &[ImportedPresetMedia],
) -> Result<StagedMedia, CommandError> {
    if imported.is_empty() {
        return Ok((None, Vec::new()));
    }
    let mut next_bank = if current_bank.sample_rate() == project.sample_rate {
        current_bank.clone()
    } else {
        media::resample_media_bank_for_rate(project, current_bank, project.sample_rate)
            .map_err(RuntimeError::into_command_error)?
    };
    let mut peaks_list = Vec::with_capacity(imported.len());
    for item in imported {
        let ext = media::sanitize_audio_ext(
            Path::new(&item.relative_path)
                .extension()
                .and_then(OsStr::to_str),
        );
        let decoded = decode_bytes(&item.bytes, Some(&ext)).map_err(|err| {
            CommandError::InternalError(format!("解码预设媒体素材 `{}` 失败：{err}", item.asset_id))
        })?;
        let peaks = WaveformPeaks::from_audio(&decoded).map_err(|err| {
            CommandError::InternalError(format!(
                "生成预设媒体素材 `{}` 波形峰值失败：{err}",
                item.asset_id
            ))
        })?;
        next_bank
            .insert_decoded(item.asset_id.clone(), decoded)
            .map_err(|err| {
                CommandError::InternalError(format!(
                    "装载预设媒体素材 `{}` 到媒体仓库失败：{err}",
                    item.asset_id
                ))
            })?;
        peaks_list.push((item.asset_id.clone(), peaks));
    }
    Ok((Some(next_bank), peaks_list))
}
