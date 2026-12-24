use aurtrack_core::{Pan, safe_clamp_f32};

use super::dsp::{
    AdsrInputs, DelayInputs, OscToneInputs, SamplerInputs, eval_buffer_sample, eval_delay_stereo,
    eval_env_adsr, eval_osc_noise, eval_osc_tone,
};
use super::dynamics::{
    CompressorInputs, EnvFollowerInputs, eval_compressor_stereo, eval_env_follower,
};
use super::dynamics_m9::{
    BitcrushInputs, GateInputs, LimiterInputs, eval_bitcrush_stereo, eval_gate_stereo,
    eval_limiter_stereo,
};
use super::filter::{BiquadInputs, eval_biquad};
use super::{EvalContext, EvalSlices, mono_in, stereo_in};
use crate::ir::{CompiledGraph, IrOp};
use crate::math::{eval_binary, eval_clamp, eval_map_range, eval_select, eval_unary, sanitize_f32};
use crate::state::InstanceState;

/// 块级纯数学算子求值（标量模式仅计算 1 次，音频模式逐帧遍历）。
pub(super) fn eval_math_op(
    compiled: &CompiledGraph,
    op: &IrOp,
    frames: usize,
    run_scalar: bool,
    slices: &mut EvalSlices<'_>,
) {
    let count = if run_scalar { 1 } else { frames };
    let dst = &mut slices.after[0];
    match *op {
        IrOp::Unary { op: unary, x } => {
            let x_in = mono_in(compiled, slices.before, slices.flags, x);
            for (i, out) in dst.iter_mut().enumerate().take(count) {
                *out = eval_unary(unary, x_in.sample(i));
            }
        },
        IrOp::Binary { op: bin, a, b } => {
            let a_in = mono_in(compiled, slices.before, slices.flags, a);
            let b_in = mono_in(compiled, slices.before, slices.flags, b);
            for (i, out) in dst.iter_mut().enumerate().take(count) {
                *out = eval_binary(bin, a_in.sample(i), b_in.sample(i));
            }
        },
        IrOp::Clamp { value, min, max } => {
            let v_in = mono_in(compiled, slices.before, slices.flags, value);
            let min_in = mono_in(compiled, slices.before, slices.flags, min);
            let max_in = mono_in(compiled, slices.before, slices.flags, max);
            for (i, out) in dst.iter_mut().enumerate().take(count) {
                *out = eval_clamp(v_in.sample(i), min_in.sample(i), max_in.sample(i));
            }
        },
        IrOp::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
        } => {
            let v_in = mono_in(compiled, slices.before, slices.flags, value);
            let src_lo = mono_in(compiled, slices.before, slices.flags, from_min);
            let src_hi = mono_in(compiled, slices.before, slices.flags, from_max);
            let dst_lo = mono_in(compiled, slices.before, slices.flags, to_min);
            let dst_hi = mono_in(compiled, slices.before, slices.flags, to_max);
            for (i, out) in dst.iter_mut().enumerate().take(count) {
                *out = eval_map_range(
                    v_in.sample(i),
                    src_lo.sample(i),
                    src_hi.sample(i),
                    dst_lo.sample(i),
                    dst_hi.sample(i),
                );
            }
        },
        IrOp::Select {
            condition,
            when_true,
            when_false,
        } => {
            let cond_in = mono_in(compiled, slices.before, slices.flags, condition);
            let true_in = mono_in(compiled, slices.before, slices.flags, when_true);
            let false_in = mono_in(compiled, slices.before, slices.flags, when_false);
            for (i, out) in dst.iter_mut().enumerate().take(count) {
                *out = eval_select(cond_in.sample(i), true_in.sample(i), false_in.sample(i));
            }
        },
        _ => {},
    }
}

