mod codec;

use std::fs;
use std::path::{Path, PathBuf};

use aurtrack_core::SampleRate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{ContentHash, DecodedAudio, MediaError};

/// 默认多级波形 mipmap 桶大小（帧/桶），覆盖从精细编辑到整曲总览的 60fps 渲染需求。
pub const DEFAULT_PEAK_BUCKETS: [u32; 4] = [64, 256, 1_024, 4_096];

/// 单个波形桶内的最小与最大采样包络。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PeakPair {
    pub min: f32,
    pub max: f32,
}

impl PeakPair {
    pub const SILENT: Self = Self { min: 0.0, max: 0.0 };

    /// 安全构造峰值对，防御 `NaN` 与 `min > max`。
    pub fn new(min: f32, max: f32) -> Self {
        let clean_min = if min.is_finite() { min } else { 0.0 };
        let clean_max = if max.is_finite() { max } else { 0.0 };
        if clean_min <= clean_max {
            Self {
                min: clean_min,
                max: clean_max,
            }
        } else {
            Self {
                min: clean_max,
                max: clean_min,
            }
        }
    }

    /// 合并两个相邻峰值桶，严格保留瞬态极值。
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// 返回该桶的绝对峰值幅度。
    pub fn peak_abs(self) -> f32 {
        self.min.abs().max(self.max.abs())
    }
}

/// 单一分辨率层级的立体声波形峰值数组。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PeakLevel {
    pub frames_per_bucket: u32,
    pub left: Vec<PeakPair>,
    pub right: Vec<PeakPair>,
}

impl PeakLevel {
    pub fn buckets(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    pub fn is_empty(&self) -> bool {
        self.buckets() == 0
    }
}

/// 面向 Canvas 时间线渲染的波形区间查询切片。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PeakSlice {
    /// 当前返回切片对应的等效每桶帧数。
    pub frames_per_bucket: u32,
    /// 裁剪至音频边界后的起始帧。
    pub start_frame: u64,
    /// 裁剪至音频边界后的结束帧（开区间）。
    pub end_frame: u64,
    pub left: Vec<PeakPair>,
    pub right: Vec<PeakPair>,
}

impl PeakSlice {
    pub fn buckets(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    pub fn is_empty(&self) -> bool {
        self.buckets() == 0
    }
}

/// 面向 60fps Canvas 时间线的多级 Mipmap 立体声波形峰值缓存。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WaveformPeaks {
    pub source_hash: ContentHash,
    pub sample_rate: SampleRate,
    pub total_frames: u64,
    pub levels: Vec<PeakLevel>,
}

impl WaveformPeaks {
    /// 使用默认 `[64, 256, 1024, 4096]` 帧/桶层级计算音频的多级波形峰值。
    pub fn from_audio(audio: &DecodedAudio) -> Result<Self, MediaError> {
        Self::from_audio_with_levels(audio, &DEFAULT_PEAK_BUCKETS)
    }

    /// 使用自定义桶大小列表计算多级波形峰值（自动去重并按升序构建层级）。
    pub fn from_audio_with_levels(
        audio: &DecodedAudio,
        bucket_sizes: &[u32],
    ) -> Result<Self, MediaError> {
        if audio.left.len() != audio.right.len() {
            return Err(MediaError::ChannelLengthMismatch {
                left: audio.left.len(),
                right: audio.right.len(),
            });
        }
        if bucket_sizes.is_empty() || bucket_sizes.contains(&0) {
            return Err(MediaError::InvalidParameter(
                "波形峰值桶大小列表不能为空且每项必须大于 0".to_owned(),
            ));
        }

        let mut sorted = bucket_sizes.to_vec();
        sorted.sort_unstable();
        sorted.dedup();

        let mut levels: Vec<PeakLevel> = Vec::with_capacity(sorted.len());
        for frames_per_bucket in sorted {
            let level = build_level(audio, frames_per_bucket, levels.last());
            levels.push(level);
        }

        Ok(Self {
            source_hash: audio.hash.clone(),
            sample_rate: audio.sample_rate,
            total_frames: audio.left.len() as u64,
            levels,
        })
    }

