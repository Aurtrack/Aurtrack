use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{CoreError, Gain, Pan};

/// 引擎内部默认音频处理块大小（帧）。
pub const DEFAULT_BLOCK_SIZE: usize = 64;

/// 内部统一立体声通道数。
pub const STEREO_CHANNELS: usize = 2;

/// 只读立体声音频块切片视图，用于零分配回调传递。
#[derive(Debug, Clone, Copy)]
pub struct StereoSlice<'a> {
    left: &'a [f32],
    right: &'a [f32],
}

impl<'a> StereoSlice<'a> {
    pub fn new(left: &'a [f32], right: &'a [f32]) -> Result<Self, CoreError> {
        if left.len() != right.len() {
            return Err(CoreError::ChannelLengthMismatch {
                left: left.len(),
                right: right.len(),
            });
        }
        Ok(Self { left, right })
    }

    pub const fn left(&self) -> &'a [f32] {
        self.left
    }

    pub const fn right(&self) -> &'a [f32] {
        self.right
    }

    pub const fn frames(&self) -> usize {
        self.left.len()
    }
}

/// 可写立体声音频块切片视图，用于零分配就地处理。
#[derive(Debug)]
pub struct StereoSliceMut<'a> {
    left: &'a mut [f32],
    right: &'a mut [f32],
}

impl<'a> StereoSliceMut<'a> {
    pub fn new(left: &'a mut [f32], right: &'a mut [f32]) -> Result<Self, CoreError> {
        if left.len() != right.len() {
            return Err(CoreError::ChannelLengthMismatch {
                left: left.len(),
                right: right.len(),
            });
        }
        Ok(Self { left, right })
    }

    pub fn left(&self) -> &[f32] {
        self.left
    }

    pub fn right(&self) -> &[f32] {
        self.right
    }

    pub fn left_mut(&mut self) -> &mut [f32] {
        self.left
    }

    pub fn right_mut(&mut self) -> &mut [f32] {
        self.right
    }

    pub fn channels_mut(&mut self) -> (&mut [f32], &mut [f32]) {
        (self.left, self.right)
    }

    pub const fn frames(&self) -> usize {
        self.left.len()
    }

    pub fn clear(&mut self) {
        self.left.fill(0.0);
        self.right.fill(0.0);
    }

    pub fn copy_from(&mut self, source: StereoSlice<'_>) {
        let len = self.frames().min(source.frames());
        self.left[..len].copy_from_slice(&source.left[..len]);
        self.right[..len].copy_from_slice(&source.right[..len]);
    }
}

/// 预分配的立体声音频块容器，音频线程内仅读写不扩容。
#[derive(Debug, Clone)]
pub struct StereoBlock {
    left: Vec<f32>,
    right: Vec<f32>,
    frames: usize,
}

impl StereoBlock {
    pub fn with_capacity(max_frames: usize) -> Self {
        Self {
            left: vec![0.0; max_frames],
            right: vec![0.0; max_frames],
            frames: max_frames,
        }
    }

    pub fn capacity(&self) -> usize {
        self.left.len()
    }

    pub const fn frames(&self) -> usize {
        self.frames
    }

    pub fn set_frames(&mut self, frames: usize) -> Result<(), CoreError> {
        if frames > self.capacity() {
            return Err(CoreError::BlockSizeExceeded {
                actual: frames,
                max: self.capacity(),
            });
        }
        self.frames = frames;
        Ok(())
    }

    pub fn clear(&mut self) {
        self.left[..self.frames].fill(0.0);
        self.right[..self.frames].fill(0.0);
    }

    pub fn as_slice(&self) -> StereoSlice<'_> {
        StereoSlice {
            left: &self.left[..self.frames],
            right: &self.right[..self.frames],
        }
    }

    pub fn as_slice_mut(&mut self) -> StereoSliceMut<'_> {
        StereoSliceMut {
            left: &mut self.left[..self.frames],
            right: &mut self.right[..self.frames],
        }
    }

    pub fn left(&self) -> &[f32] {
        &self.left[..self.frames]
    }

    pub fn right(&self) -> &[f32] {
        &self.right[..self.frames]
    }

    pub fn left_mut(&mut self) -> &mut [f32] {
        &mut self.left[..self.frames]
    }

    pub fn right_mut(&mut self) -> &mut [f32] {
        &mut self.right[..self.frames]
    }

    /// 按声像与增益将源立体声块叠加到当前块。
    pub fn mix_from(&mut self, source: StereoSlice<'_>, gain: Gain, pan: Pan) {
        let len = self.frames.min(source.frames());
        let (pan_l, pan_r) = pan.stereo_gains();
        // 居中时等功率增益为 0.7071，乘 sqrt(2) 使居中保持 0 dB 单位增益。
        let scale_l = gain.linear() * pan_l * std::f32::consts::SQRT_2;
        let scale_r = gain.linear() * pan_r * std::f32::consts::SQRT_2;
        for index in 0..len {
            self.left[index] += source.left[index] * scale_l;
            self.right[index] += source.right[index] * scale_r;
        }
    }

    pub fn peak(&self) -> (f32, f32) {
        let peak_l = self
            .left()
            .iter()
            .fold(0.0_f32, |acc, &sample| acc.max(sample.abs()));
        let peak_r = self
            .right()
            .iter()
            .fold(0.0_f32, |acc, &sample| acc.max(sample.abs()));
        (peak_l, peak_r)
    }
}

/// 三频段能量摘要（用于 AI 音频体检与自动化验证）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BandEnergy {
    /// 低频（< 250 Hz）能量占比（0..=1）。
    pub low: f32,
    /// 中频（250 Hz..4 kHz）能量占比（0..=1）。
    pub mid: f32,
    /// 高频（>= 4 kHz）能量占比（0..=1）。
    pub high: f32,
}

impl BandEnergy {
    pub const fn new(low: f32, mid: f32, high: f32) -> Self {
        Self { low, mid, high }
    }
}

/// 客观音频分析摘要（替代原始音频倾倒，节省 AI token 并可量化验证）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioAnalysis {
    pub frames: u64,
    pub sample_rate: u32,
    pub peak_left: f32,
    pub peak_right: f32,
    pub peak_db: f32,
    pub rms_left: f32,
    pub rms_right: f32,
    pub integrated_lufs: f32,
    pub bands: BandEnergy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_mix_at_center_keeps_unity_gain() {
        let mut src = StereoBlock::with_capacity(4);
        src.left_mut().fill(0.5);
        src.right_mut().fill(0.25);

        let mut dst = StereoBlock::with_capacity(4);
        dst.mix_from(src.as_slice(), Gain::UNITY, Pan::CENTER);

        assert!((dst.left()[0] - 0.5).abs() < 1e-5);
        assert!((dst.right()[0] - 0.25).abs() < 1e-5);
    }
}
