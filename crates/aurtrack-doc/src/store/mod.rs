mod archive;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aurtrack_core::{AssetId, SampleRate};

use crate::error::DocError;
use crate::model::Project;
use crate::track::MediaAsset;
use crate::validate::validate_project;

pub use self::archive::{export_archive, import_archive};

/// 工程主文档文件名。
pub const PROJECT_FILE_NAME: &str = "project.json";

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