    /// 按指定音频帧范围与目标像素列数（`target_buckets`）选择最优 mipmap 并返回峰值切片。
    ///
    /// 当所选层级桶数多于 `target_buckets` 时按极值合并下采样，保证瞬态峰值绝不丢失；
    /// 当缩放极近导致桶数少于 `target_buckets` 时直接返回最细层级，不人为插值失真。
    pub fn query_range(
        &self,
        start_frame: u64,
        end_frame: u64,
        target_buckets: usize,
    ) -> PeakSlice {
        let start = start_frame.min(self.total_frames);
        let end = end_frame.min(self.total_frames);
        if start >= end || target_buckets == 0 || self.levels.is_empty() {
            return PeakSlice {
                frames_per_bucket: 1,
                start_frame: start,
                end_frame: start,
                left: Vec::new(),
                right: Vec::new(),
            };
        }

        let span_frames = end - start;
        let ideal_fpb = span_frames.div_ceil(target_buckets as u64).max(1);
        let Some(level) = select_best_level(&self.levels, ideal_fpb) else {
            return PeakSlice {
                frames_per_bucket: 1,
                start_frame: start,
                end_frame: start,
                left: Vec::new(),
                right: Vec::new(),
            };
        };

        let fpb = u64::from(level.frames_per_bucket.max(1));
        let max_buckets = level.buckets();
        let start_bucket = (start / fpb).min(max_buckets as u64) as usize;
        let end_bucket = end.div_ceil(fpb).min(max_buckets as u64) as usize;
        if start_bucket >= end_bucket {
            return PeakSlice {
                frames_per_bucket: level.frames_per_bucket,
                start_frame: start,
                end_frame: end,
                left: Vec::new(),
                right: Vec::new(),
            };
        }

        let src_left = &level.left[start_bucket..end_bucket];
        let src_right = &level.right[start_bucket..end_bucket];
        if src_left.len() <= target_buckets {
            return PeakSlice {
                frames_per_bucket: level.frames_per_bucket,
                start_frame: start,
                end_frame: end,
                left: src_left.to_vec(),
                right: src_right.to_vec(),
            };
        }

        let left = reduce_peaks_to_buckets(src_left, target_buckets);
        let right = reduce_peaks_to_buckets(src_right, target_buckets);
        let effective_fpb = u32::try_from(ideal_fpb).unwrap_or(u32::MAX);
        PeakSlice {
            frames_per_bucket: effective_fpb,
            start_frame: start,
            end_frame: end,
            left,
            right,
        }
    }

    /// 返回给定素材哈希对应的标准缓存文件名（`<blake3>.atpk`）。
    pub fn cache_file_name(source_hash: &ContentHash) -> String {
        format!("{}.atpk", source_hash.as_str())
    }

    /// 拼装 `cache/` 目录下对应素材的波形缓存路径。
    pub fn cache_path(cache_dir: impl AsRef<Path>, source_hash: &ContentHash) -> PathBuf {
        cache_dir.as_ref().join(Self::cache_file_name(source_hash))
    }

    /// 编码为带 `blake3` 完整性校验的紧凑二进制缓存字节。
    pub fn to_bytes(&self) -> Result<Vec<u8>, MediaError> {
        codec::encode_peaks(self)
    }

    /// 从紧凑二进制缓存字节解码，并可选校验 `source_hash`。
    pub fn from_bytes(
        bytes: &[u8],
        expected_hash: Option<&ContentHash>,
    ) -> Result<Self, MediaError> {
        codec::decode_peaks(bytes, expected_hash)
    }

