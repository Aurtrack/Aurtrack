use std::f64::consts::TAU;

use aurtrack_core::{DEFAULT_BLOCK_SIZE, safe_clamp_f32, safe_clamp_f64};

use crate::SampleData;
use crate::ir::{BiquadMode, OscKind};
use crate::math::{flush_denormal_f32, flush_denormal_f64, sanitize_f32};
use crate::state::{
    AdsrStage, AdsrState, BiquadState, DelayState, OscNoiseState, OscToneState, SamplerState,
};

/// 单通道只读块视图（含标量复用标志）。
#[derive(Clone, Copy)]
pub(super) struct MonoIn<'a> {
    pub(super) buf: &'a [f32; DEFAULT_BLOCK_SIZE],
    pub(super) scalar: bool,
}

impl MonoIn<'_> {
    #[inline]
    pub(super) const fn mask(self) -> usize {
        if self.scalar { 0 } else { usize::MAX }
    }

    #[inline]
    pub(super) const fn sample(self, index: usize) -> f32 {
        self.buf[index & self.mask()]
    }
}

/// 立体声只读块视图（含标量复用标志）。
#[derive(Clone, Copy)]
pub(super) struct StereoIn<'a> {
    pub(super) left: &'a [f32; DEFAULT_BLOCK_SIZE],
    pub(super) right: &'a [f32; DEFAULT_BLOCK_SIZE],
    pub(super) scalar: bool,
}

impl StereoIn<'_> {
    #[inline]
    pub(super) const fn mask(self) -> usize {
        if self.scalar { 0 } else { usize::MAX }
    }
}

/// 正弦与 PolyBLEP 抗混叠锯齿波振荡器块求值。
pub(super) fn eval_osc_tone(
    kind: OscKind,
    freq_in: MonoIn<'_>,
    phase_in: MonoIn<'_>,
    out: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut OscToneState,
) {
    let max_freq = 0.49 * sample_rate;
    let inv_sr = 1.0 / sample_rate;
    let mut phase = state.phase;

    for (i, dst) in out.iter_mut().enumerate().take(frames) {
        let freq = safe_clamp_f64(f64::from(freq_in.sample(i)), 0.0, max_freq);
        let phase_offset = safe_clamp_f64(f64::from(phase_in.sample(i)), -1.0, 1.0);
        let dt = freq * inv_sr;
        let p = (phase + phase_offset).rem_euclid(1.0);
        let sample = match kind {
            OscKind::Sine => (p * TAU).sin() as f32,
            OscKind::Saw => (2.0 * p - 1.0 - poly_blep(p, dt)) as f32,
        };
        *dst = sanitize_f32(sample);
        phase = (phase + dt).rem_euclid(1.0);
    }
    state.phase = phase;
}

#[inline]
fn poly_blep(t: f64, dt: f64) -> f64 {
    if dt <= 0.0 {
        return 0.0;
    }
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// 确定性白噪声块求值（xorshift64* + SplitMix64 种子混合）。
pub(super) fn eval_osc_noise(
    seed_in: MonoIn<'_>,
    state_slot: u32,
    out: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    state: &mut OscNoiseState,
) {
    for (i, dst) in out.iter_mut().enumerate().take(frames) {
        let seed_int = sanitize_f32(seed_in.sample(i)).round() as i64;
        if !state.initialized || state.last_seed != seed_int {
            let mixed = mix_seed(seed_int as u64, u64::from(state_slot));
            state.rng_state = if mixed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                mixed
            };
            state.last_seed = seed_int;
            state.initialized = true;
        }
        *dst = next_noise_sample(&mut state.rng_state);
    }
}