/// 调度振荡器与 ADSR 包络有状态内核。
pub(super) fn eval_osc_env_op(
    compiled: &CompiledGraph,
    op: &IrOp,
    ctx: &EvalContext<'_>,
    frames: usize,
    slices: &mut EvalSlices<'_>,
    state: &mut InstanceState,
) {
    let sr = ctx.sample_rate.as_f64();
    match *op {
        IrOp::OscTone {
            kind,
            freq,
            phase,
            pulse_width,
            state_slot,
        } => {
            let inputs = OscToneInputs {
                freq: mono_in(compiled, slices.before, slices.flags, freq),
                phase: mono_in(compiled, slices.before, slices.flags, phase),
                pulse_width: mono_in(compiled, slices.before, slices.flags, pulse_width),
            };
            eval_osc_tone(
                kind,
                &inputs,
                &mut slices.after[0],
                frames,
                sr,
                &mut state.osc_tones[state_slot as usize],
            );
        },
        IrOp::OscNoise { seed, state_slot } => {
            eval_osc_noise(
                mono_in(compiled, slices.before, slices.flags, seed),
                state_slot,
                &mut slices.after[0],
                frames,
                &mut state.osc_noises[state_slot as usize],
            );
        },
        IrOp::EnvAdsr {
            gate,
            attack,
            decay,
            sustain,
            release,
            state_slot,
        } => {
            let inputs = AdsrInputs {
                gate: mono_in(compiled, slices.before, slices.flags, gate),
                attack: mono_in(compiled, slices.before, slices.flags, attack),
                decay: mono_in(compiled, slices.before, slices.flags, decay),
                sustain: mono_in(compiled, slices.before, slices.flags, sustain),
                release: mono_in(compiled, slices.before, slices.flags, release),
            };
            eval_env_adsr(
                &inputs,
                &mut slices.after[0],
                frames,
                sr,
                &mut state.adsrs[state_slot as usize],
            );
        },
        _ => {},
    }
}

/// 调度包络跟随器、立体声压缩器、限制器、噪声门与降采样破碎动态内核。
pub(super) fn eval_dynamics_op(
    compiled: &CompiledGraph,
    op: &IrOp,
    ctx: &EvalContext<'_>,
    frames: usize,
    slices: &mut EvalSlices<'_>,
    state: &mut InstanceState,
) {
    let sr = ctx.sample_rate.as_f64();
    match *op {
        IrOp::EnvFollower {
            audio,
            attack_ms,
            release_ms,
            state_slot,
        } => {
            let inputs = EnvFollowerInputs {
                audio: mono_in(compiled, slices.before, slices.flags, audio),
                attack_ms: mono_in(compiled, slices.before, slices.flags, attack_ms),
                release_ms: mono_in(compiled, slices.before, slices.flags, release_ms),
            };
            eval_env_follower(
                &inputs,
                &mut slices.after[0],
                frames,
                sr,
                &mut state.env_followers[state_slot as usize],
            );
        },
        IrOp::CompressorStereo {
            audio,
            sidechain,
            threshold_db,
            ratio,
            attack_ms,
            release_ms,
            knee_db,
            makeup_db,
            state_slot,
        } => {
            let inputs = CompressorInputs {
                audio: stereo_in(compiled, slices.before, slices.flags, audio),
                sidechain: sidechain.map(|sc| stereo_in(compiled, slices.before, slices.flags, sc)),
                threshold_db: mono_in(compiled, slices.before, slices.flags, threshold_db),
                ratio: mono_in(compiled, slices.before, slices.flags, ratio),
                attack_ms: mono_in(compiled, slices.before, slices.flags, attack_ms),
                release_ms: mono_in(compiled, slices.before, slices.flags, release_ms),
                knee_db: mono_in(compiled, slices.before, slices.flags, knee_db),
                makeup_db: mono_in(compiled, slices.before, slices.flags, makeup_db),
            };
            let (out_l, rest) = slices.after.split_at_mut(1);
            eval_compressor_stereo(
                &inputs,
                &mut out_l[0],
                &mut rest[0],
                frames,
                sr,
                &mut state.compressors[state_slot as usize],
            );
        },
        IrOp::Limiter { .. } | IrOp::Gate { .. } | IrOp::Bitcrush { .. } => {
            eval_m9_dynamics_op(compiled, op, ctx, frames, slices, state);
        },
        _ => {},
    }
}