    /// 将波形峰值写入指定文件路径（自动创建缺失父目录）。
    pub fn write_to_file(&self, path: impl AsRef<Path>) -> Result<(), MediaError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let encoded = self.to_bytes()?;
        fs::write(path, encoded)?;
        Ok(())
    }

    /// 从指定缓存文件读取波形峰值，并强制校验 `source_hash` 与完整性校验和。
    pub fn read_from_file(
        path: impl AsRef<Path>,
        expected_hash: &ContentHash,
    ) -> Result<Self, MediaError> {
        let bytes = fs::read(path.as_ref())?;
        Self::from_bytes(&bytes, Some(expected_hash))
    }

    /// 将波形峰值保存到工程 `cache/` 目录，返回写入的缓存文件路径。
    pub fn save_to_cache(&self, cache_dir: impl AsRef<Path>) -> Result<PathBuf, MediaError> {
        let path = Self::cache_path(cache_dir, &self.source_hash);
        self.write_to_file(&path)?;
        Ok(path)
    }

    /// 从工程 `cache/` 目录加载指定素材的波形峰值并校验 `source_hash`。
    pub fn load_from_cache(
        cache_dir: impl AsRef<Path>,
        expected_hash: &ContentHash,
    ) -> Result<Self, MediaError> {
        let path = Self::cache_path(cache_dir, expected_hash);
        Self::read_from_file(path, expected_hash)
    }
}

fn build_level(
    audio: &DecodedAudio,
    frames_per_bucket: u32,
    previous: Option<&PeakLevel>,
) -> PeakLevel {
    // 若上一层分辨率可整除当前桶大小，直接基于上一层归约，结果完全等价且快数倍。
    if let Some(prev) = previous
        && frames_per_bucket.is_multiple_of(prev.frames_per_bucket)
    {
        let factor = (frames_per_bucket / prev.frames_per_bucket) as usize;
        return PeakLevel {
            frames_per_bucket,
            left: reduce_peak_chunks(&prev.left, factor),
            right: reduce_peak_chunks(&prev.right, factor),
        };
    }

    let bucket = frames_per_bucket as usize;
    PeakLevel {
        frames_per_bucket,
        left: compute_channel_peaks(&audio.left, bucket),
        right: compute_channel_peaks(&audio.right, bucket),
    }
}

fn compute_channel_peaks(samples: &[f32], frames_per_bucket: usize) -> Vec<PeakPair> {
    samples
        .chunks(frames_per_bucket)
        .map(peak_pair_from_samples)
        .collect()
}

fn peak_pair_from_samples(samples: &[f32]) -> PeakPair {
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;
    for &sample in samples {
        if sample.is_finite() {
            min_val = min_val.min(sample);
            max_val = max_val.max(sample);
        }
    }
    if min_val.is_finite() && max_val.is_finite() {
        PeakPair {
            min: min_val,
            max: max_val,
        }
    } else {
        PeakPair::SILENT
    }
}

fn reduce_peak_chunks(pairs: &[PeakPair], factor: usize) -> Vec<PeakPair> {
    pairs.chunks(factor).map(merge_peak_slice).collect()
}

fn merge_peak_slice(slice: &[PeakPair]) -> PeakPair {
    let Some((&first, rest)) = slice.split_first() else {
        return PeakPair::SILENT;
    };
    rest.iter().copied().fold(first, PeakPair::merge)
}

fn select_best_level(levels: &[PeakLevel], ideal_fpb: u64) -> Option<&PeakLevel> {
    // 优先选择不超过 ideal_fpb 的最粗层级；若已放大到超过最细层级，则回退到最细层级。
    levels
        .iter()
        .filter(|level| u64::from(level.frames_per_bucket) <= ideal_fpb)
        .max_by_key(|level| level.frames_per_bucket)
        .or_else(|| levels.iter().min_by_key(|level| level.frames_per_bucket))
}

fn reduce_peaks_to_buckets(source: &[PeakPair], target_buckets: usize) -> Vec<PeakPair> {
    let src_len = source.len();
    let mut out = Vec::with_capacity(target_buckets);
    for idx in 0..target_buckets {
        let start = (idx * src_len) / target_buckets;
        let end = (((idx + 1) * src_len) / target_buckets)
            .max(start + 1)
            .min(src_len);
        out.push(merge_peak_slice(&source[start..end]));
    }
    out
}

#[cfg(test)]
mod tests;
