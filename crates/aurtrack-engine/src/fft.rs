//! 纯安全 2048 点 Hann 窗 Radix-2 FFT 与 24 段 ISO 对数频谱分析器。
//!
//! 全部窗函数、位反转表、旋转因子与复数工作缓冲均在构造期一次性预分配，
//! `compute_bands` 实时调用路径零堆分配、零 `unsafe`、零 panic。

use std::f64::consts::TAU;

use aurtrack_core::SampleRate;

use crate::analysis::sanitize_f32;

/// 实时频谱分析 FFT 窗口长度（必须是 2 的幂）。
pub const FFT_SIZE: usize = 2048;

/// 实时频谱仪输出的 ISO 对数频段数量。
pub const SPECTRUM_BAND_COUNT: usize = 24;

const FFT_LOG2: u32 = FFT_SIZE.trailing_zeros();
const FFT_MASK: usize = FFT_SIZE - 1;
const SPECTRUM_MIN_HZ: f64 = 28.0;
const SPECTRUM_MAX_HZ: f64 = 18_000.0;
const SPECTRUM_FLOOR_DB: f32 = -72.0;

/// 预分配 2048 点迭代 Cooley-Tukey Radix-2 FFT 引擎。
#[derive(Debug)]
pub(crate) struct SpectrumFft {
    window: Vec<f32>,
    mag_scale: f32,
    bit_rev: Vec<usize>,
    twiddles: Vec<(f32, f32)>,
    re: Vec<f32>,
    im: Vec<f32>,
    band_ranges: [(usize, usize); SPECTRUM_BAND_COUNT],
}

impl SpectrumFft {
    /// 按目标采样率预计算 Hann 窗、位反转索引、旋转因子与 24 个 ISO 对数频段 bin 区间。
    pub(crate) fn new(sample_rate: SampleRate) -> Self {
        let mut window = Vec::with_capacity(FFT_SIZE);
        let mut hann_sum = 0.0_f64;
        for idx in 0..FFT_SIZE {
            let w = 0.5 * (1.0 - (TAU * idx as f64 / FFT_SIZE as f64).cos());
            hann_sum += w;
            window.push(w as f32);
        }

        let shift = usize::BITS - FFT_LOG2;
        let bit_rev = (0..FFT_SIZE).map(|i| i.reverse_bits() >> shift).collect();
        let twiddles = (0..FFT_SIZE / 2)
            .map(|k| {
                let angle = TAU * k as f64 / FFT_SIZE as f64;
                (angle.cos() as f32, -angle.sin() as f32)
            })
            .collect();

        Self {
            window,
            mag_scale: (2.0 / hann_sum.max(1.0)) as f32,
            bit_rev,
            twiddles,
            re: vec![0.0; FFT_SIZE],
            im: vec![0.0; FFT_SIZE],
            band_ranges: build_band_ranges(sample_rate),
        }
    }

    /// 对环形立体声缓冲中按时间顺序排列的最近 `FFT_SIZE` 帧执行单声道求和、加窗 FFT 与 24 段归一化。
    ///
    /// 调用全程零堆分配；输入长度不足 `FFT_SIZE` 时返回全零频谱。
    pub(crate) fn compute_bands(
        &mut self,
        ring_l: &[f32],
        ring_r: &[f32],
        start_idx: usize,
    ) -> [f32; SPECTRUM_BAND_COUNT] {
        if ring_l.len() < FFT_SIZE || ring_r.len() < FFT_SIZE {
            return [0.0; SPECTRUM_BAND_COUNT];
        }

        for (dst_idx, &rev) in self.bit_rev.iter().enumerate() {
            let src_idx = (start_idx + rev) & FFT_MASK;
            let mono = f32::midpoint(sanitize_f32(ring_l[src_idx]), sanitize_f32(ring_r[src_idx]));
            self.re[dst_idx] = mono * self.window[rev];
            self.im[dst_idx] = 0.0;
        }

        self.run_radix2_fft();
        self.fold_iso_bands()
    }

    #[cfg(test)]
    pub(crate) const fn band_ranges(&self) -> &[(usize, usize); SPECTRUM_BAND_COUNT] {
        &self.band_ranges
    }

    fn run_radix2_fft(&mut self) {
        let mut half = 1_usize;
        while half < FFT_SIZE {
            let size = half << 1;
            let step = FFT_SIZE / size;
            let mut block = 0_usize;
            while block < FFT_SIZE {
                for j in 0..half {
                    let (wr, wi) = self.twiddles[j * step];
                    let u = block + j;
                    let v = u + half;
                    let (vr, vi) = (self.re[v], self.im[v]);
                    let (tr, ti) = (wr * vr - wi * vi, wr * vi + wi * vr);
                    let (ur, ui) = (self.re[u], self.im[u]);
                    self.re[u] = ur + tr;
                    self.im[u] = ui + ti;
                    self.re[v] = ur - tr;
                    self.im[v] = ui - ti;
                }
                block += size;
            }
            half = size;
        }
    }

    fn fold_iso_bands(&self) -> [f32; SPECTRUM_BAND_COUNT] {
        let mut bands = [0.0_f32; SPECTRUM_BAND_COUNT];
        for (slot, &(start_bin, end_bin)) in bands.iter_mut().zip(&self.band_ranges) {
            let mut peak_mag = 0.0_f32;
            for bin in start_bin..=end_bin {
                let mag = self.re[bin].hypot(self.im[bin]);
                if mag.is_finite() && mag > peak_mag {
                    peak_mag = mag;
                }
            }
            *slot = mag_to_normalized(peak_mag * self.mag_scale);
        }
        bands
    }
}

fn build_band_ranges(sample_rate: SampleRate) -> [(usize, usize); SPECTRUM_BAND_COUNT] {
    let sr = sample_rate.as_f64();
    let nyquist = 0.5 * sr;
    let f_min = SPECTRUM_MIN_HZ;
    let f_max = SPECTRUM_MAX_HZ.min(nyquist).max(f_min * 2.0);
    let ratio = (f_max / f_min).powf(1.0 / SPECTRUM_BAND_COUNT as f64);
    let df = sr / FFT_SIZE as f64;
    let max_bin = FFT_SIZE / 2;

    let mut ranges = [(1_usize, 1_usize); SPECTRUM_BAND_COUNT];
    for (band, slot) in ranges.iter_mut().enumerate() {
        let f_lo = f_min * ratio.powi(band as i32);
        let f_hi = f_min * ratio.powi((band + 1) as i32);
        let f_center = (f_lo * f_hi).sqrt();

        let center_bin = (f_center / df).round().clamp(1.0, max_bin as f64) as usize;
        let lo_bin = (f_lo / df).ceil().clamp(1.0, max_bin as f64) as usize;
        let hi_bin = (f_hi / df).floor().clamp(1.0, max_bin as f64) as usize;

        *slot = if lo_bin <= hi_bin {
            (lo_bin, hi_bin)
        } else {
            (center_bin, center_bin)
        };
    }
    ranges
}

#[inline]
fn mag_to_normalized(mag: f32) -> f32 {
    if !mag.is_finite() || mag <= 1.0e-6 {
        return 0.0;
    }
    let db = 20.0 * mag.log10();
    if !db.is_finite() || db <= SPECTRUM_FLOOR_DB {
        return 0.0;
    }
    ((db - SPECTRUM_FLOOR_DB) / -SPECTRUM_FLOOR_DB).clamp(0.0, 1.0)
}
