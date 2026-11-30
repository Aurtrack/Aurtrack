use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use zip::read::ZipFile;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::error::DocError;
use crate::model::Project;
use crate::store::{
    CACHE_DIR_NAME, MAX_UI_LAYOUT_BYTES, MEDIA_DIR_NAME, PROJECT_FILE_NAME, UI_LAYOUT_FILE_NAME,
    load_folder, load_ui_layout, sanitize_relative_path, unique_temp_path, validate_ui_layout_json,
    verify_media_files,
};

/// POSIX 符号链接模式掩码（`S_IFMT` 与 `S_IFLNK`），用于识别 ZIP 条目中的符号链接。
const UNIX_FILE_TYPE_MASK: u32 = 0o170_000;
const UNIX_SYMLINK_TYPE: u32 = 0o120_000;

/// 将工程文件夹打包为单文件 ZIP 归档：包含 `project.json`、可选的 `ui_layout.json` 与 `media/`，显式跳过可重建的 `cache/`。
pub fn export_archive(project_dir: &Path, archive_path: &Path) -> Result<(), DocError> {
    let project = load_folder(project_dir)?;
    verify_media_files(&project, project_dir)?;
    let ui_layout_json = load_ui_layout(project_dir)?;

    if let Some(parent) = archive_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| DocError::io(parent, err))?;
    }

    let mut media_files = Vec::new();
    let media_dir = project_dir.join(MEDIA_DIR_NAME);
    if media_dir.exists() {
        collect_media_files(project_dir, &media_dir, &mut media_files)?;
    }
    // 按 POSIX 路径字典序排序，确保归档条目顺序确定可复现。
    media_files.sort_by(|left, right| left.0.cmp(&right.0));

    let tmp_path = unique_temp_path(archive_path);
    let write_result = (|| -> Result<(), DocError> {
        let file = File::create(&tmp_path).map_err(|err| DocError::io(&tmp_path, err))?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default();

        let project_json = project_dir.join(PROJECT_FILE_NAME);
        write_archive_entry(&mut writer, PROJECT_FILE_NAME, &project_json, options)?;

        if let Some(layout_json) = &ui_layout_json {
            writer.start_file(UI_LAYOUT_FILE_NAME, options)?;
            writer
                .write_all(layout_json.as_bytes())
                .map_err(|err| DocError::io(&tmp_path, err))?;
        }

        for (entry_name, disk_path) in &media_files {
            write_archive_entry(&mut writer, entry_name, disk_path, options)?;
        }

        let finished = writer.finish()?;
        finished
            .sync_all()
            .map_err(|err| DocError::io(&tmp_path, err))?;
        drop(finished);
        fs::rename(&tmp_path, archive_path).map_err(|err| DocError::io(archive_path, err))?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_result
}

/// 将单文件 ZIP 归档解包到目标工程文件夹，并校验 `project.json` 合法性。
///
/// 解包前全量预扫所有条目，严格防御 Zip Slip 路径穿越与符号链接攻击，并忽略任何 `cache/` 条目。
pub fn import_archive(archive_path: &Path, target_dir: &Path) -> Result<Project, DocError> {
    let file = File::open(archive_path).map_err(|err| DocError::io(archive_path, err))?;
    let mut archive = ZipArchive::new(file)?;

    // 在向磁盘写入任何字节之前先完成全量安全扫描，确保恶意归档不会留下部分解包残渣。
    let has_project_json = validate_archive_entries(&mut archive)?;
    if !has_project_json {
        return Err(DocError::Validation(format!(
            "归档文件缺少必需的 {PROJECT_FILE_NAME}"
        )));
    }

    let media_dir = target_dir.join(MEDIA_DIR_NAME);
    let cache_dir = target_dir.join(CACHE_DIR_NAME);
    fs::create_dir_all(target_dir).map_err(|err| DocError::io(target_dir, err))?;
    fs::create_dir_all(&media_dir).map_err(|err| DocError::io(&media_dir, err))?;
    fs::create_dir_all(&cache_dir).map_err(|err| DocError::io(&cache_dir, err))?;

    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx)?;
        let entry_name = entry.name()?.into_owned();
        let Some(rel_path) = sanitize_archive_entry(&entry_name, entry.is_dir())? else {
            continue;
        };
        let dest = target_dir.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&dest).map_err(|err| DocError::io(&dest, err))?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| DocError::io(parent, err))?;
        }
        let mut out = File::create(&dest).map_err(|err| DocError::io(&dest, err))?;
        io::copy(&mut entry, &mut out).map_err(|err| DocError::io(&dest, err))?;
    }

    load_folder(target_dir)
}