#[inline]
fn mix_seed(seed: u64, slot: u64) -> u64 {
    let mut z = seed
        .wrapping_add(slot.wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(0xD1B5_4A32_D192_ED03);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn next_noise_sample(rng: &mut u64) -> f32 {
    let mut x = *rng;
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *rng = x;
    let mixed = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    let unit = ((mixed >> 40) as f32) * (1.0 / 16_777_216.0);
    unit * 2.0 - 1.0
}

/// ADSR 包络输入打包结构，控制函数参数数量。
pub(super) struct AdsrInputs<'a> {
    pub(super) gate: MonoIn<'a>,
    pub(super) attack: MonoIn<'a>,
    pub(super) decay: MonoIn<'a>,
    pub(super) sustain: MonoIn<'a>,
    pub(super) release: MonoIn<'a>,
}

/// ADSR 包络块求值：Attack 线性爬升，Decay / Release 指数衰减并在 -80 dB 归零标记 `Finished`。
pub(super) fn eval_env_adsr(
    inputs: &AdsrInputs<'_>,
    out: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut AdsrState,
) {
    for (i, dst) in out.iter_mut().enumerate().take(frames) {
        let gate_high = inputs.gate.sample(i) > 0.5;
        if gate_high && !state.prev_gate {
            state.stage = AdsrStage::Attack;
        } else if !gate_high
            && state.prev_gate
            && !matches!(state.stage, AdsrStage::Idle | AdsrStage::Finished)
        {
            state.stage = AdsrStage::Release;
        }
        state.prev_gate = gate_high;

        match state.stage {
            AdsrStage::Idle | AdsrStage::Finished => {
                state.level = 0.0;
            },
            AdsrStage::Attack => {
                let atk = safe_clamp_f64(f64::from(inputs.attack.sample(i)), 0.0005, 60.0);
                let step = (1.0 / (atk * sample_rate)) as f32;
                state.level += step;
                if state.level >= 1.0 {
                    state.level = 1.0;
                    state.stage = AdsrStage::Decay;
                }
            },
            AdsrStage::Decay => {
                let dec = safe_clamp_f64(f64::from(inputs.decay.sample(i)), 0.0005, 60.0);
                let sus = safe_clamp_f32(inputs.sustain.sample(i), 0.0, 1.0);
                let coeff = (-6.907_755_279 / (dec * sample_rate)).exp() as f32;
                state.level = sus + (state.level - sus) * coeff;
                if (state.level - sus).abs() <= 1.0e-4 {
                    state.level = sus;
                    state.stage = AdsrStage::Sustain;
                }
            },
            AdsrStage::Sustain => {
                state.level = safe_clamp_f32(inputs.sustain.sample(i), 0.0, 1.0);
            },
            AdsrStage::Release => {
                let rel = safe_clamp_f64(f64::from(inputs.release.sample(i)), 0.0005, 60.0);
                // 80 dB 衰减常数：确保在 `release` 秒内电平低于 1e-4 并确定性归零释放声部。
                let coeff = (-9.210_340_372 / (rel * sample_rate)).exp() as f32;
                state.level *= coeff;
                if state.level <= 1.0e-4 {
                    state.level = 0.0;
                    state.stage = AdsrStage::Finished;
                }
            },
        }
        *dst = sanitize_f32(state.level);
    }
}

/// 二阶滤波器输入打包结构，控制函数参数数量。
pub(super) struct BiquadInputs<'a> {
    pub(super) audio: MonoIn<'a>,
    pub(super) cutoff: MonoIn<'a>,
    pub(super) q: MonoIn<'a>,
}

/// 二阶 RBJ 低通/高通滤波器（Direct Form II Transposed，双精度状态与安全频率钳制）。
pub(super) fn eval_biquad(
    mode: BiquadMode,
    inputs: &BiquadInputs<'_>,
    out: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut BiquadState,
) {
    let max_cutoff = 0.45 * sample_rate;
    let mut z1 = state.z1;
    let mut z2 = state.z2;

    for (i, dst) in out.iter_mut().enumerate().take(frames) {
        let cutoff_raw = safe_clamp_f64(f64::from(inputs.cutoff.sample(i)), 10.0, max_cutoff);
        let q_raw = safe_clamp_f64(f64::from(inputs.q.sample(i)), 0.1, 20.0);
        let cutoff_f32 = cutoff_raw as f32;
        let q_f32 = q_raw as f32;

        if !state.initialized
            || (cutoff_f32 - state.last_cutoff).abs() > 1.0e-4
            || (q_f32 - state.last_q).abs() > 1.0e-4
        {
            update_biquad_coeffs(mode, cutoff_raw, q_raw, sample_rate, state);
            state.last_cutoff = cutoff_f32;
            state.last_q = q_f32;
            state.initialized = true;
        }

        let x = f64::from(sanitize_f32(inputs.audio.sample(i)));
        let y = state.b0 * x + z1;
        z1 = flush_denormal_f64(state.b1 * x - state.a1 * y + z2);
        z2 = flush_denormal_f64(state.b2 * x - state.a2 * y);
        if y.is_finite() {
            *dst = y as f32;
        } else {
            z1 = 0.0;
            z2 = 0.0;
            *dst = 0.0;
        }
    }
    state.z1 = z1;
    state.z2 = z2;
}

fn update_biquad_coeffs(
    mode: BiquadMode,
    cutoff: f64,
    q: f64,
    sample_rate: f64,
    state: &mut BiquadState,
) {
    let w0 = TAU * cutoff / sample_rate;
    let cos_w0 = w0.cos();
    let sin_w0 = w0.sin();
    let alpha = sin_w0 / (2.0 * q);
    let inv_a0 = 1.0 / (1.0 + alpha);

    let (b0, b1, b2) = match mode {
        BiquadMode::Lowpass => {
            let half = (1.0 - cos_w0) * 0.5;
            (half * inv_a0, (1.0 - cos_w0) * inv_a0, half * inv_a0)
        },
        BiquadMode::Highpass => {
            let half = f64::midpoint(1.0, cos_w0);
            (half * inv_a0, -(1.0 + cos_w0) * inv_a0, half * inv_a0)
        },
    };
    state.b0 = b0;
    state.b1 = b1;
    state.b2 = b2;
    state.a1 = (-2.0 * cos_w0) * inv_a0;
    state.a2 = (1.0 - alpha) * inv_a0;
}

