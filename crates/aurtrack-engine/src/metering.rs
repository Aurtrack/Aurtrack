//! 实时主输出计量分析器：ITU-R BS.1770-4 Momentary/Short-Term/Integrated LUFS、
//! 立体声相位相关性（-1..+1）与 24 段 ISO 平滑频谱仪。
//!
//! 本模块运行在控制 / UI 线程，通过无锁 SPSC 环缓冲异步消费音频线程推送的主输出样本，
//! 不对音频实时回调增加任何堆分配、锁争用或 FFT 计算开销。

use std::fmt;

use aurtrack_core::SampleRate;

use crate::analysis::{
    KWeightChannel, LUFS_ABSOLUTE_GATE, LUFS_OFFSET_DB, LUFS_RELATIVE_OFFSET, SILENCE_DB,
    energy_to_lufs, sanitize_f32,
};
use crate::fft::{FFT_SIZE, SPECTRUM_BAND_COUNT, SpectrumFft};

const FFT_MASK: usize = FFT_SIZE - 1;
const MOMENTARY_BLOCKS: usize = 4;
const SHORT_TERM_BLOCKS: usize = 30;

/// 积分响度门控历史块上限（100 ms / 块，36_000 块 = 1 小时滑动窗口，严格有界内存）。
const MAX_INTEGRATED_BLOCKS: usize = 36_000;

/// 频谱条平滑释放衰减系数与静音吸附阈值（归零后可消除 IPC 噪声更新）。
const SPECTRUM_RELEASE_DECAY: f32 = 0.86;
const SPECTRUM_SNAP_ZERO_EPS: f32 = 0.002;

/// 相位相关度静音能量下限。
const CORRELATION_ENERGY_EPS: f64 = 1.0e-10;

/// 控制线程实时导出的主输出响度、相位与 24 段频谱快照。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveMeterSnapshot {
    pub momentary_lufs: f32,
    pub short_term_lufs: f32,
    pub integrated_lufs: f32,
    pub stereo_correlation: f32,
    pub spectrum_bands: [f32; SPECTRUM_BAND_COUNT],
}

impl LiveMeterSnapshot {
    /// 构造全静音默认快照（LUFS = `-120.0`，相关性 = `0.0`，频谱全零）。
    pub const fn silent() -> Self {
        Self {
            momentary_lufs: SILENCE_DB,
            short_term_lufs: SILENCE_DB,
            integrated_lufs: SILENCE_DB,
            stereo_correlation: 0.0,
            spectrum_bands: [0.0; SPECTRUM_BAND_COUNT],
        }
    }
}

impl Default for LiveMeterSnapshot {
    fn default() -> Self {
        Self::silent()
    }
}

/// 增量式实时主输出计量分析器（复用 `analysis::KWeightChannel` 与 `fft::SpectrumFft`）。
pub struct RealtimeMeterAnalyzer {
    sample_rate: SampleRate,
    hop_frames: usize,
    k_left: KWeightChannel,
    k_right: KWeightChannel,
    hop_energy_sum: f64,
    hop_sample_count: usize,
    hop_ring: [f64; SHORT_TERM_BLOCKS],
    hop_ring_write: usize,
    hop_ring_count: usize,
    integrated_blocks: Vec<f64>,
    integrated_write_idx: usize,
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    ring_write_idx: usize,
    ring_filled: usize,
    fft: SpectrumFft,
    latest: LiveMeterSnapshot,
}

impl fmt::Debug for RealtimeMeterAnalyzer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RealtimeMeterAnalyzer")
            .field("sample_rate", &self.sample_rate)
            .field("hop_frames", &self.hop_frames)
            .field("hop_ring_count", &self.hop_ring_count)
            .field("integrated_block_count", &self.integrated_blocks.len())
            .field("latest", &self.latest)
            .finish_non_exhaustive()
    }
}

