use aurtrack_core::{DEFAULT_BLOCK_SIZE, safe_clamp_f64};

use super::{MonoIn, StereoIn};
use crate::math::{flush_denormal_f64, sanitize_f32};
use crate::state::{CompressorState, EnvFollowerState};

/// 包络跟随器输入打包结构。
pub(super) struct EnvFollowerInputs<'a> {
    pub(super) audio: MonoIn<'a>,
    pub(super) attack_ms: MonoIn<'a>,
    pub(super) release_ms: MonoIn<'a>,
}

/// 整流一阶攻击/释放包络跟随器块求值。
pub(super) fn eval_env_follower(
    inputs: &EnvFollowerInputs<'_>,
    out: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut EnvFollowerState,
) {
    let mut env = state.level;
    for (i, dst) in out.iter_mut().enumerate().take(frames) {
        let rect = f64::from(sanitize_f32(inputs.audio.sample(i)).abs());
        let atk_s =
            safe_clamp_f64(f64::from(inputs.attack_ms.sample(i)), 0.1, 500.0).max(0.1) * 0.001;
        let rel_s =
            safe_clamp_f64(f64::from(inputs.release_ms.sample(i)), 1.0, 2000.0).max(1.0) * 0.001;
        let time_s = if rect > env { atk_s } else { rel_s };
        let coeff = (-1.0 / (time_s * sample_rate)).exp();
        env = flush_denormal_f64(rect + (env - rect) * coeff);
        *dst = sanitize_f32(env as f32);
    }
    state.level = env;
}

/// 立体声动态压缩器输入打包结构。
pub(super) struct CompressorInputs<'a> {
    pub(super) audio: StereoIn<'a>,
    pub(super) sidechain: Option<StereoIn<'a>>,
    pub(super) threshold_db: MonoIn<'a>,
    pub(super) ratio: MonoIn<'a>,
    pub(super) attack_ms: MonoIn<'a>,
    pub(super) release_ms: MonoIn<'a>,
    pub(super) knee_db: MonoIn<'a>,
    pub(super) makeup_db: MonoIn<'a>,
}

/// 立体声联动软拐点前馈压缩器块求值（支持可选外部侧链检测输入）。
pub(super) fn eval_compressor_stereo(
    inputs: &CompressorInputs<'_>,
    out_left: &mut [f32; DEFAULT_BLOCK_SIZE],
    out_right: &mut [f32; DEFAULT_BLOCK_SIZE],
    frames: usize,
    sample_rate: f64,
    state: &mut CompressorState,
) {
    let audio_mask = inputs.audio.mask();
    let sidechain_mask = inputs.sidechain.map_or(0, StereoIn::mask);
    let mut env_db = state.env_db;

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

        let threshold_db = safe_clamp_f64(f64::from(inputs.threshold_db.sample(i)), -60.0, 0.0);
        let ratio = safe_clamp_f64(f64::from(inputs.ratio.sample(i)), 1.0, 20.0).max(1.0);
        let attack_s =
            safe_clamp_f64(f64::from(inputs.attack_ms.sample(i)), 0.1, 200.0).max(0.1) * 0.001;
        let release_s =
            safe_clamp_f64(f64::from(inputs.release_ms.sample(i)), 5.0, 2000.0).max(5.0) * 0.001;
        let knee_db = safe_clamp_f64(f64::from(inputs.knee_db.sample(i)), 0.0, 24.0);
        let makeup_db = safe_clamp_f64(f64::from(inputs.makeup_db.sample(i)), -12.0, 24.0);

        let level_db = if peak > 1.0e-6 {
            20.0 * peak.log10()
        } else {
            -120.0
        };
        let target_gr_db = compute_compressor_gr_db(level_db, threshold_db, ratio, knee_db);

        let time_s = if target_gr_db > env_db {
            attack_s
        } else {
            release_s
        };
        let coeff = (-1.0 / (time_s * sample_rate)).exp();
        env_db = flush_denormal_f64(target_gr_db + (env_db - target_gr_db) * coeff);

        let total_gain = 10.0_f64.powf((makeup_db - env_db) / 20.0) as f32;
        out_left[i] = sanitize_f32(in_l * total_gain);
        out_right[i] = sanitize_f32(in_r * total_gain);
    }
    state.env_db = env_db;
}

#[inline]
fn compute_compressor_gr_db(level_db: f64, threshold_db: f64, ratio: f64, knee_db: f64) -> f64 {
    let over = level_db - threshold_db;
    let slope = 1.0 - 1.0 / ratio;
    if knee_db <= 1.0e-4 {
        if over > 0.0 { over * slope } else { 0.0 }
    } else if 2.0 * over <= -knee_db {
        0.0
    } else if 2.0 * over >= knee_db {
        over * slope
    } else {
        let x = over + 0.5 * knee_db;
        slope * (x * x) / (2.0 * knee_db)
    }
}
