use std::f64::consts::TAU;

use aurtrack_core::{DEFAULT_BLOCK_SIZE, safe_clamp_f64};

use super::MonoIn;
use crate::ir::BiquadMode;
use crate::math::{flush_denormal_f64, sanitize_f32};
use crate::state::BiquadState;

/// 二阶滤波器输入打包结构，控制函数参数数量。
pub(super) struct BiquadInputs<'a> {
    pub(super) audio: MonoIn<'a>,
    pub(super) cutoff: MonoIn<'a>,
    pub(super) q: MonoIn<'a>,
    pub(super) gain_db: MonoIn<'a>,
}

/// 8 模式二阶 RBJ 滤波器（Direct Form II Transposed，双精度状态与安全参数钳制）。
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
        let cutoff_raw =
            safe_clamp_f64(f64::from(inputs.cutoff.sample(i)), 10.0, max_cutoff).max(10.0);
        let q_raw = safe_clamp_f64(f64::from(inputs.q.sample(i)), 0.1, 20.0).max(0.1);
        let gain_db_raw = safe_clamp_f64(f64::from(inputs.gain_db.sample(i)), -24.0, 24.0);
        let cutoff_f32 = cutoff_raw as f32;
        let q_f32 = q_raw as f32;
        let gain_db_f32 = gain_db_raw as f32;

        if !state.initialized
            || (cutoff_f32 - state.last_cutoff).abs() > 1.0e-4
            || (q_f32 - state.last_q).abs() > 1.0e-4
            || (gain_db_f32 - state.last_gain_db).abs() > 1.0e-4
        {
            update_biquad_coeffs(mode, cutoff_raw, q_raw, gain_db_raw, sample_rate, state);
            state.last_cutoff = cutoff_f32;
            state.last_q = q_f32;
            state.last_gain_db = gain_db_f32;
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
    gain_db: f64,
    sample_rate: f64,
    state: &mut BiquadState,
) {
    let w0 = TAU * cutoff / sample_rate;
    let cos_w0 = w0.cos();
    let sin_w0 = w0.sin();
    let alpha = sin_w0 / (2.0 * q);

    let (b0, b1, b2, a0, a1, a2) = match mode {
        BiquadMode::Lowpass => {
            let half = (1.0 - cos_w0) * 0.5;
            (
                half,
                1.0 - cos_w0,
                half,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            )
        },
        BiquadMode::Highpass => {
            let half = f64::midpoint(1.0, cos_w0);
            (
                half,
                -(1.0 + cos_w0),
                half,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            )
        },
        BiquadMode::Bandpass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha),
        BiquadMode::Notch => (
            1.0,
            -2.0 * cos_w0,
            1.0,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        ),
        BiquadMode::Peaking => {
            let a = 10.0_f64.powf(gain_db / 40.0);
            (
                1.0 + alpha * a,
                -2.0 * cos_w0,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos_w0,
                1.0 - alpha / a,
            )
        },
        BiquadMode::LowShelf => {
            let a = 10.0_f64.powf(gain_db / 40.0);
            let beta = 2.0 * a.sqrt() * alpha;
            let a_plus = a + 1.0;
            let a_minus = a - 1.0;
            (
                a * (a_plus - a_minus * cos_w0 + beta),
                2.0 * a * (a_minus - a_plus * cos_w0),
                a * (a_plus - a_minus * cos_w0 - beta),
                a_plus + a_minus * cos_w0 + beta,
                -2.0 * (a_minus + a_plus * cos_w0),
                a_plus + a_minus * cos_w0 - beta,
            )
        },
        BiquadMode::HighShelf => {
            let a = 10.0_f64.powf(gain_db / 40.0);
            let beta = 2.0 * a.sqrt() * alpha;
            let a_plus = a + 1.0;
            let a_minus = a - 1.0;
            (
                a * (a_plus + a_minus * cos_w0 + beta),
                -2.0 * a * (a_minus + a_plus * cos_w0),
                a * (a_plus + a_minus * cos_w0 - beta),
                a_plus - a_minus * cos_w0 + beta,
                2.0 * (a_minus - a_plus * cos_w0),
                a_plus - a_minus * cos_w0 - beta,
            )
        },
        BiquadMode::Allpass => (
            1.0 - alpha,
            -2.0 * cos_w0,
            1.0 + alpha,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        ),
    };

    let inv_a0 = 1.0 / a0;
    state.b0 = b0 * inv_a0;
    state.b1 = b1 * inv_a0;
    state.b2 = b2 * inv_a0;
    state.a1 = a1 * inv_a0;
    state.a2 = a2 * inv_a0;
}
