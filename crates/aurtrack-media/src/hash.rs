use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::MediaError;

/// 流式文件哈希读取块大小（64 KiB），兼顾磁盘吞吐与低内存占用。
const HASH_READ_BUFFER_BYTES: usize = 64 * 1024;

/// 64 位小写十六进制 `blake3` 内容摘要，用于素材去重与波形缓存一致性校验。
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct ContentHash(String);

impl ContentHash {
    /// 标准 `blake3` 十六进制摘要长度（32 字节 = 64 字符）。
    pub const HEX_LEN: usize = 64;

    /// 从 64 位十六进制字符串构造并规范化为小写。
    pub fn new(hex: impl Into<String>) -> Result<Self, MediaError> {
        let raw = hex.into();
        if raw.len() != Self::HEX_LEN || !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(MediaError::InvalidContentHash(raw));
        }
        Ok(Self(raw.to_ascii_lowercase()))
    }

    /// 计算内存字节切片的 `blake3` 摘要。
    pub fn from_bytes(bytes: &[u8]) -> Self {
        hash_bytes(bytes)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> String {
        self.0
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for ContentHash {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// 计算字节切片的 64 位十六进制 `blake3` 内容摘要。
pub fn hash_bytes(bytes: &[u8]) -> ContentHash {
    let digest = blake3::hash(bytes);
    ContentHash(digest.to_hex().to_string())
}

/// 流式读取文件并计算 64 位十六进制 `blake3` 内容摘要，避免大音频文件整文件占内存。
pub fn hash_file(path: impl AsRef<Path>) -> Result<ContentHash, MediaError> {
    let mut file = File::open(path.as_ref())?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0_u8; HASH_READ_BUFFER_BYTES];
    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    Ok(ContentHash(hasher.finalize().to_hex().to_string()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn unique_temp_file(name: &str) -> std::path::PathBuf {
        let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "aurtrack-media-hash-{}-{seq}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn blake3_hash_bytes_is_deterministic_and_hex_formatted() {
        let payload = b"aurtrack-deterministic-audio-payload";
        let first = hash_bytes(payload);
        let second = hash_bytes(payload);
        let altered = hash_bytes(b"aurtrack-deterministic-audio-payloae");

        assert_eq!(first, second);
        assert_ne!(first, altered);
        assert_eq!(first.as_str().len(), ContentHash::HEX_LEN);
        assert!(
            first
                .as_str()
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }

    #[test]
    fn hash_file_matches_hash_bytes_across_chunk_boundaries() -> Result<(), MediaError> {
        let path = unique_temp_file("large.bin");
        // 超过 64 KiB 缓冲以验证多轮流式更新。
        let payload: Vec<u8> = (0_u32..150_000).map(|idx| (idx % 251) as u8).collect();
        fs::write(&path, &payload)?;

        let file_digest = hash_file(&path);
        let _ = fs::remove_file(&path);
        let file_digest = file_digest?;

        assert_eq!(file_digest, hash_bytes(&payload));
        Ok(())
    }

    #[test]
    fn content_hash_validation_normalizes_case_and_rejects_malformed() -> Result<(), MediaError> {
        let valid_upper = "A".repeat(64);
        let parsed = ContentHash::new(valid_upper)?;
        assert_eq!(parsed.as_str(), "a".repeat(64));

        assert!(ContentHash::new("short").is_err());
        assert!(ContentHash::new("g".repeat(64)).is_err());
        assert!(ContentHash::new("0".repeat(63)).is_err());
        Ok(())
    }
}
