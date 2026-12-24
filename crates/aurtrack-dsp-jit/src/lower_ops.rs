//! 源操作与指令分发的 Cranelift IR 降级实现。

use aurtrack_dsp::jit_abi::SLOT_STRIDE_BYTES;
use aurtrack_dsp::{EvalRate, IrInstr, IrOp, NoteField, UnaryOp, ValId, ValType};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;

use crate::lower::LowerCtx;
use crate::lower_io::{MEM_FLAGS, ScalarHint, emit_counted_loop, hint_for_rate};
use crate::lower_math::{emit_clamp_range, lower_math_op, sanitize_f32};
use crate::lower_routing::{
    lower_stereo_from_mono, lower_stereo_gain, lower_stereo_mix, lower_stereo_split,
    lower_stereo_width,
};

/// 降级单条 SSA 指令并返回其结果值的静态标量复用提示。
pub(crate) fn lower_instr(
    ctx: &mut LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr_index: u32,
    instr: &IrInstr,
) -> ScalarHint {
    match &instr.op {
        IrOp::Const(raw) => lower_const(ctx, builder, instr, *raw),
        IrOp::ZeroStereo => lower_zero_stereo(ctx, builder, instr),
        IrOp::AudioInput => lower_external_stereo_input(
            ctx,
            builder,
            instr.result,
            ctx.has_audio_in,
            ctx.audio_in_left,
            ctx.audio_in_right,
        ),
        IrOp::SidechainInput => lower_external_stereo_input(
            ctx,
            builder,
            instr.result,
            ctx.has_sidechain_in,
            ctx.sidechain_in_left,
            ctx.sidechain_in_right,
        ),
        IrOp::PitchBendInput => lower_pitch_bend(ctx, builder, instr),
        IrOp::MidiCcInput { cc } => lower_midi_cc(ctx, builder, instr, *cc),
        IrOp::LoadParam(param_id) => lower_load_param(ctx, builder, instr, *param_id),
        IrOp::NoteField(field) => lower_note_field(ctx, builder, instr_index, instr, *field),
        IrOp::Copy(src) => lower_copy(ctx, builder, instr_index, instr, *src),
        IrOp::Unary {
            op: UnaryOp::Tanh, ..
        }
        | IrOp::StereoPan { .. } => {
            ctx.call_trampoline(builder, instr_index);
            hint_for_rate(instr.rate)
        },
        IrOp::Unary { .. }
        | IrOp::Binary { .. }
        | IrOp::Clamp { .. }
        | IrOp::MapRange { .. }
        | IrOp::Select { .. } => lower_math_op(ctx, builder, instr_index, instr),
        IrOp::StereoGain { audio, gain } => lower_stereo_gain(ctx, builder, instr, *audio, *gain),
        IrOp::StereoWidth { audio, width } => {
            lower_stereo_width(ctx, builder, instr, *audio, *width)
        },
        IrOp::StereoFromMono { audio } => lower_stereo_from_mono(ctx, builder, instr, *audio),
        IrOp::StereoSplitLeft { audio } => lower_stereo_split(ctx, builder, instr, *audio, false),
        IrOp::StereoSplitRight { audio } => lower_stereo_split(ctx, builder, instr, *audio, true),
        IrOp::StereoMix { inputs } => lower_stereo_mix(ctx, builder, instr, inputs),
        IrOp::OscTone { .. }
        | IrOp::OscNoise { .. }
        | IrOp::EnvAdsr { .. }
        | IrOp::EnvFollower { .. }
        | IrOp::Biquad { .. }
        | IrOp::CompressorStereo { .. }
        | IrOp::Limiter { .. }
        | IrOp::Gate { .. }
        | IrOp::Bitcrush { .. }
        | IrOp::DelayStereo { .. }
        | IrOp::BufferSample { .. } => {
            ctx.call_trampoline(builder, instr_index);
            ScalarHint::AlwaysBlock
        },
        _ => {
            ctx.call_trampoline(builder, instr_index);
            ScalarHint::Dynamic
        },
    }
}