fn eval_m9_dynamics_op(
    compiled: &CompiledGraph,
    op: &IrOp,
    ctx: &EvalContext<'_>,
    frames: usize,
    slices: &mut EvalSlices<'_>,
    state: &mut InstanceState,
) {
    let sr = ctx.sample_rate.as_f64();
    match *op {
        IrOp::Limiter {
            audio,
            drive_db,
            ceiling_db,
            release_ms,
            state_slot,
        } => {
            let inputs = LimiterInputs {
                audio: stereo_in(compiled, slices.before, slices.flags, audio),
                drive_db: mono_in(compiled, slices.before, slices.flags, drive_db),
                ceiling_db: mono_in(compiled, slices.before, slices.flags, ceiling_db),
                release_ms: mono_in(compiled, slices.before, slices.flags, release_ms),
            };
            let (out_l, rest) = slices.after.split_at_mut(1);
            eval_limiter_stereo(
                &inputs,
                &mut out_l[0],
                &mut rest[0],
                frames,
                sr,
                &mut state.limiters[state_slot as usize],
            );
        },
        IrOp::Gate {
            audio,
            sidechain,
            threshold_db,
            ratio,
            attack_ms,
            hold_ms,
            release_ms,
            range_db,
            state_slot,
        } => {
            let external_sc_connected =
                !ctx.sidechain_left.is_empty() && !ctx.sidechain_right.is_empty();
            let active_sc = sidechain.filter(|&sc| {
                let is_external_io = compiled
                    .instructions
                    .get(sc.index())
                    .is_some_and(|ins| matches!(ins.op, IrOp::SidechainInput));
                !is_external_io || external_sc_connected
            });
            let inputs = GateInputs {
                audio: stereo_in(compiled, slices.before, slices.flags, audio),
                sidechain: active_sc.map(|sc| stereo_in(compiled, slices.before, slices.flags, sc)),
                threshold_db: mono_in(compiled, slices.before, slices.flags, threshold_db),
                ratio: mono_in(compiled, slices.before, slices.flags, ratio),
                attack_ms: mono_in(compiled, slices.before, slices.flags, attack_ms),
                hold_ms: mono_in(compiled, slices.before, slices.flags, hold_ms),
                release_ms: mono_in(compiled, slices.before, slices.flags, release_ms),
                range_db: mono_in(compiled, slices.before, slices.flags, range_db),
            };
            let (out_l, rest) = slices.after.split_at_mut(1);
            eval_gate_stereo(
                &inputs,
                &mut out_l[0],
                &mut rest[0],
                frames,
                sr,
                &mut state.gates[state_slot as usize],
            );
        },
        IrOp::Bitcrush {
            audio,
            bits,
            downsample,
            mix,
            state_slot,
        } => {
            let inputs = BitcrushInputs {
                audio: stereo_in(compiled, slices.before, slices.flags, audio),
                bits: mono_in(compiled, slices.before, slices.flags, bits),
                downsample: mono_in(compiled, slices.before, slices.flags, downsample),
                mix: mono_in(compiled, slices.before, slices.flags, mix),
            };
            let (out_l, rest) = slices.after.split_at_mut(1);
            eval_bitcrush_stereo(
                &inputs,
                &mut out_l[0],
                &mut rest[0],
                frames,
                &mut state.bitcrushers[state_slot as usize],
            );
        },
        _ => {},
    }
}

/// 调度二阶滤波器、立体声延迟与采样回放内核。
pub(super) fn eval_filter_delay_sample_op(
    compiled: &CompiledGraph,
    op: &IrOp,
    ctx: &EvalContext<'_>,
    frames: usize,
    slices: &mut EvalSlices<'_>,
    state: &mut InstanceState,
) {
    let sr = ctx.sample_rate.as_f64();
    match *op {
        IrOp::Biquad {
            mode,
            audio,
            cutoff,
            q,
            gain_db,
            state_slot,
        } => {
            let inputs = BiquadInputs {
                audio: mono_in(compiled, slices.before, slices.flags, audio),
                cutoff: mono_in(compiled, slices.before, slices.flags, cutoff),
                q: mono_in(compiled, slices.before, slices.flags, q),
                gain_db: mono_in(compiled, slices.before, slices.flags, gain_db),
            };
            eval_biquad(
                mode,
                &inputs,
                &mut slices.after[0],
                frames,
                sr,
                &mut state.biquads[state_slot as usize],
            );
        },
        IrOp::DelayStereo {
            audio,
            time_ms,
            feedback,
            mix,
            state_slot,
        } => {
            let inputs = DelayInputs {
                audio: stereo_in(compiled, slices.before, slices.flags, audio),
                time_ms: mono_in(compiled, slices.before, slices.flags, time_ms),
                feedback: mono_in(compiled, slices.before, slices.flags, feedback),
                mix: mono_in(compiled, slices.before, slices.flags, mix),
            };
            let (out_l, rest) = slices.after.split_at_mut(1);
            eval_delay_stereo(
                &inputs,
                &mut out_l[0],
                &mut rest[0],
                frames,
                sr,
                &mut state.delays[state_slot as usize],
            );
        },
        IrOp::BufferSample {
            gate,
            pitch_hz,
            root_hz,
            gain,
            sample_slot,
            state_slot,
        } => {
            let inputs = SamplerInputs {
                gate: mono_in(compiled, slices.before, slices.flags, gate),
                pitch_hz: mono_in(compiled, slices.before, slices.flags, pitch_hz),
                root_hz: mono_in(compiled, slices.before, slices.flags, root_hz),
                gain: mono_in(compiled, slices.before, slices.flags, gain),
            };
            let (out_l, rest) = slices.after.split_at_mut(1);
            if let Some(sample) = compiled.samples.get(sample_slot as usize) {
                eval_buffer_sample(
                    &inputs,
                    sample,
                    &mut out_l[0],
                    &mut rest[0],
                    frames,
                    sr,
                    &mut state.samplers[state_slot as usize],
                );
            } else {
                out_l[0][..frames].fill(0.0);
                rest[0][..frames].fill(0.0);
            }
        },
        _ => {},
    }
}

