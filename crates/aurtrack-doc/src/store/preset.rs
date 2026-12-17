use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aurtrack_core::{AssetId, GroupId};
use aurtrack_graph::{NodeGroup, validate_group_library};
use zip::write::SimpleFileOptions;

use crate::error::DocError;
use crate::model::Project;
use crate::store::preset_types::{
    MAX_PRESET_MANIFEST_BYTES, MAX_PRESET_MEDIA_TOTAL_BYTES, PRESET_FORMAT_VERSION,
    PRESET_MANIFEST_FILE_NAME, PresetExportOptions, PresetExportReport, PresetManifest,
    normalize_media_entry_name, validate_default_params,
};
use crate::store::zip_util::{write_zip_atomically, write_zip_bytes};
use crate::store::{
    UI_LAYOUT_FILE_NAME, read_regular_file_bounded, resolve_media_path, sanitize_relative_path,
    transform_preset_ui_layout,
};
use crate::track::MediaAsset;
use crate::validate::validate_media_asset;

type BundledMedia = (BTreeMap<AssetId, MediaAsset>, BTreeMap<String, Vec<u8>>);

/// 将指定节点组及其全部传递依赖、可选过滤后的界面布局与引用采样原子打包为 `.aurpreset`。
pub fn export_preset(
    project: &Project,
    project_dir: Option<&Path>,
    pending_media: &BTreeMap<String, Vec<u8>>,
    options: &PresetExportOptions,
    dest_path: &Path,
) -> Result<PresetExportReport, DocError> {
    validate_default_params(&options.default_params)?;
    let groups = collect_group_closure(project, &options.root_group_id)?;
    validate_group_library(&groups)?;

    let Some(root_group) = groups.get(&options.root_group_id) else {
        return Err(DocError::MissingReference {
            kind: "group",
            id: options.root_group_id.to_string(),
        });
    };
    let name = resolve_preset_name(options.name.as_deref(), &root_group.name)?;
    let is_instrument = root_group.is_instrument;

    let filtered_layout = match &options.ui_layout_json {
        Some(raw) => transform_preset_ui_layout(raw, |key| {
            GroupId::new(key)
                .ok()
                .filter(|id| groups.contains_key(id))
                .map(|_| key.to_owned())
        })?,
        None => None,
    };

    let (assets, media_entries) = if options.include_samples {
        collect_preset_media(project, project_dir, pending_media, &groups, options)?
    } else {
        (BTreeMap::new(), BTreeMap::new())
    };

    let manifest = PresetManifest {
        format_version: PRESET_FORMAT_VERSION,
        root_group_id: options.root_group_id.clone(),
        name,
        description: options.description.clone(),
        author: options.author.clone(),
        tags: options.tags.clone(),
        is_instrument,
        default_params: options.default_params.clone(),
        default_polyphony: options.default_polyphony,
        default_asset_id: options.default_asset_id.clone(),
        groups,
        assets,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    if manifest_bytes.len() > MAX_PRESET_MANIFEST_BYTES {
        return Err(DocError::Validation(format!(
            "{PRESET_MANIFEST_FILE_NAME} 体积（{} 字节）超过安全上限（{MAX_PRESET_MANIFEST_BYTES} 字节）",
            manifest_bytes.len()
        )));
    }

    let has_ui_layout = filtered_layout.is_some();
    let total_bytes = write_zip_atomically(dest_path, |writer, tmp_path| {
        let zip_opts = SimpleFileOptions::default();
        write_zip_bytes(
            writer,
            tmp_path,
            PRESET_MANIFEST_FILE_NAME,
            &manifest_bytes,
            zip_opts,
        )?;
        if let Some(layout_json) = &filtered_layout {
            write_zip_bytes(
                writer,
                tmp_path,
                UI_LAYOUT_FILE_NAME,
                layout_json.as_bytes(),
                zip_opts,
            )?;
        }
        for (entry_name, bytes) in &media_entries {
            write_zip_bytes(writer, tmp_path, entry_name, bytes, zip_opts)?;
        }
        Ok(())
    })?;

    Ok(PresetExportReport {
        root_group_id: manifest.root_group_id,
        group_count: manifest.groups.len(),
        asset_count: manifest.assets.len(),
        total_bytes,
        has_ui_layout,
    })
}

fn collect_group_closure(
    project: &Project,
    root_group_id: &GroupId,
) -> Result<BTreeMap<GroupId, NodeGroup>, DocError> {
    let mut collected = BTreeMap::new();
    let mut stack = vec![root_group_id.clone()];
    while let Some(current_id) = stack.pop() {
        if collected.contains_key(&current_id) {
            continue;
        }
        GroupId::new(current_id.as_str())?;
        let Some(group) = project.groups.get(&current_id) else {
            return Err(DocError::MissingReference {
                kind: "group",
                id: current_id.to_string(),
            });
        };
        for node in group.graph.nodes.values() {
            if let Some(child_id) = &node.group_ref
                && !collected.contains_key(child_id)
            {
                stack.push(child_id.clone());
            }
        }
        collected.insert(current_id, group.clone());
    }
    Ok(collected)
}

fn collect_preset_media(
    project: &Project,
    project_dir: Option<&Path>,
    pending_media: &BTreeMap<String, Vec<u8>>,
    groups: &BTreeMap<GroupId, NodeGroup>,
    options: &PresetExportOptions,
) -> Result<BundledMedia, DocError> {
    let mut referenced = BTreeSet::new();
    for group in groups.values() {
        for node in group.graph.nodes.values() {
            if let Some(asset_id) = &node.asset_ref {
                referenced.insert(asset_id.clone());
            }
        }
    }
    if let Some(default_id) = &options.default_asset_id {
        referenced.insert(default_id.clone());
    }

    let mut manifest_assets = BTreeMap::new();
    let mut media_entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut entry_hashes: BTreeMap<String, String> = BTreeMap::new();
    let mut total_media_bytes: u64 = 0;

    for asset_id in referenced {
        let Some(asset) = project.assets.get(&asset_id) else {
            return Err(DocError::MissingReference {
                kind: "asset",
                id: asset_id.to_string(),
            });
        };
        let clean_rel = validate_media_asset(&asset_id, asset)?;
        let entry_name = normalize_media_entry_name(&clean_rel, &asset.relative_path)?;
        if let Some(prev_hash) = entry_hashes.get(&entry_name) {
            if prev_hash != &asset.blake3 {
                return Err(DocError::Validation(format!(
                    "预设内多个素材映射到同一路径 `{entry_name}` 但哈希不一致"
                )));
            }
        } else {
            let remaining = MAX_PRESET_MEDIA_TOTAL_BYTES.saturating_sub(total_media_bytes);
            let bytes =
                read_asset_bytes(asset, &entry_name, project_dir, pending_media, remaining)?;
            total_media_bytes = total_media_bytes
                .checked_add(bytes.len() as u64)
                .filter(|&sum| sum <= MAX_PRESET_MEDIA_TOTAL_BYTES)
                .ok_or_else(|| {
                    DocError::Validation(format!(
                        "预设媒体累计体积超过安全上限（{MAX_PRESET_MEDIA_TOTAL_BYTES} 字节）"
                    ))
                })?;
            entry_hashes.insert(entry_name.clone(), asset.blake3.clone());
            media_entries.insert(entry_name.clone(), bytes);
        }
        let mut normalized = asset.clone();
        normalized.relative_path = entry_name;
        manifest_assets.insert(asset_id, normalized);
    }

    Ok((manifest_assets, media_entries))
}

fn read_asset_bytes(
    asset: &MediaAsset,
    entry_name: &str,
    project_dir: Option<&Path>,
    pending_media: &BTreeMap<String, Vec<u8>>,
    remaining_budget: u64,
) -> Result<Vec<u8>, DocError> {
    let missing_path = if let Some(dir) = project_dir {
        let disk_path = resolve_media_path(dir, asset)?;
        let label = format!("媒体素材 `{}`（{}）", asset.id, asset.relative_path);
        if let Some(bytes) = read_regular_file_bounded(&disk_path, &label, remaining_budget)? {
            return Ok(bytes);
        }
        disk_path
    } else {
        sanitize_relative_path(&asset.relative_path)?;
        PathBuf::from(&asset.relative_path)
    };

    let Some(bytes) = pending_media
        .get(&asset.relative_path)
        .or_else(|| pending_media.get(entry_name))
        .or_else(|| pending_media.get(&asset.blake3))
    else {
        return Err(DocError::MissingMediaFile {
            asset_id: asset.id.clone(),
            path: missing_path,
        });
    };
    if bytes.len() as u64 > remaining_budget {
        return Err(DocError::Validation(format!(
            "预设媒体累计体积超过安全上限（{MAX_PRESET_MEDIA_TOTAL_BYTES} 字节）"
        )));
    }
    Ok(bytes.clone())
}

fn resolve_preset_name(override_name: Option<&str>, fallback: &str) -> Result<String, DocError> {
    let chosen = override_name.unwrap_or(fallback).trim();
    if chosen.is_empty() {
        return Err(DocError::Validation("预设名称不能为空".to_owned()));
    }
    Ok(chosen.to_owned())
}
