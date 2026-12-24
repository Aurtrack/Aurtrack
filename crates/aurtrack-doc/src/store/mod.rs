mod archive;
mod preset;
mod preset_import;
mod preset_merge;
mod preset_types;
mod recovery;
mod zip_util;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aurtrack_core::{AssetId, SampleRate};
use serde_json::{Map, Value};

use crate::error::DocError;
use crate::model::Project;
use crate::track::MediaAsset;
use crate::validate::validate_project;

pub use self::archive::{export_archive, import_archive};
pub use self::preset::export_preset;
pub use self::preset_import::{import_preset, inspect_preset_archive};
pub use self::preset_types::{
    ImportedPresetMedia, MAX_PRESET_MANIFEST_BYTES, MAX_PRESET_MEDIA_TOTAL_BYTES,
    PRESET_FILE_EXTENSION, PRESET_FORMAT_VERSION, PRESET_MANIFEST_FILE_NAME, PresetExportOptions,
    PresetExportReport, PresetImportReport, PresetManifest, PresetSummary,
};
pub use self::recovery::{
    MAX_RECOVERY_BYTES, RECOVERY_FILE_NAME, RecoverySnapshot, RecoverySummary,
    clear_recovery_snapshot, default_recovery_path, inspect_recovery_snapshot,
    load_recovery_snapshot, write_recovery_snapshot,
};

/// 工程主文档文件名。
pub const PROJECT_FILE_NAME: &str = "project.json";

/// 工程界面布局边车文件名（独立于纯数据 `project.json`，可按需存在）。
pub const UI_LAYOUT_FILE_NAME: &str = "ui_layout.json";

/// `ui_layout.json` 边车文件的最大允许字节数（4 MiB 安全上限）。
pub const MAX_UI_LAYOUT_BYTES: usize = 4 * 1024 * 1024;

/// 工程媒体素材子目录名（按 `blake3` 哈希去重存放）。
pub const MEDIA_DIR_NAME: &str = "media";

/// 工程可重建缓存子目录名（归档导出时跳过）。
pub const CACHE_DIR_NAME: &str = "cache";

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

/// 将工程以文件夹形式持久化：先静态校验，再创建目录骨架并原子替换 `project.json`。
pub fn save_folder(project: &Project, dir: &Path) -> Result<(), DocError> {
    validate_project(project)?;
    let payload = serde_json::to_vec_pretty(project)?;

    let media_dir = dir.join(MEDIA_DIR_NAME);
    let cache_dir = dir.join(CACHE_DIR_NAME);
    fs::create_dir_all(dir).map_err(|err| DocError::io(dir, err))?;
    fs::create_dir_all(&media_dir).map_err(|err| DocError::io(&media_dir, err))?;
    fs::create_dir_all(&cache_dir).map_err(|err| DocError::io(&cache_dir, err))?;

    let project_path = dir.join(PROJECT_FILE_NAME);
    atomic_write_bytes(&project_path, &payload)
}

/// 从工程文件夹读取 `project.json` 并执行完整静态校验。
pub fn load_folder(dir: &Path) -> Result<Project, DocError> {
    let project_path = dir.join(PROJECT_FILE_NAME);
    let bytes = fs::read(&project_path).map_err(|err| DocError::io(&project_path, err))?;
    let project: Project = serde_json::from_slice(&bytes)?;
    validate_project(&project)?;
    Ok(project)
}

/// 从工程文件夹读取可选的 `ui_layout.json` 边车文件并校验其安全性与 JSON 合法性。
///
/// 若文件不存在返回 `Ok(None)`；若目标为符号链接则按路径越界拒绝；
/// 若非普通文件、超出 `MAX_UI_LAYOUT_BYTES` 或 JSON 非法则返回对应错误。
pub fn load_ui_layout(project_dir: &Path) -> Result<Option<String>, DocError> {
    let layout_path = project_dir.join(UI_LAYOUT_FILE_NAME);
    let Some(bytes) = read_regular_file_bounded(
        &layout_path,
        UI_LAYOUT_FILE_NAME,
        MAX_UI_LAYOUT_BYTES as u64,
    )?
    else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes).map_err(|err| {
        DocError::io(
            &layout_path,
            io::Error::new(io::ErrorKind::InvalidData, err),
        )
    })?;
    validate_ui_layout_json(&text)?;
    Ok(Some(text))
}

/// 读取普通非符号链接文件并严格限制最大字节数；若路径不存在返回 `Ok(None)`。
pub(super) fn read_regular_file_bounded(
    path: &Path,
    label: &str,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, DocError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(DocError::io(path, err)),
    };
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        return Err(DocError::PathTraversal(path.display().to_string()));
    }
    if !file_type.is_file() {
        return Err(DocError::Validation(format!("{label} 必须是普通文件")));
    }
    if metadata.len() > max_bytes {
        return Err(DocError::Validation(format!(
            "{label} 体积（{} 字节）超过安全上限（{max_bytes} 字节）",
            metadata.len()
        )));
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(DocError::io(path, err)),
    };
    let capacity = usize::try_from(metadata.len())
        .unwrap_or(0)
        .min(1024 * 1024);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| DocError::io(path, err))?;
    if bytes.len() as u64 > max_bytes {
        return Err(DocError::Validation(format!(
            "{label} 体积超过安全上限（{max_bytes} 字节）"
        )));
    }
    Ok(Some(bytes))
}

