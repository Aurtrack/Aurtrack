//! 工程崩溃恢复快照的原子持久化与安全读取。
//!
//! 复用 `store` 层的 `atomic_write_bytes` 与 `read_regular_file_bounded`，
//! 严格拒绝符号链接、非普通文件、超限载荷以及静态校验失败的损坏工程。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::DocError;
use crate::model::Project;
use crate::store::{atomic_write_bytes, read_regular_file_bounded};
use crate::validate::validate_project;

/// 崩溃恢复快照默认文件名。
pub const RECOVERY_FILE_NAME: &str = "autosave.json";

/// 崩溃恢复快照的最大允许字节数（32 MiB 安全上限）。
pub const MAX_RECOVERY_BYTES: u64 = 32 * 1024 * 1024;

/// 崩溃恢复快照的轻量级摘要元数据（用于启动时向用户展示恢复确认信息）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySummary {
    pub saved_at_unix_ms: u64,
    pub project_name: String,
    #[serde(default)]
    pub origin_dir: Option<String>,
    pub revision: u64,
}

/// 完整的崩溃恢复快照（含元数据与已校验的纯数据工程文档）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoverySnapshot {
    pub saved_at_unix_ms: u64,
    pub project_name: String,
    #[serde(default)]
    pub origin_dir: Option<String>,
    pub revision: u64,
    pub project: Project,
}

impl RecoverySnapshot {
    /// 使用当前系统时间戳与工程名称构造崩溃恢复快照。
    pub fn new(project: Project, origin_dir: Option<String>, revision: u64) -> Self {
        let saved_at_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| {
                u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
            });
        let project_name = project.name.clone();
        Self {
            saved_at_unix_ms,
            project_name,
            origin_dir,
            revision,
            project,
        }
    }

    /// 提取不包含完整工程文档的轻量级恢复摘要。
    pub fn summary(&self) -> RecoverySummary {
        RecoverySummary {
            saved_at_unix_ms: self.saved_at_unix_ms,
            project_name: self.project_name.clone(),
            origin_dir: self.origin_dir.clone(),
            revision: self.revision,
        }
    }
}

/// 返回用户本地数据目录下的默认崩溃恢复快照路径（`<data_local_dir>/Aurtrack/recovery/autosave.json`）。
pub fn default_recovery_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| {
        dir.join("Aurtrack")
            .join("recovery")
            .join(RECOVERY_FILE_NAME)
    })
}

/// 校验工程合法性并将崩溃恢复快照原子写入指定路径（自动创建缺失父目录）。
pub fn write_recovery_snapshot(path: &Path, snapshot: &RecoverySnapshot) -> Result<(), DocError> {
    validate_project(&snapshot.project)?;
    let payload = serde_json::to_vec(snapshot)?;
    if payload.len() as u64 > MAX_RECOVERY_BYTES {
        return Err(DocError::Validation(format!(
            "{RECOVERY_FILE_NAME} 体积（{} 字节）超过安全上限（{MAX_RECOVERY_BYTES} 字节）",
            payload.len()
        )));
    }
    ensure_regular_or_missing(path)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| DocError::io(parent, err))?;
    }
    atomic_write_bytes(path, &payload)
}

/// 以有界安全方式读取并校验崩溃恢复快照；若文件不存在则返回 `Ok(None)`。
pub fn load_recovery_snapshot(path: &Path) -> Result<Option<RecoverySnapshot>, DocError> {
    let Some(bytes) = read_regular_file_bounded(path, RECOVERY_FILE_NAME, MAX_RECOVERY_BYTES)?
    else {
        return Ok(None);
    };
    let snapshot: RecoverySnapshot = serde_json::from_slice(&bytes)?;
    validate_project(&snapshot.project)?;
    Ok(Some(snapshot))
}

/// 读取并校验崩溃恢复快照后返回其轻量摘要；若文件不存在则返回 `Ok(None)`。
pub fn inspect_recovery_snapshot(path: &Path) -> Result<Option<RecoverySummary>, DocError> {
    Ok(load_recovery_snapshot(path)?.map(|snapshot| snapshot.summary()))
}

/// 清除指定路径上的崩溃恢复快照文件；若文件不存在则静默忽略。
pub fn clear_recovery_snapshot(path: &Path) -> Result<(), DocError> {
    if !ensure_regular_or_missing(path)? {
        return Ok(());
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(DocError::io(path, err)),
    }
}

/// 检查目标路径是否为普通文件（返回 `Ok(true)`）或不存在（返回 `Ok(false)`），
/// 严格拒绝符号链接与目录等非普通文件类型。
fn ensure_regular_or_missing(path: &Path) -> Result<bool, DocError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                return Err(DocError::PathTraversal(path.display().to_string()));
            }
            if !file_type.is_file() {
                return Err(DocError::Validation(format!(
                    "{RECOVERY_FILE_NAME} 必须是普通文件"
                )));
            }
            Ok(true)
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(DocError::io(path, err)),
    }
}
