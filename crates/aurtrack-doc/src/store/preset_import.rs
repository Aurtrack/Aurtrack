use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::File;
use std::path::{Path, PathBuf};

use aurtrack_core::{AssetId, GroupId, NodeId};
use aurtrack_graph::{node_types, validate_group_library};
use zip::ZipArchive;

use crate::error::DocError;
use crate::model::Project;
use crate::store::preset_merge::{VerifiedMedia, ingest_preset_assets, merge_preset_groups};
use crate::store::preset_types::{
    MAX_PRESET_MANIFEST_BYTES, MAX_PRESET_MEDIA_TOTAL_BYTES, PRESET_FORMAT_VERSION,
    PRESET_MANIFEST_FILE_NAME, PresetImportReport, PresetManifest, PresetSummary,
    normalize_media_entry_name, validate_default_params,
};
use crate::store::zip_util::{
    ensure_safe_zip_entry_name, path_to_posix_string, read_zip_entry_bounded,
    read_zip_entry_utf8_bounded, sanitize_zip_entry_path,
};
use crate::store::{
    MAX_UI_LAYOUT_BYTES, MEDIA_DIR_NAME, UI_LAYOUT_FILE_NAME, sanitize_extension,
    transform_preset_ui_layout,
};
use crate::track::MediaAsset;
use crate::validate::validate_media_asset;

struct ScannedPresetArchive {
    manifest_index: usize,
    ui_layout_index: Option<usize>,
    media_indices: BTreeMap<String, usize>,
}

/// 将 `.aurpreset` 预设包安全导入目标工程：先全量预扫并校验所有媒体哈希与节点图，再原子提交。
pub fn import_preset(
    archive_path: &Path,
    project: &mut Project,
    project_dir: Option<&Path>,
) -> Result<PresetImportReport, DocError> {
    let file = File::open(archive_path).map_err(|err| DocError::io(archive_path, err))?;
    let mut archive = ZipArchive::new(file)?;
    let scanned = scan_preset_archive(&mut archive)?;

    let manifest = read_and_validate_manifest(&mut archive, scanned.manifest_index)?;
    let raw_layout = match scanned.ui_layout_index {
        Some(idx) => {
            let text = read_zip_entry_utf8_bounded(
                archive.by_index(idx)?,
                UI_LAYOUT_FILE_NAME,
                MAX_UI_LAYOUT_BYTES,
            )?;
            // 提前校验布局结构，防止非法布局在写入媒体后才报错。
            let _ = transform_preset_ui_layout(&text, |_| None)?;
            Some(text)
        },
        None => None,
    };

    // 在修改工程或向磁盘写入任何媒体之前，先完成全部媒体条目的有界读取与 blake3 核验。
    let verified_media = read_and_verify_media(&mut archive, &scanned, &manifest.assets)?;

    let mut next_project = project.clone();
    let mut warnings = Vec::new();
    let ingested = ingest_preset_assets(
        &mut next_project,
        project_dir,
        verified_media,
        manifest.default_asset_id.as_ref(),
        &mut warnings,
    )?;

    let group_count = manifest.groups.len();
    let asset_count = manifest.assets.len();
    let merged = merge_preset_groups(
        &mut next_project,
        &manifest.root_group_id,
        manifest.groups,
        &ingested.remap,
        &mut warnings,
    );
    validate_group_library(&next_project.groups)?;

    let ui_layout_json = match raw_layout.as_deref() {
        Some(raw) => transform_preset_ui_layout(raw, |key| {
            GroupId::new(key)
                .ok()
                .and_then(|id| merged.remap.get(&id))
                .map(|mapped| mapped.as_str().to_owned())
        })?,
        None => None,
    };

    let Some(root_group_id) = merged.remap.get(&manifest.root_group_id).cloned() else {
        return Err(DocError::MissingReference {
            kind: "group",
            id: manifest.root_group_id.to_string(),
        });
    };

    *project = next_project;
    Ok(PresetImportReport {
        root_group_id,
        original_root_group_id: manifest.root_group_id,
        name: manifest.name,
        is_instrument: manifest.is_instrument,
        group_count,
        renamed_groups: merged.renamed,
        asset_count,
        renamed_assets: ingested.renamed,
        imported_media: ingested.imported_media,
        default_params: manifest.default_params,
        default_polyphony: manifest.default_polyphony,
        default_asset_id: ingested.default_asset_id,
        ui_layout_json,
        warnings,
    })
}