fn lower_const(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    raw: f32,
) -> ScalarHint {
    let clean = if raw.is_finite() { raw } else { 0.0 };
    let val = builder.ins().f32const(clean);
    let dst_off = ctx.dst_offset(instr.result);
    ctx.emit_rate_loop(builder, instr.result, instr.rate, |c, fb, i| {
        c.write_mono(fb, dst_off, i, val);
    });
    hint_for_rate(instr.rate)
}

fn lower_zero_stereo(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
) -> ScalarHint {
    let zero = builder.ins().f32const(0.0);
    let dst_off = ctx.dst_offset(instr.result);
    ctx.emit_rate_loop(builder, instr.result, instr.rate, |c, fb, i| {
        c.write_stereo(fb, dst_off, i, zero, zero);
    });
    hint_for_rate(instr.rate)
}

fn lower_pitch_bend(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
) -> ScalarHint {
    let raw = builder
        .ins()
        .load(types::F32, MEM_FLAGS, ctx.frame_ptr, ctx.offsets.pitch_bend);
    let val = sanitize_f32(builder, raw);
    let dst_off = ctx.dst_offset(instr.result);
    ctx.emit_rate_loop(builder, instr.result, instr.rate, |c, fb, i| {
        c.write_mono(fb, dst_off, i, val);
    });
    hint_for_rate(instr.rate)
}

fn lower_midi_cc(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    cc: ValId,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    let cc_in = ctx.prepare_mono(builder, cc, scalar_dst);
    let ptr_ty = ctx.ptr_ty;
    let midi_cc_ptr = ctx.midi_cc_ptr;
    ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
        let raw_cc = c.read_mono(fb, cc_in, i);
        let clamped = emit_clamp_range(fb, raw_cc, 0.0, 127.0);
        let half = fb.ins().f32const(0.5);
        let plus_half = fb.ins().fadd(clamped, half);
        let floored = fb.ins().floor(plus_half);
        let idx_i32 = fb.ins().fcvt_to_uint_sat(types::I32, floored);
        let max_idx = fb.ins().iconst(types::I32, 127);
        let bounded = fb.ins().umin(idx_i32, max_idx);
        let idx_ptr = if ptr_ty == types::I32 {
            bounded
        } else {
            fb.ins().uextend(ptr_ty, bounded)
        };
        let byte_off = fb.ins().ishl_imm(idx_ptr, 2);
        let addr = fb.ins().iadd(midi_cc_ptr, byte_off);
        let raw_val = fb.ins().load(types::F32, MEM_FLAGS, addr, 0);
        let clean_val = sanitize_f32(fb, raw_val);
        c.write_mono(fb, dst_off, i, clean_val);
    });
    hint_for_rate(instr.rate)
}

fn lower_external_stereo_input(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    dst: ValId,
    has_flag: Value,
    in_left_ptr: Value,
    in_right_ptr: Value,
) -> ScalarHint {
    let dst_off = ctx.dst_offset(dst);
    let has_in = builder.ins().icmp_imm(IntCC::NotEqual, has_flag, 0);
    let then_block = builder.create_block();
    let else_block = builder.create_block();
    let merge_block = builder.create_block();
    builder.ins().brif(has_in, then_block, &[], else_block, &[]);

    builder.switch_to_block(then_block);
    builder.seal_block(then_block);
    emit_counted_loop(builder, ctx.ptr_ty, ctx.frames_bytes, |fb, i_bytes| {
        let l_addr = fb.ins().iadd(in_left_ptr, i_bytes);
        let r_addr = fb.ins().iadd(in_right_ptr, i_bytes);
        let raw_l = fb.ins().load(types::F32, MEM_FLAGS, l_addr, 0);
        let raw_r = fb.ins().load(types::F32, MEM_FLAGS, r_addr, 0);
        let clean_l = sanitize_f32(fb, raw_l);
        let clean_r = sanitize_f32(fb, raw_r);
        ctx.write_stereo(fb, dst_off, Some(i_bytes), clean_l, clean_r);
    });
    builder.ins().jump(merge_block, &[]);

    builder.switch_to_block(else_block);
    builder.seal_block(else_block);
    let zero = builder.ins().f32const(0.0);
    emit_counted_loop(builder, ctx.ptr_ty, ctx.frames_bytes, |fb, i_bytes| {
        ctx.write_stereo(fb, dst_off, Some(i_bytes), zero, zero);
    });
    builder.ins().jump(merge_block, &[]);

    builder.switch_to_block(merge_block);
    builder.seal_block(merge_block);
    let zero_i8 = builder.ins().iconst(types::I8, 0);
    ctx.write_scalar_flag(builder, dst, zero_i8);
    ScalarHint::AlwaysBlock
}