impl RealtimeMeterAnalyzer {
    /// 按目标采样率初始化 BS.1770 K-加权滤波器、响度滑窗与 2048 点 FFT 引擎。
    pub fn new(sample_rate: SampleRate) -> Self {
        let sr = sample_rate.as_f64();
        let hop_frames = ((sr * 0.1).round() as usize).max(1);
        Self {
            sample_rate,
            hop_frames,
            k_left: KWeightChannel::new(sr),
            k_right: KWeightChannel::new(sr),
            hop_energy_sum: 0.0,
            hop_sample_count: 0,
            hop_ring: [0.0; SHORT_TERM_BLOCKS],
            hop_ring_write: 0,
            hop_ring_count: 0,
            integrated_blocks: Vec::new(),
            integrated_write_idx: 0,
            ring_l: vec![0.0; FFT_SIZE],
            ring_r: vec![0.0; FFT_SIZE],
            ring_write_idx: 0,
            ring_filled: 0,
            fft: SpectrumFft::new(sample_rate),
            latest: LiveMeterSnapshot::silent(),
        }
    }

    /// 返回当前分析器绑定的采样率。
    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    /// 送入单帧立体声样本，实时推进 K-加权 100 ms 子块累计与 2048 帧滑窗缓冲。
    #[inline]
    pub fn push_sample(&mut self, left: f32, right: f32) {
        let sl = sanitize_f32(left);
        let sr = sanitize_f32(right);

        let yl = self.k_left.process(f64::from(sl));
        let yr = self.k_right.process(f64::from(sr));
        self.hop_energy_sum += yl * yl + yr * yr;
        self.hop_sample_count += 1;

        if self.hop_sample_count >= self.hop_frames {
            let hop_mean_energy = self.hop_energy_sum / self.hop_sample_count as f64;
            self.hop_energy_sum = 0.0;
            self.hop_sample_count = 0;
            self.commit_hop_block(hop_mean_energy);
        }

        self.ring_l[self.ring_write_idx] = sl;
        self.ring_r[self.ring_write_idx] = sr;
        self.ring_write_idx = (self.ring_write_idx + 1) & FFT_MASK;
        if self.ring_filled < FFT_SIZE {
            self.ring_filled += 1;
        }
    }

    /// 批量送入一段立体声样本切片（取左右声道较短长度）。
    pub fn push_block(&mut self, left: &[f32], right: &[f32]) {
        let frames = left.len().min(right.len());
        for idx in 0..frames {
            self.push_sample(left[idx], right[idx]);
        }
    }

    /// 根据本轮是否收到新样本更新相位相关性与频谱平滑状态，并返回最新计量快照。
    pub fn update_and_snapshot(&mut self, received_new_samples: bool) -> LiveMeterSnapshot {
        if received_new_samples {
            self.latest.stereo_correlation = self.compute_stereo_correlation();
            let start_idx = if self.ring_filled < FFT_SIZE {
                0
            } else {
                self.ring_write_idx
            };
            let raw_bands = self
                .fft
                .compute_bands(&self.ring_l, &self.ring_r, start_idx);
            for (smoothed, raw) in self.latest.spectrum_bands.iter_mut().zip(raw_bands) {
                *smoothed = snap_spectrum(raw.max(*smoothed * SPECTRUM_RELEASE_DECAY));
            }
        } else {
            for band in &mut self.latest.spectrum_bands {
                *band = snap_spectrum(*band * SPECTRUM_RELEASE_DECAY);
            }
        }
        self.latest
    }

    /// 读取当前缓存快照（不额外推进平滑衰减）。
    pub const fn snapshot(&self) -> LiveMeterSnapshot {
        self.latest
    }

    /// 清空全部响度积分/短时/瞬时状态、滤波器记忆与频谱保持值。
    pub fn reset(&mut self) {
        let sr = self.sample_rate.as_f64();
        self.k_left = KWeightChannel::new(sr);
        self.k_right = KWeightChannel::new(sr);
        self.hop_energy_sum = 0.0;
        self.hop_sample_count = 0;
        self.hop_ring.fill(0.0);
        self.hop_ring_write = 0;
        self.hop_ring_count = 0;
        self.integrated_blocks.clear();
        self.integrated_write_idx = 0;
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        self.ring_write_idx = 0;
        self.ring_filled = 0;
        self.latest = LiveMeterSnapshot::silent();
    }

