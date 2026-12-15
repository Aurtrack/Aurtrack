use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use aurtrack_core::{StereoSlice, safe_clamp_f32};
use cpal::{FromSample, SizedSample};
use rtrb::Producer;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 供桌面端设置页与 AI 查询使用的音频输出设备描述。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutputDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub default_sample_rate: u32,
    pub default_channels: u16,
}

impl OutputDeviceInfo {
    pub fn new(
        name: impl Into<String>,
        is_default: bool,
        default_sample_rate: u32,
        default_channels: u16,
    ) -> Self {
        Self {
            name: name.into(),
            is_default,
            default_sample_rate,
            default_channels,
        }
    }
}

/// 供桌面端设置页与 AI 查询使用的音频输入设备描述。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InputDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub default_sample_rate: u32,
    pub default_channels: u16,
}

impl InputDeviceInfo {
    pub fn new(
        name: impl Into<String>,
        is_default: bool,
        default_sample_rate: u32,
        default_channels: u16,
    ) -> Self {
        Self {
            name: name.into(),
            is_default,
            default_sample_rate,
            default_channels,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct InputMeters {
    pub(crate) peak_left: Arc<AtomicU32>,
    pub(crate) peak_right: Arc<AtomicU32>,
    pub(crate) dropped_frames: Arc<AtomicU64>,
}

/// 将非交错立体声块零分配写入交错硬件缓冲。
///
/// - 立体声/多声道设备保留真实左右声道（额外声道清零）；
/// - 仅在硬件本身为单声道时才按等幅 `(L + R) * 0.5` 下混。
pub fn write_interleaved_stereo<T>(
    source: StereoSlice<'_>,
    dest: &mut [T],
    channels: usize,
) -> usize
where
    T: SizedSample + FromSample<f32>,
{
    if channels == 0 {
        return 0;
    }
    let left = source.left();
    let right = source.right();
    let max_frames = (dest.len() / channels).min(source.frames());

    match channels {
        1 => {
            for frame in 0..max_frames {
                let mono = safe_clamp_f32(f32::midpoint(left[frame], right[frame]), -1.0, 1.0);
                dest[frame] = T::from_sample(mono);
            }
        },
        2 => {
            for frame in 0..max_frames {
                let base = frame * 2;
                dest[base] = T::from_sample(safe_clamp_f32(left[frame], -1.0, 1.0));
                dest[base + 1] = T::from_sample(safe_clamp_f32(right[frame], -1.0, 1.0));
            }
        },
        _ => {
            let zero = T::from_sample(0.0_f32);
            for frame in 0..max_frames {
                let base = frame * channels;
                dest[base] = T::from_sample(safe_clamp_f32(left[frame], -1.0, 1.0));
                dest[base + 1] = T::from_sample(safe_clamp_f32(right[frame], -1.0, 1.0));
                for extra in 2..channels {
                    dest[base + extra] = zero;
                }
            }
        },
    }
    max_frames
}

/// 将任意声道数的交错输入样本零分配归一为交错立体声写入环形缓冲并更新原子峰值。
pub(crate) fn push_interleaved_to_stereo<T>(
    data: &[T],
    channels: usize,
    producer: &mut Producer<f32>,
    meters: &InputMeters,
) where
    T: SizedSample,
    f32: FromSample<T>,
{
    if channels == 0 {
        return;
    }
    let frames = data.len() / channels;
    let (mut max_left, mut max_right, mut dropped) = (0.0_f32, 0.0_f32, 0_u64);

    for frame in 0..frames {
        let base = frame * channels;
        let left = sanitize_sample(data[base].to_sample::<f32>());
        let right = if channels == 1 {
            left
        } else {
            sanitize_sample(data[base + 1].to_sample::<f32>())
        };
        max_left = max_left.max(left.abs());
        max_right = max_right.max(right.abs());

        if producer.slots() >= 2 {
            let _ = producer.push(left);
            let _ = producer.push(right);
        } else {
            dropped += 1;
        }
    }

    update_atomic_peak(&meters.peak_left, max_left);
    update_atomic_peak(&meters.peak_right, max_right);
    if dropped > 0 {
        meters.dropped_frames.fetch_add(dropped, Ordering::Relaxed);
    }
}

/// 用无锁 `fetch_max` 更新存储正有限 `f32` 位模式的峰值槽（IEEE-754 非负有限序与 `u32` 一致）。
pub(crate) fn update_atomic_peak(slot: &AtomicU32, sample: f32) {
    if !sample.is_finite() {
        return;
    }
    let abs = sample.abs();
    if abs > 0.0 {
        slot.fetch_max(abs.to_bits(), Ordering::Relaxed);
    }
}

#[inline]
fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_independent_stereo_channels_for_f32_and_i16() {
        let left = [0.5_f32, -0.25, 2.0, f32::NAN];
        let right = [-0.5_f32, 0.75, -2.0, 0.1];
        let Ok(slice) = StereoSlice::new(&left, &right) else {
            panic!("立体声切片构造失败");
        };

        let mut out_f32 = [0.0_f32; 8];
        let written = write_interleaved_stereo(slice, &mut out_f32, 2);
        assert_eq!(written, 4);
        assert!((out_f32[0] - 0.5).abs() < 1e-6);
        assert!((out_f32[1] + 0.5).abs() < 1e-6);
        assert!((out_f32[4] - 1.0).abs() < 1e-6);
        assert!((out_f32[5] + 1.0).abs() < 1e-6);
        assert_eq!(out_f32[6], 0.0);

        let mut out_i16 = [0_i16; 8];
        write_interleaved_stereo(slice, &mut out_i16, 2);
        assert!(out_i16[0] > 16_000);
        assert!(out_i16[1] < -16_000);
    }

    #[test]
    fn handles_mono_and_multichannel_hardware_cleanly() {
        let left = [0.8_f32, -0.4];
        let right = [0.2_f32, 0.4];
        let Ok(slice) = StereoSlice::new(&left, &right) else {
            panic!("立体声切片构造失败");
        };

        let mut mono = [0.0_f32; 2];
        assert_eq!(write_interleaved_stereo(slice, &mut mono, 1), 2);
        assert!((mono[0] - 0.5).abs() < 1e-6);
        assert!(mono[1].abs() < 1e-6);

        let mut quad = [9.0_f32; 8];
        assert_eq!(write_interleaved_stereo(slice, &mut quad, 4), 2);
        assert!((quad[0] - 0.8).abs() < 1e-6);
        assert!((quad[1] - 0.2).abs() < 1e-6);
        assert_eq!(quad[2], 0.0);
        assert_eq!(quad[3], 0.0);
    }
}