/// 将界面布局 JSON 原子写入工程文件夹下的 `ui_layout.json` 边车文件。
///
/// 写入前拒绝空内容、超出 `MAX_UI_LAYOUT_BYTES` 的载荷与非法 JSON。
pub fn save_ui_layout(project_dir: &Path, raw_json: &str) -> Result<(), DocError> {
    validate_ui_layout_json(raw_json)?;
    fs::create_dir_all(project_dir).map_err(|err| DocError::io(project_dir, err))?;
    let layout_path = project_dir.join(UI_LAYOUT_FILE_NAME);
    atomic_write_bytes(&layout_path, raw_json.as_bytes())
}

fn validate_ui_layout_json(raw_json: &str) -> Result<(), DocError> {
    if raw_json.trim().is_empty() {
        return Err(DocError::Validation(format!(
            "{UI_LAYOUT_FILE_NAME} 内容不能为空"
        )));
    }
    if raw_json.len() > MAX_UI_LAYOUT_BYTES {
        return Err(DocError::Validation(format!(
            "{UI_LAYOUT_FILE_NAME} 体积（{} 字节）超过安全上限（{MAX_UI_LAYOUT_BYTES} 字节）",
            raw_json.len()
        )));
    }
    let _: serde_json::Value = serde_json::from_str(raw_json)?;
    Ok(())
}

/// 过滤并重映射 v1 布局 JSON（`{ version: 1, groups: { ... } }`），自动跳过原型污染保留键。
///
/// 若筛选后 `groups` 为空则返回 `Ok(None)`，避免在预设包中携带空布局边车。
pub(super) fn transform_preset_ui_layout(
    raw_json: &str,
    map_key: impl Fn(&str) -> Option<String>,
) -> Result<Option<String>, DocError> {
    validate_ui_layout_json(raw_json)?;
    let parsed: Value = serde_json::from_str(raw_json)?;
    let Some(root) = parsed.as_object() else {
        return Err(DocError::Validation(format!(
            "{UI_LAYOUT_FILE_NAME} 顶层必须是 JSON 对象"
        )));
    };
    if root.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(DocError::Validation(format!(
            "{UI_LAYOUT_FILE_NAME} 必须声明 version = 1"
        )));
    }
    let Some(groups) = root.get("groups").and_then(Value::as_object) else {
        return Err(DocError::Validation(format!(
            "{UI_LAYOUT_FILE_NAME} 缺少有效的 groups 对象"
        )));
    };
    let mut filtered = Map::new();
    for (key, value) in groups {
        if matches!(key.as_str(), "__proto__" | "constructor" | "prototype") {
            continue;
        }
        if let Some(target_key) = map_key(key) {
            filtered.insert(target_key, value.clone());
        }
    }
    if filtered.is_empty() {
        return Ok(None);
    }
    let mut out = Map::new();
    out.insert("version".to_owned(), Value::from(1));
    out.insert("groups".to_owned(), Value::Object(filtered));
    let payload = Value::Object(out);
    let pretty = serde_json::to_string_pretty(&payload)?;
    if pretty.len() <= MAX_UI_LAYOUT_BYTES {
        return Ok(Some(pretty));
    }
    let compact = serde_json::to_string(&payload)?;
    if compact.len() > MAX_UI_LAYOUT_BYTES {
        return Err(DocError::Validation(format!(
            "{UI_LAYOUT_FILE_NAME} 体积超过安全上限（{MAX_UI_LAYOUT_BYTES} 字节）"
        )));
    }
    Ok(Some(compact))
}