/// 立体声延迟输入打包结构。
pub(super) struct DelayInputs<'a> {
    pub(super) audio: StereoIn<'a>,
    pub(super) time_ms: MonoIn<'a>,
    pub(super) feedback: MonoIn<'a>,
    pub(super) mix: MonoIn<'a>,
}

/// 立体声反馈延迟块求值（分数线性插值读取 + 安全反馈钳制）。
pub(super) fn eval_delay_stereo(
    inputs: &DelayInputs<'_>,
    out_left: &mut [f32; DEFAULT_BLOCK_SIZE],
    out_right: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut DelayState,
) {
    let cap = state.left.len();
    let audio_mask = inputs.audio.mask();
    if cap < 4 {
        for i in 0..frames {
            let idx = i & audio_mask;
            out_left[i] = sanitize_f32(inputs.audio.left[idx]);
            out_right[i] = sanitize_f32(inputs.audio.right[idx]);
        }
        return;
    }

    let max_delay_frames = (cap - 2) as f64;
    let cap_f64 = cap as f64;
    let mut write_pos = state.write_pos % cap;

    for i in 0..frames {
        let src_idx = i & audio_mask;
        let dry_l = sanitize_f32(inputs.audio.left[src_idx]);
        let dry_r = sanitize_f32(inputs.audio.right[src_idx]);

        let time_ms = safe_clamp_f32(inputs.time_ms.sample(i), 1.0, 2000.0);
        let feedback = safe_clamp_f32(inputs.feedback.sample(i), 0.0, 0.95);
        let mix = safe_clamp_f32(inputs.mix.sample(i), 0.0, 1.0);

        let delay_frames = safe_clamp_f64(
            f64::from(time_ms) * 0.001 * sample_rate,
            1.0,
            max_delay_frames,
        );
        let read_pos = (write_pos as f64 - delay_frames).rem_euclid(cap_f64);
        let idx0 = (read_pos.floor() as usize) % cap;
        let idx1 = (idx0 + 1) % cap;
        let frac = (read_pos - read_pos.floor()) as f32;

        let wet_l = state.left[idx0] + (state.left[idx1] - state.left[idx0]) * frac;
        let wet_r = state.right[idx0] + (state.right[idx1] - state.right[idx0]) * frac;

        state.left[write_pos] = flush_denormal_f32(dry_l + wet_l * feedback);
        state.right[write_pos] = flush_denormal_f32(dry_r + wet_r * feedback);
        write_pos += 1;
        if write_pos == cap {
            write_pos = 0;
        }

        let dry_mix = 1.0 - mix;
        out_left[i] = sanitize_f32(dry_l * dry_mix + wet_l * mix);
        out_right[i] = sanitize_f32(dry_r * dry_mix + wet_r * mix);
    }
    state.write_pos = write_pos;
}

/// 采样回放输入打包结构。
pub(super) struct SamplerInputs<'a> {
    pub(super) gate: MonoIn<'a>,
    pub(super) pitch_hz: MonoIn<'a>,
    pub(super) root_hz: MonoIn<'a>,
    pub(super) gain: MonoIn<'a>,
}

/// 采样回放块求值：上升沿门控触发、按目标音高与根频比值线性插值，支持单次与循环播放。
pub(super) fn eval_buffer_sample(
    inputs: &SamplerInputs<'_>,
    sample: &SampleData,
    out_left: &mut [f32; DEFAULT_BLOCK_SIZE],
    out_right: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut SamplerState,
) {
    let sample_rate_ratio = sample.sample_rate.as_f64() / sample_rate;
    let (loop_start, loop_end) = sample.effective_loop_bounds();
    let loop_len = loop_end.saturating_sub(loop_start) as f64;

    for i in 0..frames {
        let gate_high = inputs.gate.sample(i) > 0.5;
        if gate_high && !state.prev_gate {
            state.playhead = 0.0;
            state.playing = true;
        }
        state.prev_gate = gate_high;

        if !state.playing {
            out_left[i] = 0.0;
            out_right[i] = 0.0;
            continue;
        }

        let pitch = safe_clamp_f64(f64::from(inputs.pitch_hz.sample(i)), 8.0, 24_000.0);
        let root = safe_clamp_f64(f64::from(inputs.root_hz.sample(i)), 8.0, 24_000.0);
        let gain = safe_clamp_f32(inputs.gain.sample(i), 0.0, 4.0);
        let step = (pitch / root) * sample_rate_ratio;

        if let Some((left_sample, right_sample)) = sample.read_interpolated(state.playhead) {
            out_left[i] = sanitize_f32(left_sample * gain);
            out_right[i] = sanitize_f32(right_sample * gain);
            state.playhead += step;
            if sample.loop_enabled && loop_len > 0.0 && state.playhead >= loop_end as f64 {
                let offset = (state.playhead - loop_start as f64).rem_euclid(loop_len);
                state.playhead = loop_start as f64 + offset;
            }
        } else {
            state.playing = false;
            out_left[i] = 0.0;
            out_right[i] = 0.0;
        }
    }
}