/// 立体声声像、增益、宽度、混音、单转双与双拆单求值。
pub(super) fn eval_routing_op(
    compiled: &CompiledGraph,
    op: &IrOp,
    frames: usize,
    run_scalar: bool,
    slices: &mut EvalSlices<'_>,
) {
    let count = if run_scalar { 1 } else { frames };
    match op {
        IrOp::StereoPan { audio, pan } => {
            let audio_in = mono_in(compiled, slices.before, slices.flags, *audio);
            let pan_in = mono_in(compiled, slices.before, slices.flags, *pan);
            let (out_l, rest) = slices.after.split_at_mut(1);
            let out_l = &mut out_l[0];
            let out_r = &mut rest[0];
            if pan_in.scalar {
                let (gain_l, gain_r) = Pan::new(pan_in.buf[0]).stereo_gains();
                for i in 0..count {
                    let s = audio_in.sample(i);
                    out_l[i] = sanitize_f32(s * gain_l);
                    out_r[i] = sanitize_f32(s * gain_r);
                }
            } else {
                for i in 0..count {
                    let s = audio_in.sample(i);
                    let (gain_l, gain_r) = Pan::new(pan_in.sample(i)).stereo_gains();
                    out_l[i] = sanitize_f32(s * gain_l);
                    out_r[i] = sanitize_f32(s * gain_r);
                }
            }
        },
        IrOp::StereoGain { audio, gain } => {
            let s = stereo_in(compiled, slices.before, slices.flags, *audio);
            let g_in = mono_in(compiled, slices.before, slices.flags, *gain);
            let mask = s.mask();
            let (out_l, rest) = slices.after.split_at_mut(1);
            let out_l = &mut out_l[0];
            let out_r = &mut rest[0];
            for i in 0..count {
                let g = safe_clamp_f32(g_in.sample(i), 0.0, 4.0);
                let idx = i & mask;
                out_l[i] = sanitize_f32(s.left[idx] * g);
                out_r[i] = sanitize_f32(s.right[idx] * g);
            }
        },
        IrOp::StereoWidth { audio, width } => {
            let s = stereo_in(compiled, slices.before, slices.flags, *audio);
            let w_in = mono_in(compiled, slices.before, slices.flags, *width);
            let mask = s.mask();
            let (out_l, rest) = slices.after.split_at_mut(1);
            let out_l = &mut out_l[0];
            let out_r = &mut rest[0];
            for i in 0..count {
                let w = safe_clamp_f32(w_in.sample(i), 0.0, 2.0);
                let idx = i & mask;
                let l = s.left[idx];
                let r = s.right[idx];
                let mid = f32::midpoint(l, r);
                let side = 0.5 * (l - r) * w;
                out_l[i] = sanitize_f32(mid + side);
                out_r[i] = sanitize_f32(mid - side);
            }
        },
        IrOp::StereoFromMono { audio } => {
            let a_in = mono_in(compiled, slices.before, slices.flags, *audio);
            let (out_l, rest) = slices.after.split_at_mut(1);
            for i in 0..count {
                let sample = sanitize_f32(a_in.sample(i));
                out_l[0][i] = sample;
                rest[0][i] = sample;
            }
        },
        IrOp::StereoSplitLeft { audio } => {
            let s = stereo_in(compiled, slices.before, slices.flags, *audio);
            let mask = s.mask();
            for (i, dst) in slices.after[0].iter_mut().enumerate().take(count) {
                *dst = sanitize_f32(s.left[i & mask]);
            }
        },
        IrOp::StereoSplitRight { audio } => {
            let s = stereo_in(compiled, slices.before, slices.flags, *audio);
            let mask = s.mask();
            for (i, dst) in slices.after[0].iter_mut().enumerate().take(count) {
                *dst = sanitize_f32(s.right[i & mask]);
            }
        },
        IrOp::StereoMix { inputs } => {
            let (out_l, rest) = slices.after.split_at_mut(1);
            let out_l = &mut out_l[0];
            let out_r = &mut rest[0];
            out_l[..count].fill(0.0);
            out_r[..count].fill(0.0);
            for &src_id in inputs {
                let s = stereo_in(compiled, slices.before, slices.flags, src_id);
                let mask = s.mask();
                for i in 0..count {
                    let idx = i & mask;
                    out_l[i] = sanitize_f32(out_l[i] + s.left[idx]);
                    out_r[i] = sanitize_f32(out_r[i] + s.right[idx]);
                }
            }
        },
        _ => {},
    }
}