/// 安全检视 `.aurpreset` 预设包：执行全量条目安全预扫后仅读取 `preset.json` 返回轻量摘要。
pub fn inspect_preset_archive(archive_path: &Path) -> Result<PresetSummary, DocError> {
    let file = File::open(archive_path).map_err(|err| DocError::io(archive_path, err))?;
    let mut archive = ZipArchive::new(file)?;
    let scanned = scan_preset_archive(&mut archive)?;
    let manifest = read_and_validate_manifest(&mut archive, scanned.manifest_index)?;

    let Some(root_group) = manifest.groups.get(&manifest.root_group_id) else {
        return Err(DocError::MissingReference {
            kind: "group",
            id: manifest.root_group_id.to_string(),
        });
    };
    let has_repeat_zone = manifest.groups.values().any(|group| {
        group
            .graph
            .nodes
            .values()
            .any(|node| node.type_id == node_types::ZONE_REPEAT_INPUT)
    });

    Ok(PresetSummary {
        path: archive_path.to_path_buf(),
        name: manifest.name,
        description: manifest.description,
        author: manifest.author,
        tags: manifest.tags,
        is_instrument: manifest.is_instrument,
        node_count: root_group.graph.nodes.len(),
        group_count: manifest.groups.len(),
        has_repeat_zone,
        has_samples: !manifest.assets.is_empty(),
    })
}

fn scan_preset_archive(archive: &mut ZipArchive<File>) -> Result<ScannedPresetArchive, DocError> {
    let mut seen_entries = BTreeSet::new();
    let mut manifest_index = None;
    let mut ui_layout_index = None;
    let mut media_indices = BTreeMap::new();
    let mut declared_media_total: u64 = 0;
    let media_prefix = format!("{MEDIA_DIR_NAME}/");

    for idx in 0..archive.len() {
        let entry = archive.by_index(idx)?;
        let raw_name = ensure_safe_zip_entry_name(&entry)?;
        let is_dir = entry.is_dir();
        let Some(clean_path) = sanitize_zip_entry_path(&raw_name, is_dir)? else {
            continue;
        };
        let posix = path_to_posix_string(&clean_path)?;
        if !seen_entries.insert(posix.clone()) {
            return Err(DocError::Validation(format!(
                "预设归档包含重复条目：{posix}"
            )));
        }

        if posix == PRESET_MANIFEST_FILE_NAME {
            ensure_regular_within(
                is_dir,
                entry.size(),
                PRESET_MANIFEST_FILE_NAME,
                MAX_PRESET_MANIFEST_BYTES as u64,
            )?;
            manifest_index = Some(idx);
        } else if posix == UI_LAYOUT_FILE_NAME {
            ensure_regular_within(
                is_dir,
                entry.size(),
                UI_LAYOUT_FILE_NAME,
                MAX_UI_LAYOUT_BYTES as u64,
            )?;
            ui_layout_index = Some(idx);
        } else if posix == MEDIA_DIR_NAME {
            if !is_dir {
                return Err(DocError::Validation(format!(
                    "预设归档包含未允许的顶层条目：{posix}"
                )));
            }
        } else if posix.starts_with(&media_prefix) {
            if !is_dir {
                declared_media_total = declared_media_total
                    .checked_add(entry.size())
                    .filter(|&sum| sum <= MAX_PRESET_MEDIA_TOTAL_BYTES)
                    .ok_or_else(|| {
                        DocError::Validation(format!(
                            "预设归档媒体累计体积超过安全上限（{MAX_PRESET_MEDIA_TOTAL_BYTES} 字节）"
                        ))
                    })?;
                media_indices.insert(posix, idx);
            }
        } else {
            return Err(DocError::Validation(format!(
                "预设归档包含未允许的条目路径：{posix}"
            )));
        }
    }

    let Some(manifest_index) = manifest_index else {
        return Err(DocError::Validation(format!(
            "预设归档缺少必需的 {PRESET_MANIFEST_FILE_NAME}"
        )));
    };
    Ok(ScannedPresetArchive {
        manifest_index,
        ui_layout_index,
        media_indices,
    })
}

