use std::f32::consts::TAU;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use aurtrack_core::SampleRate;

use super::{DEFAULT_PEAK_BUCKETS, PeakPair, WaveformPeaks};
use crate::{DecodedAudio, MediaError, hash_bytes};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

fn unique_temp_cache_dir(tag: &str) -> PathBuf {
    let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "aurtrack-media-peaks-{}-{seq}-{tag}",
        std::process::id()
    ))
}

fn build_test_audio(frames: usize) -> DecodedAudio {
    let sr = 48_000.0_f32;
    let mut left: Vec<f32> = (0..frames)
        .map(|idx| 0.4 * (TAU * 220.0 * idx as f32 / sr).sin())
        .collect();
    let mut right: Vec<f32> = (0..frames)
        .map(|idx| 0.25 * (TAU * 660.0 * idx as f32 / sr).sin())
        .collect();
    // 注入孤立瞬态峰值，验证多级归约与区间下采样不会丢失尖峰。
    if frames > 5_000 {
        left[2_500] = 0.98;
        right[4_200] = -0.95;
    }
    DecodedAudio {
        sample_rate: SampleRate::DEFAULT,
        left,
        right,
        hash: hash_bytes(b"peaks-test-asset"),
    }
}

#[test]
fn computes_default_mipmap_levels_and_preserves_transients() -> Result<(), MediaError> {
    let frames = 10_000;
    let audio = build_test_audio(frames);
    let peaks = WaveformPeaks::from_audio(&audio)?;

    assert_eq!(peaks.total_frames, frames as u64);
    assert_eq!(peaks.levels.len(), DEFAULT_PEAK_BUCKETS.len());

    for (level, &expected_fpb) in peaks.levels.iter().zip(&DEFAULT_PEAK_BUCKETS) {
        assert_eq!(level.frames_per_bucket, expected_fpb);
        let expected_buckets = frames.div_ceil(expected_fpb as usize);
        assert_eq!(level.buckets(), expected_buckets);

        let max_l = level
            .left
            .iter()
            .fold(f32::NEG_INFINITY, |acc, pair| acc.max(pair.max));
        let min_r = level
            .right
            .iter()
            .fold(f32::INFINITY, |acc, pair| acc.min(pair.min));
        assert!((max_l - 0.98).abs() < 1e-6);
        assert!((min_r + 0.95).abs() < 1e-6);
    }
    Ok(())
}

#[test]
fn query_range_selects_optimal_level_and_handles_edges() -> Result<(), MediaError> {
    let audio = build_test_audio(16_384);
    let peaks = WaveformPeaks::from_audio(&audio)?;

    // 精细缩放：区间仅 256 帧、目标 100 列 -> 直接返回 64 帧/桶的 4 个精确桶。
    let zoomed_in = peaks.query_range(0, 256, 100);
    assert_eq!(zoomed_in.frames_per_bucket, 64);
    assert_eq!(zoomed_in.buckets(), 4);

    // 中等缩放：区间 4096 帧、目标 16 列 -> 256 帧/桶正好对齐 16 列。
    let mid_zoom = peaks.query_range(0, 4_096, 16);
    assert_eq!(mid_zoom.frames_per_bucket, 256);
    assert_eq!(mid_zoom.buckets(), 16);

    // 全局总览：16384 帧压缩到 32 列 -> 精确输出 32 列且保留 0.98 瞬态峰值。
    let overview = peaks.query_range(0, 16_384, 32);
    assert_eq!(overview.buckets(), 32);
    let overview_max_l = overview
        .left
        .iter()
        .fold(f32::NEG_INFINITY, |acc, pair| acc.max(pair.max));
    assert!((overview_max_l - 0.98).abs() < 1e-6);

    // 越界与空区间应安全返回空切片而非 panic。
    assert!(peaks.query_range(20_000, 30_000, 64).is_empty());
    assert!(peaks.query_range(1_000, 500, 64).is_empty());
    assert!(peaks.query_range(0, 1_000, 0).is_empty());
    Ok(())
}

#[test]
fn cache_save_load_round_trip_and_corruption_detection() -> Result<(), MediaError> {
    let audio = build_test_audio(8_192);
    let peaks = WaveformPeaks::from_audio(&audio)?;
    let cache_dir = unique_temp_cache_dir("cache");

    let saved_path = peaks.save_to_cache(&cache_dir)?;
    let loaded = WaveformPeaks::load_from_cache(&cache_dir, &audio.hash);
    let wrong_hash = hash_bytes(b"different-audio-asset");
    let mismatch = WaveformPeaks::read_from_file(&saved_path, &wrong_hash);

    // 篡改缓存文件中间 1 字节，验证 blake3 完整性校验能检出损坏。
    let mut raw = fs::read(&saved_path)?;
    if let Some(byte) = raw.get_mut(80) {
        *byte ^= 0x5A;
    }
    fs::write(&saved_path, raw)?;
    let corrupted = WaveformPeaks::load_from_cache(&cache_dir, &audio.hash);

    let _ = fs::remove_dir_all(&cache_dir);

    assert_eq!(loaded?, peaks);
    assert!(matches!(mismatch, Err(MediaError::CorruptCache(_))));
    assert!(matches!(corrupted, Err(MediaError::CorruptCache(_))));
    Ok(())
}

#[test]
fn peak_pair_sanitizes_nan_and_reversed_bounds() {
    let normalized = PeakPair::new(0.6, -0.4);
    assert!((normalized.min + 0.4).abs() < 1e-6);
    assert!((normalized.max - 0.6).abs() < 1e-6);
    assert!((normalized.peak_abs() - 0.6).abs() < 1e-6);

    let from_nan = PeakPair::new(f32::NAN, f32::INFINITY);
    assert_eq!(from_nan, PeakPair::SILENT);
}
