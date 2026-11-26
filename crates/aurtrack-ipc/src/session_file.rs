use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::IpcError;
use crate::wire::constant_time_eq;

/// 当前本地 IPC 线协议与会话文件版本号。
pub const PROTOCOL_VERSION: u32 = 1;

/// 允许显式覆盖默认会话文件路径的环境变量名。
pub const SESSION_FILE_ENV: &str = "AURTRACK_SESSION_FILE";

/// 默认缓存目录下的应用子目录名。
pub const SESSION_DIR_NAME: &str = "Aurtrack";

/// 默认会话描述文件名。
pub const SESSION_FILE_NAME: &str = "session.json";

/// 随机 Bearer 令牌原始字节长度（32 字节 = 256 位熵 = 64 位小写十六进制字符）。
pub const TOKEN_BYTES_LEN: usize = 32;

const MAX_SESSION_FILE_BYTES: u64 = 64 * 1024;
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// 运行中 Aurtrack 会话的发现描述符，以原子方式落盘并在认证阶段核验。
#[non_exhaustive]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionDescriptor {
    pub port: u16,
    pub pid: u32,
    pub token: String,
    pub protocol_version: u32,
}

impl SessionDescriptor {
    /// 使用指定端口、进程号与令牌构造当前协议版本的会话描述符。
    pub fn new(port: u16, pid: u32, token: impl Into<String>) -> Self {
        Self {
            port,
            pid,
            token: token.into(),
            protocol_version: PROTOCOL_VERSION,
        }
    }

    /// 为当前进程生成携带 256 位密码学随机 Bearer 令牌的新会话描述符。
    pub fn generate(port: u16) -> Result<Self, IpcError> {
        let token = generate_bearer_token()?;
        let descriptor = Self::new(port, std::process::id(), token);
        descriptor.validate()?;
        Ok(descriptor)
    }

    /// 校验会话描述符的端口、协议版本与令牌基本合法性。
    pub fn validate(&self) -> Result<(), IpcError> {
        if self.port == 0 {
            return Err(IpcError::InvalidSession("会话端口不能为 0".to_owned()));
        }
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::InvalidSession(format!(
                "会话协议版本不兼容：期望 {PROTOCOL_VERSION}，实际 {}",
                self.protocol_version
            )));
        }
        if self.token.is_empty()
            || self.token.len() > 256
            || self.token.bytes().any(|byte| byte.is_ascii_control())
        {
            return Err(IpcError::InvalidSession(
                "会话 Bearer 令牌为空或包含非法控制字符".to_owned(),
            ));
        }
        Ok(())
    }
}

impl fmt::Debug for SessionDescriptor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SessionDescriptor")
            .field("port", &self.port)
            .field("pid", &self.pid)
            .field("token", &"<redacted>")
            .field("protocol_version", &self.protocol_version)
            .finish()
    }
}

/// 通过操作系统 CSPRNG（`getrandom`）生成 32 字节（64 字符小写十六进制）随机 Bearer 令牌。
pub fn generate_bearer_token() -> Result<String, IpcError> {
    let mut bytes = [0_u8; TOKEN_BYTES_LEN];
    getrandom::fill(&mut bytes).map_err(|err| IpcError::EntropyUnavailable(err.to_string()))?;
    Ok(encode_hex_lower(&bytes))
}

/// 返回跨平台默认会话文件路径：优先 `AURTRACK_SESSION_FILE`，否则 `dirs::cache_dir()/Aurtrack/session.json`。
pub fn default_session_file() -> PathBuf {
    let override_path = std::env::var_os(SESSION_FILE_ENV).filter(|value| !value.is_empty());
    resolve_session_file(override_path, dirs::cache_dir())
}

/// 纯函数路径解析：供单测独立验证环境变量覆盖与缓存目录回退，不读写任何全局环境变量或用户文件。
pub fn resolve_session_file(
    override_path: Option<OsString>,
    cache_dir: Option<PathBuf>,
) -> PathBuf {
    if let Some(custom) = override_path
        && !custom.is_empty()
    {
        return PathBuf::from(custom);
    }

    let base_dir = cache_dir
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    base_dir.join(SESSION_DIR_NAME).join(SESSION_FILE_NAME)
}

/// 将会话描述符以“同目录私有临时文件 + 原子重命名”方式写入目标路径。
/// 在 Unix 平台上创建文件时即施加 `0o600` 权限，避免令牌暴露给同机其他用户。
pub fn write_session_file(path: &Path, descriptor: &SessionDescriptor) -> Result<(), IpcError> {
    descriptor.validate()?;
    let encoded = serde_json::to_vec_pretty(descriptor)?;

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let temp_path = unique_temp_path(path)?;
    let write_result = (|| -> Result<(), IpcError> {
        let mut file = create_private_temp_file(&temp_path)?;
        file.write_all(&encoded)?;
        file.write_all(b"\n")?;
        file.flush()?;
        file.sync_all()?;
        // Windows 要求先关闭句柄再执行覆盖重命名。
        drop(file);
        fs::rename(&temp_path, path)?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result
}

/// 从显式路径读取并校验会话描述符（限制最大读取字节数防止异常大文件）。
pub fn read_session_file(path: &Path) -> Result<SessionDescriptor, IpcError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(IpcError::SessionNotRunning {
                path: path.to_path_buf(),
            });
        },
        Err(err) => return Err(IpcError::from_io(err)),
    };

    let mut content = Vec::new();
    file.take(MAX_SESSION_FILE_BYTES + 1)
        .read_to_end(&mut content)?;
    if content.len() as u64 > MAX_SESSION_FILE_BYTES {
        return Err(IpcError::InvalidSession(format!(
            "会话文件体积超过上限 {MAX_SESSION_FILE_BYTES} 字节（{}）",
            path.display()
        )));
    }

    let descriptor: SessionDescriptor = serde_json::from_slice(&content).map_err(|err| {
        IpcError::InvalidSession(format!("解析会话文件失败（{}）：{err}", path.display()))
    })?;
    descriptor.validate()?;
    Ok(descriptor)
}