fn ensure_regular_within(
    is_dir: bool,
    size: u64,
    label: &str,
    max_bytes: u64,
) -> Result<(), DocError> {
    if is_dir {
        return Err(DocError::Validation(format!(
            "归档中的 {label} 必须是普通文件"
        )));
    }
    if size > max_bytes {
        return Err(DocError::Validation(format!(
            "归档中的 {label} 体积（{size} 字节）超过安全上限（{max_bytes} 字节）"
        )));
    }
    Ok(())
}

fn read_and_validate_manifest(
    archive: &mut ZipArchive<File>,
    manifest_index: usize,
) -> Result<PresetManifest, DocError> {
    let bytes = read_zip_entry_bounded(
        archive.by_index(manifest_index)?,
        PRESET_MANIFEST_FILE_NAME,
        MAX_PRESET_MANIFEST_BYTES,
    )?;
    let manifest: PresetManifest = serde_json::from_slice(&bytes)?;
    if manifest.format_version != PRESET_FORMAT_VERSION {
        return Err(DocError::UnsupportedFormatVersion {
            found: manifest.format_version,
            supported: PRESET_FORMAT_VERSION,
        });
    }
    if manifest.name.trim().is_empty() {
        return Err(DocError::Validation("预设名称不能为空".to_owned()));
    }
    GroupId::new(manifest.root_group_id.as_str())?;
    if !manifest.groups.contains_key(&manifest.root_group_id) {
        return Err(DocError::MissingReference {
            kind: "group",
            id: manifest.root_group_id.to_string(),
        });
    }
    validate_default_params(&manifest.default_params)?;
    for (group_id, group) in &manifest.groups {
        GroupId::new(group_id.as_str())?;
        GroupId::new(group.id.as_str())?;
        for node_id in group.graph.nodes.keys() {
            NodeId::new(node_id.as_str())?;
        }
    }
    validate_group_library(&manifest.groups)?;
    for (asset_id, asset) in &manifest.assets {
        validate_media_asset(asset_id, asset)?;
    }
    Ok(manifest)
}

fn read_and_verify_media(
    archive: &mut ZipArchive<File>,
    scanned: &ScannedPresetArchive,
    assets: &BTreeMap<AssetId, MediaAsset>,
) -> Result<Vec<VerifiedMedia>, DocError> {
    let mut cached_entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut actual_total: u64 = 0;
    let mut verified = Vec::with_capacity(assets.len());

    for (orig_id, asset) in assets {
        let clean_rel = validate_media_asset(orig_id, asset)?;
        let entry_name = normalize_media_entry_name(&clean_rel, &asset.relative_path)?;
        let bytes = if let Some(existing) = cached_entries.get(&entry_name) {
            existing.clone()
        } else {
            let Some(&idx) = scanned.media_indices.get(&entry_name) else {
                return Err(DocError::MissingMediaFile {
                    asset_id: orig_id.clone(),
                    path: PathBuf::from(&entry_name),
                });
            };
            let remaining = MAX_PRESET_MEDIA_TOTAL_BYTES.saturating_sub(actual_total);
            let max_read = usize::try_from(remaining).unwrap_or(usize::MAX);
            let data = read_zip_entry_bounded(archive.by_index(idx)?, &entry_name, max_read)?;
            actual_total = actual_total.saturating_add(data.len() as u64);
            cached_entries.insert(entry_name.clone(), data.clone());
            data
        };

        let actual_hash = blake3::hash(&bytes).to_hex().to_string();
        if actual_hash != asset.blake3 {
            return Err(DocError::Validation(format!(
                "预设媒体素材 `{orig_id}`（{entry_name}）的 blake3 哈希不匹配：期望 {}，实际 {actual_hash}",
                asset.blake3
            )));
        }
        let ext = match Path::new(&entry_name).extension().and_then(OsStr::to_str) {
            Some(raw_ext) => sanitize_extension(raw_ext)?,
            None => "wav".to_owned(),
        };
        verified.push(VerifiedMedia {
            orig_id: orig_id.clone(),
            asset: asset.clone(),
            ext,
            bytes,
        });
    }
    Ok(verified)
}
