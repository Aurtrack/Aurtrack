use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use zip::ZipWriter;
use zip::read::ZipFile;
use zip::write::SimpleFileOptions;

use crate::error::DocError;
use crate::store::{sanitize_relative_path, unique_temp_path};

/// POSIX 符号链接模式掩码（`S_IFMT` 与 `S_IFLNK`），用于识别 ZIP 条目中的符号链接。
const UNIX_FILE_TYPE_MASK: u32 = 0o170_000;
const UNIX_SYMLINK_TYPE: u32 = 0o120_000;

/// 单次预分配 ZIP 读取缓冲区的上限（1 MiB），防止伪造未压缩体积头触发超大内存分配。
const INITIAL_READ_CAPACITY_CAP: usize = 1024 * 1024;

/// 校验单个 ZIP 条目非符号链接且通过 `enclosed_name` 边界检查，返回原始条目名。
pub(super) fn ensure_safe_zip_entry_name(entry: &ZipFile<'_, File>) -> Result<String, DocError> {
    let raw_name = entry.name()?.into_owned();
    let is_symlink = entry.is_symlink()
        || entry
            .unix_mode()
            .is_some_and(|mode| (mode & UNIX_FILE_TYPE_MASK) == UNIX_SYMLINK_TYPE);
    if is_symlink || entry.enclosed_name().is_none() {
        return Err(DocError::PathTraversal(raw_name));
    }
    Ok(raw_name)
}

/// 清洗 ZIP 条目路径并拦截任何路径穿越；空目录根条目返回 `Ok(None)`。
pub(super) fn sanitize_zip_entry_path(
    raw_name: &str,
    is_dir: bool,
) -> Result<Option<PathBuf>, DocError> {
    let trimmed = if is_dir {
        raw_name.trim_end_matches(['/', '\\'])
    } else {
        raw_name
    };
    if is_dir && trimmed.is_empty() {
        return Ok(None);
    }
    sanitize_relative_path(trimmed).map(Some)
}

/// 将已规整的相对路径转换为以 `/` 分隔的确定性 POSIX 字符串。
pub(super) fn path_to_posix_string(rel: &Path) -> Result<String, DocError> {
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

/// 以有界流式方式读取普通 ZIP 文件条目，同时防御声明体积超限与解压炸弹。
pub(super) fn read_zip_entry_bounded(
    entry: ZipFile<'_, File>,
    label: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, DocError> {
    if entry.is_dir() {
        return Err(DocError::Validation(format!(
            "归档中的 {label} 必须是普通文件"
        )));
    }
    let declared = entry.size();
    if declared > max_bytes as u64 {
        return Err(DocError::Validation(format!(
            "归档中的 {label} 体积（{declared} 字节）超过安全上限（{max_bytes} 字节）"
        )));
    }
    let capacity = usize::try_from(declared)
        .unwrap_or(0)
        .min(max_bytes)
        .min(INITIAL_READ_CAPACITY_CAP);
    let mut bytes = Vec::with_capacity(capacity);
    entry
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| DocError::io(label, err))?;
    if bytes.len() > max_bytes {
        return Err(DocError::Validation(format!(
            "归档中的 {label} 实际解压体积超过安全上限（{max_bytes} 字节）"
        )));
    }
    Ok(bytes)
}

/// 以有界方式读取 ZIP 条目并解码为 UTF-8 文本。
pub(super) fn read_zip_entry_utf8_bounded(
    entry: ZipFile<'_, File>,
    label: &str,
    max_bytes: usize,
) -> Result<String, DocError> {
    let bytes = read_zip_entry_bounded(entry, label, max_bytes)?;
    String::from_utf8(bytes)
        .map_err(|err| DocError::Validation(format!("归档中的 {label} 不是合法 UTF-8：{err}")))
}

/// 向 `ZipWriter` 写入单个字节切片条目，失败时附带临时文件路径错误上下文。
pub(super) fn write_zip_bytes(
    writer: &mut ZipWriter<File>,
    tmp_path: &Path,
    entry_name: &str,
    bytes: &[u8],
    options: SimpleFileOptions,
) -> Result<(), DocError> {
    writer.start_file(entry_name, options)?;
    writer
        .write_all(bytes)
        .map_err(|err| DocError::io(tmp_path, err))
}

/// 在目标同目录创建临时 ZIP，执行 `build` 并 `sync_all` 后原子 `rename` 到位，返回最终文件字节数。
pub(super) fn write_zip_atomically<F>(dest_path: &Path, build: F) -> Result<u64, DocError>
where
    F: FnOnce(&mut ZipWriter<File>, &Path) -> Result<(), DocError>,
{
    if let Some(parent) = dest_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| DocError::io(parent, err))?;
    }

    let tmp_path = unique_temp_path(dest_path);
    let write_result = (|| -> Result<u64, DocError> {
        let file = File::create(&tmp_path).map_err(|err| DocError::io(&tmp_path, err))?;
        let mut writer = ZipWriter::new(file);
        build(&mut writer, &tmp_path)?;
        let finished = writer.finish()?;
        finished
            .sync_all()
            .map_err(|err| DocError::io(&tmp_path, err))?;
        let total_bytes = finished
            .metadata()
            .map_err(|err| DocError::io(&tmp_path, err))?
            .len();
        // 在 Windows 上必须在 `rename` 前关闭目标临时文件句柄。
        drop(finished);
        fs::rename(&tmp_path, dest_path).map_err(|err| DocError::io(dest_path, err))?;
        Ok(total_bytes)
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_result
}
