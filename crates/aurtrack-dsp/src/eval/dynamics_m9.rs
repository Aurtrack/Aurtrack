use aurtrack_core::{DEFAULT_BLOCK_SIZE, safe_clamp_f32, safe_clamp_f64};

use super::{MonoIn, StereoIn};
use crate::math::{flush_denormal_f32, flush_denormal_f64, sanitize_f32};
use crate::state::{BitcrushState, GateState, LimiterState};

/// 立体声限制器输入打包结构。
pub(super) struct LimiterInputs<'a> {
    pub(super) audio: StereoIn<'a>,
    pub(super) drive_db: MonoIn<'a>,
    pub(super) ceiling_db: MonoIn<'a>,
    pub(super) release_ms: MonoIn<'a>,
}

/// 立体声联动瞬时启动/平滑释放母带限制器块求值（含严格安全上限钳制与次正规数冲洗）。
pub(super) fn eval_limiter_stereo(
    inputs: &LimiterInputs<'_>,
    out_left: &mut [f32; DEFAULT_BLOCK_SIZE],
    out_right: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut LimiterState,
) {
    let audio_mask = inputs.audio.mask();
    let mut gain = state.gain;

    for i in 0..frames {
        let idx = i & audio_mask;
        let in_l = sanitize_f32(inputs.audio.left[idx]);
        let in_r = sanitize_f32(inputs.audio.right[idx]);

        let drive_db = safe_clamp_f64(f64::from(inputs.drive_db.sample(i)), 0.0, 24.0);
        let ceiling_db = safe_clamp_f64(f64::from(inputs.ceiling_db.sample(i)), -24.0, 0.0);
        let release_s =
            safe_clamp_f64(f64::from(inputs.release_ms.sample(i)), 5.0, 1000.0).max(5.0) * 0.001;

        let drive = 10.0_f64.powf(drive_db / 20.0);
        let ceiling = 10.0_f64.powf(ceiling_db / 20.0);
        let driven_l = f64::from(in_l) * drive;
        let driven_r = f64::from(in_r) * drive;
        let peak = driven_l.abs().max(driven_r.abs());

        let target_gain = if peak > ceiling && peak > 1.0e-12 {
            (ceiling / peak) as f32
        } else {
            1.0
        };
        let release_coeff = (1.0 - (-1.0 / (release_s * sample_rate)).exp()) as f32;
        if target_gain < gain {
            gain = target_gain;
        } else {
            gain += (target_gain - gain) * release_coeff;
        }
        gain = flush_denormal_f32(gain).clamp(0.0, 1.0);

        let ceiling_f32 = ceiling as f32;
        let limited_l = flush_denormal_f32((driven_l * f64::from(gain)) as f32);
        let limited_r = flush_denormal_f32((driven_r * f64::from(gain)) as f32);
        out_left[i] = sanitize_f32(limited_l).clamp(-ceiling_f32, ceiling_f32);
        out_right[i] = sanitize_f32(limited_r).clamp(-ceiling_f32, ceiling_f32);
    }
    state.gain = gain;
}

/// 立体声噪声门输入打包结构。
pub(super) struct GateInputs<'a> {
    pub(super) audio: StereoIn<'a>,
    pub(super) sidechain: Option<StereoIn<'a>>,
    pub(super) threshold_db: MonoIn<'a>,
    pub(super) ratio: MonoIn<'a>,
    pub(super) attack_ms: MonoIn<'a>,
    pub(super) hold_ms: MonoIn<'a>,
    pub(super) release_ms: MonoIn<'a>,
    pub(super) range_db: MonoIn<'a>,
}