fn lower_load_param(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
    param_id: u32,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let param_slot_off = (param_id as usize * SLOT_STRIDE_BYTES) as i32;
    let flag_byte =
        builder
            .ins()
            .load(types::I8, MEM_FLAGS, ctx.params_scalar_ptr, param_id as i32);
    let curve_scalar = builder.ins().icmp_imm(IntCC::NotEqual, flag_byte, 0);

    let zero_ptr = builder.ins().iconst(ctx.ptr_ty, 0);
    let all_ones_ptr = builder.ins().iconst(ctx.ptr_ty, -1);
    let src_mask = builder.ins().select(curve_scalar, zero_ptr, all_ones_ptr);

    let (out_flag, count_bytes, hint) = match instr.rate {
        EvalRate::Scalar | EvalRate::ParamScalar => {
            let out_scalar = if instr.rate == EvalRate::Scalar {
                curve_scalar
            } else {
                builder.ins().band(curve_scalar, ctx.param_is_scalar)
            };
            let zero_i8 = builder.ins().iconst(types::I8, 0);
            let one_i8 = builder.ins().iconst(types::I8, 1);
            let four = builder.ins().iconst(ctx.ptr_ty, 4);
            let flag = builder.ins().select(out_scalar, one_i8, zero_i8);
            let count = builder.ins().select(out_scalar, four, ctx.frames_bytes);
            (flag, count, ScalarHint::Dynamic)
        },
        _ => (
            builder.ins().iconst(types::I8, 0),
            ctx.frames_bytes,
            ScalarHint::AlwaysBlock,
        ),
    };

    emit_counted_loop(builder, ctx.ptr_ty, count_bytes, |fb, i_bytes| {
        let masked = fb.ins().band(i_bytes, src_mask);
        let src_addr = fb.ins().iadd(ctx.params_ptr, masked);
        let val = fb
            .ins()
            .load(types::F32, MEM_FLAGS, src_addr, param_slot_off);
        ctx.write_mono(fb, dst_off, Some(i_bytes), val);
    });
    ctx.write_scalar_flag(builder, dst, out_flag);
    hint
}

fn lower_note_field(
    ctx: &mut LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr_index: u32,
    instr: &IrInstr,
    field: NoteField,
) -> ScalarHint {
    if field == NoteField::Time {
        return lower_note_time(ctx, builder, instr);
    }
    let has_note = builder.ins().icmp_imm(IntCC::NotEqual, ctx.has_note, 0);
    let zero = builder.ins().f32const(0.0);
    let (fp, off) = (ctx.frame_ptr, ctx.offsets);
    let raw_val = match field {
        NoteField::PitchHz => builder
            .ins()
            .load(types::F32, MEM_FLAGS, fp, off.note_pitch_hz),
        NoteField::Velocity => builder
            .ins()
            .load(types::F32, MEM_FLAGS, fp, off.note_velocity),
        NoteField::Gate => builder.ins().load(types::F32, MEM_FLAGS, fp, off.note_gate),
        NoteField::NoteIndex => {
            let idx = builder
                .ins()
                .load(types::I32, MEM_FLAGS, fp, off.note_index);
            builder.ins().fcvt_from_sint(types::F32, idx)
        },
        _ => {
            ctx.call_trampoline(builder, instr_index);
            return ScalarHint::Dynamic;
        },
    };
    let val = builder.ins().select(has_note, raw_val, zero);
    let dst_off = ctx.dst_offset(instr.result);
    ctx.emit_rate_loop(builder, instr.result, instr.rate, |c, fb, i| {
        c.write_mono(fb, dst_off, i, val);
    });
    hint_for_rate(instr.rate)
}