/// 将原始音频字节按 `blake3` 内容哈希去重写入 `media/<hash>.<ext>`，并在工程中登记 `MediaAsset`。
///
/// 若工程内已登记相同哈希的素材，直接复用既有 `AssetId` 与落盘路径（缺失文件时自动补写）。
#[allow(clippy::too_many_arguments)]
pub fn import_media_bytes(
    project: &mut Project,
    project_dir: &Path,
    name: &str,
    ext: &str,
    bytes: &[u8],
    sample_rate: SampleRate,
    frames: u64,
    channels: u16,
) -> Result<AssetId, DocError> {
    SampleRate::new(sample_rate.as_u32())?;
    if channels == 0 {
        return Err(DocError::Validation(
            "导入媒体素材的声道数必须大于 0".to_owned(),
        ));
    }
    let clean_ext = sanitize_extension(ext)?;
    let hash = blake3::hash(bytes).to_hex().to_string();

    if let Some(existing) = project.find_asset_by_blake3(&hash).cloned() {
        let disk_path = resolve_media_path(project_dir, &existing)?;
        if !disk_path.exists() {
            if let Some(parent) = disk_path.parent() {
                fs::create_dir_all(parent).map_err(|err| DocError::io(parent, err))?;
            }
            atomic_write_bytes(&disk_path, bytes)?;
        }
        return Ok(existing.id);
    }

    let file_name = format!("{hash}.{clean_ext}");
    let relative_path = format!("{MEDIA_DIR_NAME}/{file_name}");
    let media_dir = project_dir.join(MEDIA_DIR_NAME);
    fs::create_dir_all(&media_dir).map_err(|err| DocError::io(&media_dir, err))?;

    let target_path = media_dir.join(&file_name);
    if !target_path.exists() {
        atomic_write_bytes(&target_path, bytes)?;
    }

    let id = AssetId::generate();
    let asset = MediaAsset::new(
        id.clone(),
        name,
        relative_path,
        hash,
        sample_rate,
        frames,
        channels,
    );
    project.assets.insert(id.clone(), asset);
    Ok(id)
}

/// 将 `MediaAsset.relative_path` 安全解析为工程目录内的本地路径，严格防御 `..`、绝对路径与符号链接越界。
pub fn resolve_media_path(project_dir: &Path, asset: &MediaAsset) -> Result<PathBuf, DocError> {
    let clean_rel = sanitize_relative_path(&asset.relative_path)?;
    let candidate = project_dir.join(clean_rel);

    // 若工程根目录与目标路径（或其已存在的父目录）存在，通过规范路径复核防止符号链接越界。
    if project_dir.exists() {
        let check_target = if candidate.exists() {
            Some(candidate.as_path())
        } else {
            candidate.parent().filter(|parent| parent.exists())
        };
        if let Some(target) = check_target {
            let canon_root =
                fs::canonicalize(project_dir).map_err(|err| DocError::io(project_dir, err))?;
            let canon_target = fs::canonicalize(target).map_err(|err| DocError::io(target, err))?;
            if !canon_target.starts_with(&canon_root) {
                return Err(DocError::PathTraversal(asset.relative_path.clone()));
            }
        }
    }

    Ok(candidate)
}

/// 校验工程中登记的所有媒体素材均在磁盘对应位置存在且路径安全。
pub fn verify_media_files(project: &Project, project_dir: &Path) -> Result<(), DocError> {
    for asset in project.assets.values() {
        let path = resolve_media_path(project_dir, asset)?;
        if !path.is_file() {
            return Err(DocError::MissingMediaFile {
                asset_id: asset.id.clone(),
                path,
            });
        }
    }
    Ok(())
}

/// 校验并规整相对路径（跨平台同时拦截 `/` 与 `\` 分隔的 `..`、根路径与盘符前缀）。
pub(crate) fn sanitize_relative_path(raw: &str) -> Result<PathBuf, DocError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(DocError::PathTraversal(raw.to_owned()));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(DocError::PathTraversal(raw.to_owned()));
    }

    let mut clean = PathBuf::new();
    for segment in raw.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.contains(':') {
            return Err(DocError::PathTraversal(raw.to_owned()));
        }
        clean.push(segment);
    }

    // 再次经标准库路径组件检查，确保不残留任何非普通路径段。
    if clean.as_os_str().is_empty()
        || clean
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(DocError::PathTraversal(raw.to_owned()));
    }
    Ok(clean)
}

fn sanitize_extension(ext: &str) -> Result<String, DocError> {
    let trimmed = ext.trim().trim_start_matches('.');
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 16
        && trimmed.as_bytes().iter().all(u8::is_ascii_alphanumeric);
    if !valid {
        return Err(DocError::PathTraversal(format!(
            "非法的音频文件扩展名：{ext}"
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// 在目标同目录生成唯一临时文件路径，保证 `rename` 位于同一挂载点以实现原子替换。
pub(super) fn unique_temp_path(dest: &Path) -> PathBuf {
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = dest
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("aurtrack");
    dest.with_file_name(format!(".{file_name}.tmp.{pid}.{seq}"))
}

/// 写临时文件并 `sync_all` 后再 `rename`，避免写入中途崩溃留下半截损坏文件。
pub(super) fn atomic_write_bytes(dest: &Path, bytes: &[u8]) -> Result<(), DocError> {
    let tmp_path = unique_temp_path(dest);
    let write_result = (|| -> Result<(), DocError> {
        let mut file = File::create(&tmp_path).map_err(|err| DocError::io(&tmp_path, err))?;
        file.write_all(bytes)
            .map_err(|err| DocError::io(&tmp_path, err))?;
        file.sync_all()
            .map_err(|err| DocError::io(&tmp_path, err))?;
        // 在 Windows 上必须在 `rename` 前关闭目标临时文件句柄。
        drop(file);
        fs::rename(&tmp_path, dest).map_err(|err| DocError::io(dest, err))?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_result
}