    fn commit_hop_block(&mut self, hop_mean_energy: f64) {
        self.hop_ring[self.hop_ring_write] = hop_mean_energy;
        self.hop_ring_write = (self.hop_ring_write + 1) % SHORT_TERM_BLOCKS;
        if self.hop_ring_count < SHORT_TERM_BLOCKS {
            self.hop_ring_count += 1;
        }

        let momentary_energy = self.average_recent_blocks(MOMENTARY_BLOCKS);
        let short_term_energy = self.average_recent_blocks(SHORT_TERM_BLOCKS);
        self.latest.momentary_lufs = energy_to_lufs(momentary_energy) as f32;
        self.latest.short_term_lufs = energy_to_lufs(short_term_energy) as f32;

        if self.hop_ring_count >= MOMENTARY_BLOCKS
            && energy_to_lufs(momentary_energy) >= LUFS_ABSOLUTE_GATE
        {
            self.push_integrated_block(momentary_energy);
            self.latest.integrated_lufs = self.recompute_integrated_lufs();
        }
    }

    fn average_recent_blocks(&self, window: usize) -> f64 {
        let count = self.hop_ring_count.min(window);
        if count == 0 {
            return 0.0;
        }
        let mut sum = 0.0_f64;
        for offset in 1..=count {
            let idx = (self.hop_ring_write + SHORT_TERM_BLOCKS - offset) % SHORT_TERM_BLOCKS;
            sum += self.hop_ring[idx];
        }
        sum / count as f64
    }

    fn push_integrated_block(&mut self, block_energy: f64) {
        if self.integrated_blocks.len() < MAX_INTEGRATED_BLOCKS {
            self.integrated_blocks.push(block_energy);
        } else {
            self.integrated_blocks[self.integrated_write_idx] = block_energy;
            self.integrated_write_idx = (self.integrated_write_idx + 1) % MAX_INTEGRATED_BLOCKS;
        }
    }

    fn recompute_integrated_lufs(&self) -> f32 {
        if self.integrated_blocks.is_empty() {
            return SILENCE_DB;
        }
        let abs_sum: f64 = self.integrated_blocks.iter().copied().sum();
        let ungated_mean = abs_sum / self.integrated_blocks.len() as f64;
        let ungated_lufs = energy_to_lufs(ungated_mean);
        let relative_threshold_lufs = ungated_lufs - LUFS_RELATIVE_OFFSET;
        let relative_energy_threshold =
            10.0_f64.powf((relative_threshold_lufs - LUFS_OFFSET_DB) / 10.0);

        let mut rel_sum = 0.0_f64;
        let mut rel_count = 0_usize;
        for &energy in &self.integrated_blocks {
            if energy >= relative_energy_threshold {
                rel_sum += energy;
                rel_count += 1;
            }
        }
        if rel_count == 0 {
            return SILENCE_DB;
        }
        energy_to_lufs(rel_sum / rel_count as f64) as f32
    }

    fn compute_stereo_correlation(&self) -> f32 {
        if self.ring_filled == 0 {
            return 0.0;
        }
        let mut dot_lr = 0.0_f64;
        let mut dot_ll = 0.0_f64;
        let mut dot_rr = 0.0_f64;
        for idx in 0..self.ring_filled {
            let l = f64::from(self.ring_l[idx]);
            let r = f64::from(self.ring_r[idx]);
            dot_lr += l * r;
            dot_ll += l * l;
            dot_rr += r * r;
        }
        let denom = (dot_ll * dot_rr).sqrt();
        if !denom.is_finite() || denom < CORRELATION_ENERGY_EPS {
            0.0
        } else {
            (dot_lr / denom).clamp(-1.0, 1.0) as f32
        }
    }
}

#[inline]
fn snap_spectrum(val: f32) -> f32 {
    if !val.is_finite() || val < SPECTRUM_SNAP_ZERO_EPS {
        0.0
    } else {
        val.min(1.0)
    }
}