fn lower_note_time(
    ctx: &LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr: &IrInstr,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let has_note = builder.ins().icmp_imm(IntCC::NotEqual, ctx.has_note, 0);
    let then_block = builder.create_block();
    let else_block = builder.create_block();
    let merge_block = builder.create_block();
    builder
        .ins()
        .brif(has_note, then_block, &[], else_block, &[]);

    builder.switch_to_block(then_block);
    builder.seal_block(then_block);
    let (fp, off) = (ctx.frame_ptr, ctx.offsets);
    let base_frame = builder
        .ins()
        .load(types::I64, MEM_FLAGS, fp, off.note_elapsed_frames);
    let sr_f32 = builder
        .ins()
        .load(types::F32, MEM_FLAGS, fp, off.sample_rate);
    let sr_f64 = builder.ins().fpromote(types::F64, sr_f32);
    let one_f64 = builder.ins().f64const(1.0);
    let inv_sr = builder.ins().fdiv(one_f64, sr_f64);
    emit_counted_loop(builder, ctx.ptr_ty, ctx.frames_bytes, |fb, i_bytes| {
        let i_frames = fb.ins().ushr_imm(i_bytes, 2);
        let i_i64 = if ctx.ptr_ty == types::I64 {
            i_frames
        } else {
            fb.ins().uextend(types::I64, i_frames)
        };
        let frame_sum = fb.ins().iadd(base_frame, i_i64);
        let frame_f64 = fb.ins().fcvt_from_sint(types::F64, frame_sum);
        let sec_f64 = fb.ins().fmul(frame_f64, inv_sr);
        let sec_f32 = fb.ins().fdemote(types::F32, sec_f64);
        ctx.write_mono(fb, dst_off, Some(i_bytes), sec_f32);
    });
    let zero_i8 = builder.ins().iconst(types::I8, 0);
    ctx.write_scalar_flag(builder, dst, zero_i8);
    builder.ins().jump(merge_block, &[]);

    builder.switch_to_block(else_block);
    builder.seal_block(else_block);
    let zero = builder.ins().f32const(0.0);
    ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
        c.write_mono(fb, dst_off, i, zero);
    });
    builder.ins().jump(merge_block, &[]);

    builder.switch_to_block(merge_block);
    builder.seal_block(merge_block);
    if instr.rate == EvalRate::Audio {
        ScalarHint::AlwaysBlock
    } else {
        ScalarHint::Dynamic
    }
}

fn lower_copy(
    ctx: &mut LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr_index: u32,
    instr: &IrInstr,
    src: ValId,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    match instr.val_type {
        ValType::Scalar => {
            let s_in = ctx.prepare_mono(builder, src, scalar_dst);
            ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
                let v = c.read_mono(fb, s_in, i);
                c.write_mono(fb, dst_off, i, v);
            });
            hint_for_rate(instr.rate)
        },
        ValType::Stereo => {
            let s_in = ctx.prepare_stereo(builder, src, scalar_dst);
            ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
                let (l, r) = c.read_stereo(fb, s_in, i);
                c.write_stereo(fb, dst_off, i, l, r);
            });
            hint_for_rate(instr.rate)
        },
        _ => {
            ctx.call_trampoline(builder, instr_index);
            ScalarHint::Dynamic
        },
    }
}
