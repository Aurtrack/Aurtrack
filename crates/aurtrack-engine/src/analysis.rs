use std::f64::consts::{PI, SQRT_2};

use aurtrack_core::{AudioAnalysis, BandEnergy, SampleRate};

/// 静音对应的分贝/响度下限（避免输出 JSON 不兼容的 `-inf`）。
pub(crate) const SILENCE_DB: f32 = -120.0;
pub(crate) const SILENCE_DB_F64: f64 = -120.0;

/// 三频段分频点（低/中 250 Hz，中/高 4 kHz）。
const LOW_MID_CROSSOVER_HZ: f64 = 250.0;
const MID_HIGH_CROSSOVER_HZ: f64 = 4_000.0;

/// ITU-R BS.1770-4 绝对门控阈值与相对门控偏移（LUFS / LU）。
pub(crate) const LUFS_ABSOLUTE_GATE: f64 = -70.0;
pub(crate) const LUFS_RELATIVE_OFFSET: f64 = 10.0;
pub(crate) const LUFS_OFFSET_DB: f64 = -0.691;

/// Direct Form II Transposed 双精度双二阶滤波器，用于分析期高精度 K-加权与 LR4 分频。
#[derive(Debug, Clone, Copy)]
struct BiquadF64 {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl BiquadF64 {
    const fn new(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    /// ITU-R BS.1770-4 Stage 1：高频搁架预滤波（适应任意采样率的双线性变换）。
    fn k_weight_pre_filter(sample_rate: f64) -> Self {
        const DB: f64 = 3.999_843_853_973_347;
        const F0: f64 = 1_681.974_450_955_533;
        const Q: f64 = 0.707_175_236_955_419_6;

        let f_safe = F0.min(0.45 * sample_rate);
        let k = (PI * f_safe / sample_rate).tan();
        let vh = 10.0_f64.powf(DB / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / Q + k * k;
        Self::new(
            (vh + vb * k / Q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / Q + k * k) / a0,
            2.0 * (k * k - 1.0) / a0,
            (1.0 - k / Q + k * k) / a0,
        )
    }

    /// ITU-R BS.1770-4 Stage 2：RLB 二阶高通滤波器。
    fn k_weight_highpass(sample_rate: f64) -> Self {
        const F0: f64 = 38.135_470_876_024_44;
        const Q: f64 = 0.500_327_037_323_877_3;

        let f_safe = F0.min(0.45 * sample_rate);
        let k = (PI * f_safe / sample_rate).tan();
        let a0 = 1.0 + k / Q + k * k;
        Self::new(
            1.0 / a0,
            -2.0 / a0,
            1.0 / a0,
            2.0 * (k * k - 1.0) / a0,
            (1.0 - k / Q + k * k) / a0,
        )
    }

    /// 二阶 Butterworth 低通滤波器（两级级联即 4 阶 Linkwitz-Riley）。
    fn butterworth_lowpass(sample_rate: f64, cutoff_hz: f64) -> Self {
        let f_safe = cutoff_hz.clamp(1.0, 0.45 * sample_rate);
        let k = (PI * f_safe / sample_rate).tan();
        let norm = 1.0 / (1.0 + SQRT_2 * k + k * k);
        let b0 = k * k * norm;
        Self::new(
            b0,
            2.0 * b0,
            b0,
            2.0 * (k * k - 1.0) * norm,
            (1.0 - SQRT_2 * k + k * k) * norm,
        )
    }

    /// 二阶 Butterworth 高通滤波器（两级级联即 4 阶 Linkwitz-Riley）。
    fn butterworth_highpass(sample_rate: f64, cutoff_hz: f64) -> Self {
        let f_safe = cutoff_hz.clamp(1.0, 0.45 * sample_rate);
        let k = (PI * f_safe / sample_rate).tan();
        let norm = 1.0 / (1.0 + SQRT_2 * k + k * k);
        Self::new(
            norm,
            -2.0 * norm,
            norm,
            2.0 * (k * k - 1.0) * norm,
            (1.0 - SQRT_2 * k + k * k) * norm,
        )
    }
}

/// 单声道 K-加权双级滤波器。
#[derive(Debug, Clone, Copy)]
pub(crate) struct KWeightChannel {
    pre: BiquadF64,
    hp: BiquadF64,
}

impl KWeightChannel {
    pub(crate) fn new(sample_rate: f64) -> Self {
        Self {
            pre: BiquadF64::k_weight_pre_filter(sample_rate),
            hp: BiquadF64::k_weight_highpass(sample_rate),
        }
    }

    #[inline]
    pub(crate) fn process(&mut self, x: f64) -> f64 {
        let stage1 = self.pre.process(x);
        self.hp.process(stage1)
    }
}

/// 单声道 4 阶 Linkwitz-Riley 三频段分频器（低 `< 250 Hz`、中 `250..4000 Hz`、高 `>= 4000 Hz`）。
#[derive(Clone, Copy)]
struct ThreeBandSplitter {
    low_lp1: BiquadF64,
    low_lp2: BiquadF64,
    low_hp1: BiquadF64,
    low_hp2: BiquadF64,
    high_lp1: BiquadF64,
    high_lp2: BiquadF64,
    high_hp1: BiquadF64,
    high_hp2: BiquadF64,
    has_high_band: bool,
}

impl ThreeBandSplitter {
    fn new(sample_rate: f64) -> Self {
        let has_high_band = MID_HIGH_CROSSOVER_HZ < 0.49 * sample_rate;
        let high_fc = MID_HIGH_CROSSOVER_HZ.min(0.45 * sample_rate);
        Self {
            low_lp1: BiquadF64::butterworth_lowpass(sample_rate, LOW_MID_CROSSOVER_HZ),
            low_lp2: BiquadF64::butterworth_lowpass(sample_rate, LOW_MID_CROSSOVER_HZ),
            low_hp1: BiquadF64::butterworth_highpass(sample_rate, LOW_MID_CROSSOVER_HZ),
            low_hp2: BiquadF64::butterworth_highpass(sample_rate, LOW_MID_CROSSOVER_HZ),
            high_lp1: BiquadF64::butterworth_lowpass(sample_rate, high_fc),
            high_lp2: BiquadF64::butterworth_lowpass(sample_rate, high_fc),
            high_hp1: BiquadF64::butterworth_highpass(sample_rate, high_fc),
            high_hp2: BiquadF64::butterworth_highpass(sample_rate, high_fc),
            has_high_band,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> (f64, f64, f64) {
        let low = self.low_lp2.process(self.low_lp1.process(x));
        let mid_high = self.low_hp2.process(self.low_hp1.process(x));
        if !self.has_high_band {
            return (low, mid_high, 0.0);
        }
        let mid = self.high_lp2.process(self.high_lp1.process(mid_high));
        let high = self.high_hp2.process(self.high_hp1.process(mid_high));
        (low, mid, high)
    }
}

/// 对立体声音频执行客观体检：计算峰值、峰值 dBFS、RMS、ITU-R BS.1770 K-加权集成响度与三频段能量占比。
pub fn analyze_audio(sample_rate: SampleRate, left: &[f32], right: &[f32]) -> AudioAnalysis {
    let frames = left.len().min(right.len());
    let mut analysis = AudioAnalysis::default();
    analysis.frames = frames as u64;
    analysis.sample_rate = sample_rate.as_u32();

    if frames == 0 {
        analysis.peak_db = SILENCE_DB;
        analysis.integrated_lufs = SILENCE_DB;
        analysis.bands = BandEnergy::new(0.0, 0.0, 0.0);
        return analysis;
    }

    let sr = sample_rate.as_f64();
    let hop_len = ((0.1 * sr).round() as usize).max(1);
    let mut hop_sum_sq = Vec::with_capacity(frames / hop_len + 1);
    let mut current_hop_sum = 0.0_f64;
    let mut current_hop_count = 0_usize;

    let mut peak_l = 0.0_f32;
    let mut peak_r = 0.0_f32;
    let mut sum_sq_l = 0.0_f64;
    let mut sum_sq_r = 0.0_f64;
    let mut total_k_sq = 0.0_f64;
    let mut energy_low = 0.0_f64;
    let mut energy_mid = 0.0_f64;
    let mut energy_high = 0.0_f64;

    let mut kw_l = KWeightChannel::new(sr);
    let mut kw_r = KWeightChannel::new(sr);
    let mut split_l = ThreeBandSplitter::new(sr);
    let mut split_r = ThreeBandSplitter::new(sr);

    for idx in 0..frames {
        let sl = sanitize_f32(left[idx]);
        let sr_sample = sanitize_f32(right[idx]);
        peak_l = peak_l.max(sl.abs());
        peak_r = peak_r.max(sr_sample.abs());

        let fl = f64::from(sl);
        let fr = f64::from(sr_sample);
        sum_sq_l += fl * fl;
        sum_sq_r += fr * fr;

        let yl = kw_l.process(fl);
        let yr = kw_r.process(fr);
        let k_energy = yl * yl + yr * yr;
        total_k_sq += k_energy;
        current_hop_sum += k_energy;
        current_hop_count += 1;
        if current_hop_count == hop_len {
            hop_sum_sq.push(current_hop_sum);
            current_hop_sum = 0.0;
            current_hop_count = 0;
        }

        let (lo_l, mid_l, hi_l) = split_l.process(fl);
        let (lo_r, mid_r, hi_r) = split_r.process(fr);
        energy_low += lo_l * lo_l + lo_r * lo_r;
        energy_mid += mid_l * mid_l + mid_r * mid_r;
        energy_high += hi_l * hi_l + hi_r * hi_r;
    }

    let frames_f64 = frames as f64;
    let max_peak = peak_l.max(peak_r);
    analysis.peak_left = peak_l;
    analysis.peak_right = peak_r;
    analysis.peak_db = linear_to_dbfs(max_peak);
    analysis.rms_left = (sum_sq_l / frames_f64).sqrt() as f32;
    analysis.rms_right = (sum_sq_r / frames_f64).sqrt() as f32;
    analysis.integrated_lufs = compute_gated_lufs(&hop_sum_sq, hop_len, total_k_sq, frames_f64);
    analysis.bands = normalize_band_energy(energy_low, energy_mid, energy_high);
    analysis
}

/// 按 ITU-R BS.1770-4 400 ms 窗口（75% 重叠）执行绝对门控与相对门控集成响度计算。
fn compute_gated_lufs(
    hop_sum_sq: &[f64],
    hop_len: usize,
    total_k_sq: f64,
    total_frames: f64,
) -> f32 {
    // 音频短于单个 400 ms 门控块时，退化为整段非门控 K-加权响度以保持短片段体检可用。
    if hop_sum_sq.len() < 4 {
        let mean_sq = total_k_sq / total_frames.max(1.0);
        return energy_to_lufs(mean_sq) as f32;
    }

    let block_frames = (hop_len * 4) as f64;
    let block_count = hop_sum_sq.len() - 3;
    let mut abs_passed = Vec::with_capacity(block_count);
    let mut abs_sum = 0.0_f64;

    for start in 0..block_count {
        let block_energy = (hop_sum_sq[start]
            + hop_sum_sq[start + 1]
            + hop_sum_sq[start + 2]
            + hop_sum_sq[start + 3])
            / block_frames;
        let block_lufs = energy_to_lufs(block_energy);
        if block_lufs > LUFS_ABSOLUTE_GATE {
            abs_passed.push((block_energy, block_lufs));
            abs_sum += block_energy;
        }
    }

    if abs_passed.is_empty() {
        return SILENCE_DB;
    }

    let abs_mean = abs_sum / abs_passed.len() as f64;
    let relative_gate = energy_to_lufs(abs_mean) - LUFS_RELATIVE_OFFSET;

    let mut rel_sum = 0.0_f64;
    let mut rel_count = 0_usize;
    for &(block_energy, block_lufs) in &abs_passed {
        if block_lufs > relative_gate {
            rel_sum += block_energy;
            rel_count += 1;
        }
    }

    if rel_count == 0 {
        return SILENCE_DB;
    }
    energy_to_lufs(rel_sum / rel_count as f64) as f32
}

fn normalize_band_energy(low: f64, mid: f64, high: f64) -> BandEnergy {
    let total = low + mid + high;
    if !total.is_finite() || total <= 1.0e-20 {
        return BandEnergy::new(0.0, 0.0, 0.0);
    }
    BandEnergy::new(
        (low / total) as f32,
        (mid / total) as f32,
        (high / total) as f32,
    )
}

#[inline]
fn linear_to_dbfs(peak: f32) -> f32 {
    if !peak.is_finite() || peak <= 1.0e-6 {
        SILENCE_DB
    } else {
        (20.0 * peak.log10()).max(SILENCE_DB)
    }
}

#[inline]
pub(crate) fn energy_to_lufs(mean_square: f64) -> f64 {
    if !mean_square.is_finite() || mean_square <= 1.0e-12 {
        SILENCE_DB_F64
    } else {
        (LUFS_OFFSET_DB + 10.0 * mean_square.log10()).max(SILENCE_DB_F64)
    }
}

#[inline]
pub(crate) fn sanitize_f32(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}