/// 仅当磁盘上的会话文件与本实例 `(port, token)` 完全匹配时才删除它，防止误删新启动实例的文件。
pub fn remove_session_file_if_matches(
    path: &Path,
    port: u16,
    token: &str,
) -> Result<bool, IpcError> {
    let current = match read_session_file(path) {
        Ok(descriptor) => descriptor,
        Err(IpcError::SessionNotRunning { .. } | IpcError::InvalidSession(_)) => return Ok(false),
        Err(err) => return Err(err),
    };

    if current.port != port || !constant_time_eq(current.token.as_bytes(), token.as_bytes()) {
        return Ok(false);
    }

    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(IpcError::from_io(err)),
    }
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0F)]));
    }
    out
}

fn unique_temp_path(target: &Path) -> Result<PathBuf, IpcError> {
    let mut nonce = [0_u8; 8];
    getrandom::fill(&mut nonce).map_err(|err| IpcError::EntropyUnavailable(err.to_string()))?;
    let file_name = target
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(SESSION_FILE_NAME);
    let temp_name = format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        encode_hex_lower(&nonce)
    );
    Ok(match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(temp_name),
        _ => PathBuf::from(temp_name),
    })
}

#[cfg(unix)]
fn create_private_temp_file(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

#[cfg(not(unix))]
fn create_private_temp_file(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{
        PROTOCOL_VERSION, SESSION_DIR_NAME, SESSION_FILE_NAME, SessionDescriptor, TOKEN_BYTES_LEN,
        generate_bearer_token, read_session_file, remove_session_file_if_matches,
        resolve_session_file, write_session_file,
    };
    use crate::error::IpcError;

    fn must_ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(err) => panic!("预期成功，实际失败：{err:?}"),
        }
    }

    fn must_err<T: std::fmt::Debug, E>(result: Result<T, E>) -> E {
        match result {
            Ok(value) => panic!("预期失败，实际成功：{value:?}"),
            Err(err) => err,
        }
    }

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let token = must_ok(generate_bearer_token());
            let dir = std::env::temp_dir().join(format!(
                "aurtrack-ipc-test-{label}-{}-{}",
                std::process::id(),
                &token[..16]
            ));
            must_ok(fs::create_dir_all(&dir));
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn generated_bearer_tokens_are_64_hex_chars_and_distinct() {
        let first = must_ok(generate_bearer_token());
        let second = must_ok(generate_bearer_token());
        assert_eq!(first.len(), TOKEN_BYTES_LEN * 2);
        assert_eq!(second.len(), TOKEN_BYTES_LEN * 2);
        assert!(
            first
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_ne!(first, second);
    }

    #[test]
    fn resolve_session_file_honors_override_and_cache_fallback() {
        let overridden = resolve_session_file(
            Some(OsString::from("custom/session.json")),
            Some(PathBuf::from("cache")),
        );
        assert_eq!(overridden, PathBuf::from("custom/session.json"));

        let empty_override =
            resolve_session_file(Some(OsString::new()), Some(PathBuf::from("cache")));
        assert_eq!(
            empty_override,
            PathBuf::from("cache")
                .join(SESSION_DIR_NAME)
                .join(SESSION_FILE_NAME)
        );
    }

    #[test]
    fn atomic_write_read_and_matching_cleanup_work_in_isolated_dir() {
        let dir = TempDirGuard::new("session-file");
        let path = dir.path().join("session.json");
        let first = must_ok(SessionDescriptor::generate(41_001));
        assert_eq!(first.protocol_version, PROTOCOL_VERSION);
        assert!(!format!("{first:?}").contains(&first.token));

        must_ok(write_session_file(&path, &first));
        let loaded = must_ok(read_session_file(&path));
        assert_eq!(loaded, first);

        // 端口或令牌不匹配时绝不误删；覆盖写入新实例后，旧实例也无法删掉新实例文件。
        let try_rm =
            |port, token: &str| must_ok(remove_session_file_if_matches(&path, port, token));
        assert!(!try_rm(41_002, &first.token));
        assert!(!try_rm(first.port, "wrong-token"));
        assert!(path.exists());

        let second = must_ok(SessionDescriptor::generate(41_002));
        must_ok(write_session_file(&path, &second));
        assert!(!try_rm(first.port, &first.token));
        assert_eq!(must_ok(read_session_file(&path)), second);

        // 匹配新实例 (port, token) 时清理成功。
        assert!(try_rm(second.port, &second.token));
        assert!(!path.exists());
        assert!(matches!(
            must_err(read_session_file(&path)),
            IpcError::SessionNotRunning { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn session_file_has_owner_only_permissions_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDirGuard::new("unix-mode");
        let path = dir.path().join("session.json");
        let descriptor = must_ok(SessionDescriptor::generate(41_003));
        must_ok(write_session_file(&path, &descriptor));

        let metadata = must_ok(fs::metadata(&path));
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    }
}