fn collect_media_files(
    project_dir: &Path,
    current_dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), DocError> {
    for item in fs::read_dir(current_dir).map_err(|err| DocError::io(current_dir, err))? {
        let entry = item.map_err(|err| DocError::io(current_dir, err))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|err| DocError::io(&path, err))?;
        if file_type.is_symlink() {
            return Err(DocError::PathTraversal(path.display().to_string()));
        }
        if file_type.is_dir() {
            collect_media_files(project_dir, &path, out)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(project_dir)
                .map_err(|_| DocError::PathTraversal(path.display().to_string()))?;
            let zip_name = path_to_posix_string(rel)?;
            out.push((zip_name, path));
        }
    }
    Ok(())
}

fn path_to_posix_string(rel: &Path) -> Result<String, DocError> {
    let mut parts = Vec::new();
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return Err(DocError::PathTraversal(rel.display().to_string()));
        };
        let Some(text) = part.to_str() else {
            return Err(DocError::PathTraversal(rel.display().to_string()));
        };
        parts.push(text);
    }
    if parts.is_empty() {
        return Err(DocError::PathTraversal(rel.display().to_string()));
    }
    Ok(parts.join("/"))
}

fn write_archive_entry(
    writer: &mut ZipWriter<File>,
    entry_name: &str,
    src_path: &Path,
    options: SimpleFileOptions,
) -> Result<(), DocError> {
    writer.start_file(entry_name, options)?;
    let mut src = File::open(src_path).map_err(|err| DocError::io(src_path, err))?;
    io::copy(&mut src, writer).map_err(|err| DocError::io(src_path, err))?;
    Ok(())
}

fn validate_archive_entries(archive: &mut ZipArchive<File>) -> Result<bool, DocError> {
    let mut has_project_json = false;
    for idx in 0..archive.len() {
        let entry = archive.by_index(idx)?;
        let raw_name = entry.name()?.into_owned();
        let is_symlink = entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & UNIX_FILE_TYPE_MASK) == UNIX_SYMLINK_TYPE);
        if is_symlink || entry.enclosed_name().is_none() {
            return Err(DocError::PathTraversal(raw_name));
        }
        if let Some(rel) = sanitize_archive_entry(&raw_name, entry.is_dir())? {
            if !entry.is_dir() && rel == Path::new(PROJECT_FILE_NAME) {
                has_project_json = true;
            } else if rel == Path::new(UI_LAYOUT_FILE_NAME) {
                validate_archive_ui_layout_entry(entry)?;
            }
        }
    }
    Ok(has_project_json)
}

fn validate_archive_ui_layout_entry(entry: ZipFile<'_, File>) -> Result<(), DocError> {
    if entry.is_dir() {
        return Err(DocError::Validation(format!(
            "归档中的 {UI_LAYOUT_FILE_NAME} 必须是普通文件"
        )));
    }
    if entry.size() > MAX_UI_LAYOUT_BYTES as u64 {
        return Err(DocError::Validation(format!(
            "归档中的 {UI_LAYOUT_FILE_NAME} 体积（{} 字节）超过安全上限（{MAX_UI_LAYOUT_BYTES} 字节）",
            entry.size()
        )));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry
        .take(MAX_UI_LAYOUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| DocError::io(UI_LAYOUT_FILE_NAME, err))?;
    if bytes.len() > MAX_UI_LAYOUT_BYTES {
        return Err(DocError::Validation(format!(
            "归档中的 {UI_LAYOUT_FILE_NAME} 实际解压体积超过安全上限（{MAX_UI_LAYOUT_BYTES} 字节）"
        )));
    }
    let text = String::from_utf8(bytes).map_err(|err| {
        DocError::Validation(format!(
            "归档中的 {UI_LAYOUT_FILE_NAME} 不是合法 UTF-8：{err}"
        ))
    })?;
    validate_ui_layout_json(&text)
}

/// 清洗并审查 ZIP 条目路径：拦截任何路径穿越，自动跳过可重建的 `cache/` 目录及其内容。
fn sanitize_archive_entry(raw_name: &str, is_dir: bool) -> Result<Option<PathBuf>, DocError> {
    let trimmed = if is_dir {
        raw_name.trim_end_matches(['/', '\\'])
    } else {
        raw_name
    };
    if is_dir && trimmed.is_empty() {
        return Ok(None);
    }
    // 必须先做全量路径穿越检查，再判断是否为 `cache/`，防止 `cache/../../escape` 借道绕过。
    let clean = sanitize_relative_path(trimmed)?;
    let is_cache = clean
        .components()
        .next()
        .is_some_and(|first| matches!(first, Component::Normal(name) if name == CACHE_DIR_NAME));
    if is_cache {
        return Ok(None);
    }
    Ok(Some(clean))
}
