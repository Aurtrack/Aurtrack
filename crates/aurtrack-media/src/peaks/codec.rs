use aurtrack_core::SampleRate;

use super::{PeakLevel, PeakPair, WaveformPeaks};
use crate::{ContentHash, MediaError};

const CACHE_MAGIC: &[u8; 4] = b"ATPK";
const CACHE_VERSION: u16 = 1;
const CHECKSUM_BYTES: usize = 32;
const BYTES_PER_STEREO_BUCKET: usize = 16;

/// 将多级波形峰值序列化为紧凑二进制格式，尾部附加 32 字节 `blake3` 完整性校验。
pub(super) fn encode_peaks(peaks: &WaveformPeaks) -> Result<Vec<u8>, MediaError> {
    let hash_bytes = peaks.source_hash.as_str().as_bytes();
    if hash_bytes.len() != ContentHash::HEX_LEN {
        return Err(MediaError::InvalidContentHash(
            peaks.source_hash.as_str().to_owned(),
        ));
    }

    let level_count = u32::try_from(peaks.levels.len())
        .map_err(|_| MediaError::CorruptCache("波形缓存层级数量超出上限".to_owned()))?;

    let mut total_buckets = 0_usize;
    for level in &peaks.levels {
        if level.frames_per_bucket == 0 {
            return Err(MediaError::CorruptCache(
                "波形层级每桶帧数不能为 0".to_owned(),
            ));
        }
        if level.left.len() != level.right.len() {
            return Err(MediaError::ChannelLengthMismatch {
                left: level.left.len(),
                right: level.right.len(),
            });
        }
        total_buckets = total_buckets
            .checked_add(level.left.len())
            .ok_or_else(|| MediaError::CorruptCache("波形缓存总桶数溢出".to_owned()))?;
    }

    let header_len = 4 + 2 + 2 + ContentHash::HEX_LEN + 4 + 8 + 4;
    let body_len = peaks.levels.len() * 8 + total_buckets * BYTES_PER_STEREO_BUCKET;
    let mut out = Vec::with_capacity(header_len + body_len + CHECKSUM_BYTES);

    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(hash_bytes);
    out.extend_from_slice(&peaks.sample_rate.as_u32().to_le_bytes());
    out.extend_from_slice(&peaks.total_frames.to_le_bytes());
    out.extend_from_slice(&level_count.to_le_bytes());

    for level in &peaks.levels {
        let bucket_count = u32::try_from(level.left.len())
            .map_err(|_| MediaError::CorruptCache("单层波形桶数超出 32 位上限".to_owned()))?;
        out.extend_from_slice(&level.frames_per_bucket.to_le_bytes());
        out.extend_from_slice(&bucket_count.to_le_bytes());
        write_peak_pairs(&mut out, &level.left)?;
        write_peak_pairs(&mut out, &level.right)?;
    }

    let checksum = blake3::hash(&out);
    out.extend_from_slice(checksum.as_bytes());
    Ok(out)
}

/// 从紧凑二进制格式反序列化波形峰值，并强制校验文件完整性与 `source_hash`。
pub(super) fn decode_peaks(
    bytes: &[u8],
    expected_hash: Option<&ContentHash>,
) -> Result<WaveformPeaks, MediaError> {
    if bytes.len() < CHECKSUM_BYTES + 4 {
        return Err(MediaError::CorruptCache(
            "波形缓存文件过短，已截断".to_owned(),
        ));
    }

    let payload_len = bytes.len() - CHECKSUM_BYTES;
    let (payload, stored_checksum) = bytes.split_at(payload_len);
    let computed_checksum = blake3::hash(payload);
    if computed_checksum.as_bytes() != stored_checksum {
        return Err(MediaError::CorruptCache(
            "波形缓存内容校验和不匹配".to_owned(),
        ));
    }

    let mut cursor = ByteCursor::new(payload);
    if cursor.read_exact(4)? != CACHE_MAGIC {
        return Err(MediaError::CorruptCache(
            "无效的波形缓存文件魔数".to_owned(),
        ));
    }

    let version = cursor.read_u16()?;
    if version != CACHE_VERSION {
        return Err(MediaError::CorruptCache(format!(
            "不支持的波形缓存版本：{version}"
        )));
    }
    let _reserved = cursor.read_u16()?;

    let hash_raw = cursor.read_exact(ContentHash::HEX_LEN)?;
    let hash_str = std::str::from_utf8(hash_raw)
        .map_err(|_| MediaError::CorruptCache("波形缓存中的哈希不是合法 UTF-8".to_owned()))?;
    let source_hash =
        ContentHash::new(hash_str).map_err(|err| MediaError::CorruptCache(err.to_string()))?;

    if let Some(expected) = expected_hash
        && source_hash != *expected
    {
        return Err(MediaError::CorruptCache(format!(
            "波形缓存哈希不匹配：缓存为 {source_hash}，预期为 {expected}"
        )));
    }

    let sample_rate = SampleRate::new(cursor.read_u32()?)
        .map_err(|err| MediaError::CorruptCache(err.to_string()))?;
    let total_frames = cursor.read_u64()?;
    let level_count = cursor.read_u32()? as usize;
    let levels = read_levels(&mut cursor, level_count)?;

    if cursor.remaining() != 0 {
        return Err(MediaError::CorruptCache(
            "波形缓存末尾存在未解析多余字节".to_owned(),
        ));
    }

    Ok(WaveformPeaks {
        source_hash,
        sample_rate,
        total_frames,
        levels,
    })
}

