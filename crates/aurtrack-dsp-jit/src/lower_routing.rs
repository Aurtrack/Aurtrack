//! 立体声路由原语（`StereoGain`、`StereoWidth`、`StereoFromMono`、`StereoSplit*`、`StereoMix`）的 IR 降级。

use aurtrack_core::Gain;
use aurtrack_dsp::jit_abi::SLOT_STRIDE_BYTES;
use aurtrack_dsp::{EvalRate, IrInstr, ValId};
use cranelift_codegen::ir::{InstBuilder, Value};
use cranelift_frontend::FunctionBuilder;

use crate::lower::LowerCtx;
use crate::lower_io::{ScalarHint, hint_for_rate};
use crate::lower_math::{emit_clamp_range, sanitize_f32};

/// `StereoWidth` 最大立体声宽度（与 `aurtrack-dsp/src/eval/ops.rs` 保持一致）。
const MAX_STEREO_WIDTH_F32: f32 = 2.0;

pub(crate) fn lower_stereo_gain(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    audio: ValId,
    gain: ValId,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    let s_in = ctx.prepare_stereo(builder, audio, scalar_dst);
    let g_in = ctx.prepare_mono(builder, gain, scalar_dst);
    ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
        let (sl, sr) = c.read_stereo(fb, s_in, i);
        let raw_g = c.read_mono(fb, g_in, i);
        let g = emit_clamp_range(fb, raw_g, 0.0, Gain::MAX_LINEAR);
        let ol = fb.ins().fmul(sl, g);
        let or = fb.ins().fmul(sr, g);
        let clean_l = sanitize_f32(fb, ol);
        let clean_r = sanitize_f32(fb, or);
        c.write_stereo(fb, dst_off, i, clean_l, clean_r);
    });
    hint_for_rate(instr.rate)
}

pub(crate) fn lower_stereo_width(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    audio: ValId,
    width: ValId,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    let s_in = ctx.prepare_stereo(builder, audio, scalar_dst);
    let w_in = ctx.prepare_mono(builder, width, scalar_dst);
    let half = builder.ins().f32const(0.5);
    ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
        let (sl, sr) = c.read_stereo(fb, s_in, i);
        let raw_w = c.read_mono(fb, w_in, i);
        let w = emit_clamp_range(fb, raw_w, 0.0, MAX_STEREO_WIDTH_F32);
        let sum = fb.ins().fadd(sl, sr);
        let mid = fb.ins().fmul(sum, half);
        let diff = fb.ins().fsub(sl, sr);
        let half_diff = fb.ins().fmul(diff, half);
        let side = fb.ins().fmul(half_diff, w);
        let out_l = fb.ins().fadd(mid, side);
        let out_r = fb.ins().fsub(mid, side);
        let clean_l = sanitize_f32(fb, out_l);
        let clean_r = sanitize_f32(fb, out_r);
        c.write_stereo(fb, dst_off, i, clean_l, clean_r);
    });
    hint_for_rate(instr.rate)
}

pub(crate) fn lower_stereo_from_mono(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    audio: ValId,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    let a_in = ctx.prepare_mono(builder, audio, scalar_dst);
    ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
        let sample = c.read_mono(fb, a_in, i);
        let clean = sanitize_f32(fb, sample);
        c.write_stereo(fb, dst_off, i, clean, clean);
    });
    hint_for_rate(instr.rate)
}

pub(crate) fn lower_stereo_split(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    audio: ValId,
    right_channel: bool,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    let channel_shift = if right_channel {
        SLOT_STRIDE_BYTES as i32
    } else {
        0
    };
    let ch_in = ctx.prepare_mono_channel(builder, audio, channel_shift, scalar_dst);
    ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
        let picked = c.read_mono(fb, ch_in, i);
        let clean = sanitize_f32(fb, picked);
        c.write_mono(fb, dst_off, i, clean);
    });
    hint_for_rate(instr.rate)
}

pub(crate) fn lower_stereo_mix(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    inputs: &[ValId],
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    let readers: Vec<_> = inputs
        .iter()
        .map(|&id| ctx.prepare_stereo(builder, id, scalar_dst))
        .collect();
    let zero = builder.ins().f32const(0.0);
    ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
        let (mut acc_l, mut acc_r): (Value, Value) = (zero, zero);
        for &reader in &readers {
            let (sl, sr) = c.read_stereo(fb, reader, i);
            let sum_l = fb.ins().fadd(acc_l, sl);
            let sum_r = fb.ins().fadd(acc_r, sr);
            acc_l = sanitize_f32(fb, sum_l);
            acc_r = sanitize_f32(fb, sum_r);
        }
        c.write_stereo(fb, dst_off, i, acc_l, acc_r);
    });
    hint_for_rate(instr.rate)
}
