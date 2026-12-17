use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::error::DocError;
use crate::model::Project;
use crate::store::zip_util::{
    ensure_safe_zip_entry_name, path_to_posix_string, read_zip_entry_utf8_bounded,
    sanitize_zip_entry_path, write_zip_atomically, write_zip_bytes,
};
use crate::store::{
    CACHE_DIR_NAME, MAX_UI_LAYOUT_BYTES, MEDIA_DIR_NAME, PROJECT_FILE_NAME, UI_LAYOUT_FILE_NAME,
    load_folder, load_ui_layout, validate_ui_layout_json, verify_media_files,
};

/// 将工程文件夹打包为单文件 ZIP 归档：包含 `project.json`、可选的 `ui_layout.json` 与 `media/`，显式跳过可重建的 `cache/`。
pub fn export_archive(project_dir: &Path, archive_path: &Path) -> Result<(), DocError> {
    let project = load_folder(project_dir)?;
    verify_media_files(&project, project_dir)?;
    let ui_layout_json = load_ui_layout(project_dir)?;

    let mut media_files = Vec::new();
    let media_dir = project_dir.join(MEDIA_DIR_NAME);
    if media_dir.exists() {
        collect_media_files(project_dir, &media_dir, &mut media_files)?;
    }
    // 按 POSIX 路径字典序排序，确保归档条目顺序确定可复现。
    media_files.sort_by(|left, right| left.0.cmp(&right.0));

    write_zip_atomically(archive_path, |writer, tmp_path| {
        let options = SimpleFileOptions::default();
        let project_json = project_dir.join(PROJECT_FILE_NAME);
        write_archive_entry(writer, PROJECT_FILE_NAME, &project_json, options)?;

        if let Some(layout_json) = &ui_layout_json {
            write_zip_bytes(
                writer,
                tmp_path,
                UI_LAYOUT_FILE_NAME,
                layout_json.as_bytes(),
                options,
            )?;
        }

        for (entry_name, disk_path) in &media_files {
            write_archive_entry(writer, entry_name, disk_path, options)?;
        }
        Ok(())
    })?;
    Ok(())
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
        let raw_name = ensure_safe_zip_entry_name(&entry)?;
        let is_dir = entry.is_dir();
        if let Some(rel) = sanitize_archive_entry(&raw_name, is_dir)? {
            if !is_dir && rel == Path::new(PROJECT_FILE_NAME) {
                has_project_json = true;
            } else if rel == Path::new(UI_LAYOUT_FILE_NAME) {
                let text =
                    read_zip_entry_utf8_bounded(entry, UI_LAYOUT_FILE_NAME, MAX_UI_LAYOUT_BYTES)?;
                validate_ui_layout_json(&text)?;
            }
        }
    }
    Ok(has_project_json)
}

/// 清洗并审查 ZIP 条目路径：拦截任何路径穿越，自动跳过可重建的 `cache/` 目录及其内容。
fn sanitize_archive_entry(raw_name: &str, is_dir: bool) -> Result<Option<PathBuf>, DocError> {
    // 必须先做全量路径穿越检查，再判断是否为 `cache/`，防止 `cache/../../escape` 借道绕过。
    let Some(clean) = sanitize_zip_entry_path(raw_name, is_dir)? else {
        return Ok(None);
    };
    let is_cache = clean
        .components()
        .next()
        .is_some_and(|first| matches!(first, Component::Normal(name) if name == CACHE_DIR_NAME));
    if is_cache {
        return Ok(None);
    }
    Ok(Some(clean))
}