/// 立体声联动噪声门/向下扩展器块求值（支持可选外部侧链键控与保持计时器）。
pub(super) fn eval_gate_stereo(
    inputs: &GateInputs<'_>,
    out_left: &mut [f32; DEFAULT_BLOCK_SIZE],
    out_right: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut GateState,
) {
    let audio_mask = inputs.audio.mask();
    let sidechain_mask = inputs.sidechain.map_or(0, StereoIn::mask);
    let env_rel = (-1.0 / (0.010 * sample_rate)).exp();

    let mut env = f64::from(state.env);
    let mut hold_remaining = state.hold_remaining;
    let mut gain = f64::from(state.gain);

    for i in 0..frames {
        let idx = i & audio_mask;
        let in_l = sanitize_f32(inputs.audio.left[idx]);
        let in_r = sanitize_f32(inputs.audio.right[idx]);
        let (det_l, det_r) = if let Some(sc) = inputs.sidechain {
            let sc_idx = i & sidechain_mask;
            (
                sanitize_f32(sc.left[sc_idx]),
                sanitize_f32(sc.right[sc_idx]),
            )
        } else {
            (in_l, in_r)
        };
        let peak = f64::from(det_l.abs().max(det_r.abs()));
        if peak > env {
            env = peak;
        } else {
            env = flush_denormal_f64(peak + (env - peak) * env_rel);
        }

        let threshold_db = safe_clamp_f64(f64::from(inputs.threshold_db.sample(i)), -80.0, 0.0);
        let ratio = safe_clamp_f64(f64::from(inputs.ratio.sample(i)), 1.0, 20.0).max(1.0);
        let attack_s =
            safe_clamp_f64(f64::from(inputs.attack_ms.sample(i)), 0.1, 200.0).max(0.1) * 0.001;
        let hold_ms = safe_clamp_f64(f64::from(inputs.hold_ms.sample(i)), 0.0, 500.0);
        let release_s =
            safe_clamp_f64(f64::from(inputs.release_ms.sample(i)), 5.0, 2000.0).max(5.0) * 0.001;
        let range_db = safe_clamp_f64(f64::from(inputs.range_db.sample(i)), -80.0, 0.0);

        let level_db = if env > 1.0e-6 {
            20.0 * env.log10()
        } else {
            -120.0
        };
        let hold_frames = ((hold_ms * 0.001) * sample_rate)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32;
        let range_lin = 10.0_f64.powf(range_db / 20.0);

        let target_gain = if level_db >= threshold_db {
            hold_remaining = hold_frames;
            1.0
        } else if hold_remaining > 0 {
            hold_remaining -= 1;
            1.0
        } else {
            let under_db = threshold_db - level_db;
            let gain_db = (-(ratio - 1.0) * under_db).max(range_db);
            10.0_f64.powf(gain_db / 20.0).max(range_lin)
        };

        let time_s = if target_gain > gain {
            attack_s
        } else {
            release_s
        };
        let coeff = 1.0 - (-1.0 / (time_s * sample_rate)).exp();
        gain = flush_denormal_f64(gain + (target_gain - gain) * coeff).clamp(0.0, 1.0);

        let g = gain as f32;
        out_left[i] = sanitize_f32(in_l * g);
        out_right[i] = sanitize_f32(in_r * g);
    }

    state.env = env as f32;
    state.hold_remaining = hold_remaining;
    state.gain = gain as f32;
}

/// 立体声降采样破碎输入打包结构。
pub(super) struct BitcrushInputs<'a> {
    pub(super) audio: StereoIn<'a>,
    pub(super) bits: MonoIn<'a>,
    pub(super) downsample: MonoIn<'a>,
    pub(super) mix: MonoIn<'a>,
}

/// 立体声位深量化与采样保持降采样块求值（含干湿比线性混合）。
pub(super) fn eval_bitcrush_stereo(
    inputs: &BitcrushInputs<'_>,
    out_left: &mut [f32; DEFAULT_BLOCK_SIZE],
    out_right: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    state: &mut BitcrushState,
) {
    let audio_mask = inputs.audio.mask();
    let mut hold_l = state.hold_l;
    let mut hold_r = state.hold_r;
    let mut counter = state.counter;

    for i in 0..frames {
        let idx = i & audio_mask;
        let in_l = sanitize_f32(inputs.audio.left[idx]);
        let in_r = sanitize_f32(inputs.audio.right[idx]);

        let bits = safe_clamp_f32(inputs.bits.sample(i), 1.0, 24.0);
        let ds = safe_clamp_f32(inputs.downsample.sample(i), 1.0, 64.0)
            .round()
            .clamp(1.0, 64.0) as u32;
        let mix = safe_clamp_f32(inputs.mix.sample(i), 0.0, 1.0);

        if counter >= ds {
            counter = 0;
        }
        if counter == 0 {
            let levels = 2.0_f32.powf(bits - 1.0);
            hold_l = sanitize_f32((in_l * levels).round() / levels);
            hold_r = sanitize_f32((in_r * levels).round() / levels);
        }
        counter = (counter + 1) % ds;

        let dry = 1.0 - mix;
        out_left[i] = sanitize_f32(in_l * dry + hold_l * mix);
        out_right[i] = sanitize_f32(in_r * dry + hold_r * mix);
    }

    state.hold_l = hold_l;
    state.hold_r = hold_r;
    state.counter = counter;
}