fn read_levels(
    cursor: &mut ByteCursor<'_>,
    level_count: usize,
) -> Result<Vec<PeakLevel>, MediaError> {
    // 防止损坏文件声明巨大层级数导致预分配 OOM。
    if cursor.remaining() < level_count.saturating_mul(8) {
        return Err(MediaError::CorruptCache(
            "波形缓存层级头数据不足".to_owned(),
        ));
    }

    let mut levels = Vec::with_capacity(level_count);
    for _ in 0..level_count {
        let frames_per_bucket = cursor.read_u32()?;
        if frames_per_bucket == 0 {
            return Err(MediaError::CorruptCache("波形层级每桶帧数为 0".to_owned()));
        }
        let bucket_count = cursor.read_u32()? as usize;
        let needed_bytes = bucket_count
            .checked_mul(BYTES_PER_STEREO_BUCKET)
            .ok_or_else(|| MediaError::CorruptCache("波形缓存桶字节数溢出".to_owned()))?;
        if cursor.remaining() < needed_bytes {
            return Err(MediaError::CorruptCache(
                "波形缓存峰值数据被截断".to_owned(),
            ));
        }

        let left = read_peak_pairs(cursor, bucket_count)?;
        let right = read_peak_pairs(cursor, bucket_count)?;
        levels.push(PeakLevel {
            frames_per_bucket,
            left,
            right,
        });
    }
    Ok(levels)
}

fn write_peak_pairs(out: &mut Vec<u8>, pairs: &[PeakPair]) -> Result<(), MediaError> {
    for pair in pairs {
        if !pair.min.is_finite() || !pair.max.is_finite() || pair.min > pair.max {
            return Err(MediaError::CorruptCache(
                "待写入波形峰值包含非法浮点或 min > max".to_owned(),
            ));
        }
        out.extend_from_slice(&pair.min.to_le_bytes());
        out.extend_from_slice(&pair.max.to_le_bytes());
    }
    Ok(())
}

fn read_peak_pairs(cursor: &mut ByteCursor<'_>, count: usize) -> Result<Vec<PeakPair>, MediaError> {
    let mut pairs = Vec::with_capacity(count);
    for _ in 0..count {
        let min_val = cursor.read_f32()?;
        let max_val = cursor.read_f32()?;
        if !min_val.is_finite() || !max_val.is_finite() || min_val > max_val {
            return Err(MediaError::CorruptCache(
                "波形峰值包含非法浮点或 min > max".to_owned(),
            ));
        }
        pairs.push(PeakPair {
            min: min_val,
            max: max_val,
        });
    }
    Ok(pairs)
}

struct ByteCursor<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> ByteCursor<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.offset)
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], MediaError> {
        let end = self
            .offset
            .checked_add(len)
            .ok_or_else(|| MediaError::CorruptCache("波形缓存读取偏移溢出".to_owned()))?;
        let slice = self
            .data
            .get(self.offset..end)
            .ok_or_else(|| MediaError::CorruptCache("波形缓存数据提前结束".to_owned()))?;
        self.offset = end;
        Ok(slice)
    }

    fn read_u16(&mut self) -> Result<u16, MediaError> {
        let raw = self.read_exact(2)?;
        Ok(u16::from_le_bytes([raw[0], raw[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, MediaError> {
        let raw = self.read_exact(4)?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, MediaError> {
        let raw = self.read_exact(8)?;
        Ok(u64::from_le_bytes([
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ]))
    }

    fn read_f32(&mut self) -> Result<f32, MediaError> {
        let raw = self.read_exact(4)?;
        Ok(f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }
}
