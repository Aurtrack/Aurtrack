mod dsp;
mod dynamics;
mod dynamics_m9;
mod filter;
mod ops;

use aurtrack_core::{DEFAULT_BLOCK_SIZE, Frame, SampleRate};

use self::ops::{
    eval_dynamics_op, eval_filter_delay_sample_op, eval_math_op, eval_osc_env_op, eval_routing_op,
};
use crate::ir::{CompiledGraph, EvalRate, IrInstr, IrOp, NoteField, ValId, ValType};
use crate::math::{midi_cc_index, sanitize_f32};
use crate::state::{EvalBuffers, InstanceState, ParamBlockBuffers};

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

/// 单个复音声部传入执行器的只读音符快照。
#[derive(Debug, Clone, Copy)]
pub(crate) struct VoiceContext {
    pub(crate) pitch_hz: f32,
    pub(crate) velocity: f32,
    pub(crate) gate: bool,
    pub(crate) elapsed_frames: Frame,
    pub(crate) note_index: u8,
}

/// 单个子块（`1..=DEFAULT_BLOCK_SIZE` 帧）的只读执行上下文。
pub(crate) struct EvalContext<'a> {
    pub(crate) frames: usize,
    pub(crate) sample_rate: SampleRate,
    pub(crate) input_left: &'a [f32],
    pub(crate) input_right: &'a [f32],
    pub(crate) sidechain_left: &'a [f32],
    pub(crate) sidechain_right: &'a [f32],
    pub(crate) pitch_bend: f32,
    pub(crate) midi_cc: &'a [f32; 128],
    pub(crate) params: &'a ParamBlockBuffers,
    pub(crate) voice: Option<VoiceContext>,
}

pub(super) struct EvalSlices<'a> {
    pub(super) before: &'a [[f32; DEFAULT_BLOCK_SIZE]],
    pub(super) after: &'a mut [[f32; DEFAULT_BLOCK_SIZE]],
    pub(super) flags: &'a [bool],
}

#[inline]
pub(in crate::eval) fn mono_in<'a>(
    compiled: &CompiledGraph,
    before: &'a [[f32; DEFAULT_BLOCK_SIZE]],
    flags: &[bool],
    id: ValId,
) -> MonoIn<'a> {
    MonoIn {
        buf: &before[compiled.val_offset_index(id)],
        scalar: flags[id.index()],
    }
}

#[inline]
pub(in crate::eval) fn stereo_in<'a>(
    compiled: &CompiledGraph,
    before: &'a [[f32; DEFAULT_BLOCK_SIZE]],
    flags: &[bool],
    id: ValId,
) -> StereoIn<'a> {
    let off = compiled.val_offset_index(id);
    StereoIn {
        left: &before[off],
        right: &before[off + 1],
        scalar: flags[id.index()],
    }
}

/// 对整个编译后平坦 SSA 指令序列执行一个子块求值（严格零分配、零锁、零 panic）。
///
/// 返回输出立体声值在 `EvalBuffers` 中的起始槽位索引及是否为标量复用标志。
pub(crate) fn evaluate_subblock(
    compiled: &CompiledGraph,
    ctx: &EvalContext<'_>,
    state: &mut InstanceState,
    buffers: &mut EvalBuffers,
) -> (usize, bool) {
    let frames = ctx.frames.min(DEFAULT_BLOCK_SIZE);
    let any_smoothing = ctx.params.any_smoothing();

    for instr in &compiled.instructions {
        eval_single_instr(instr, compiled, ctx, state, buffers, frames, any_smoothing);
    }

    let out_offset = compiled.val_offset_index(compiled.output);
    let out_scalar = buffers.is_scalar(compiled.output);
    (out_offset, out_scalar)
}

/// 按与解释器完全一致的速率判定与语义执行单条 SSA 指令，并写回目标标量复用标志。
#[inline]
pub(crate) fn eval_single_instr(
    instr: &IrInstr,
    compiled: &CompiledGraph,
    ctx: &EvalContext<'_>,
    state: &mut InstanceState,
    buffers: &mut EvalBuffers,
    frames: usize,
    any_smoothing: bool,
) {
    let run_scalar = match instr.rate {
        EvalRate::Scalar => true,
        EvalRate::ParamScalar => !any_smoothing,
        EvalRate::Audio => false,
    };
    let is_scalar_out = eval_instruction(compiled, instr, ctx, frames, run_scalar, state, buffers);
    buffers.mark_scalar(instr.result, is_scalar_out);
}

fn eval_instruction(
    compiled: &CompiledGraph,
    instr: &IrInstr,
    ctx: &EvalContext<'_>,
    frames: usize,
    run_scalar: bool,
    state: &mut InstanceState,
    buffers: &mut EvalBuffers,
) -> bool {
    let dst_offset = compiled.val_offset_index(instr.result);
    let (before, after, flags) = buffers.split_eval_view(dst_offset);
    let mut slices = EvalSlices {
        before,
        after,
        flags,
    };

    match &instr.op {
        IrOp::Const(_)
        | IrOp::ZeroStereo
        | IrOp::AudioInput
        | IrOp::SidechainInput
        | IrOp::PitchBendInput
        | IrOp::MidiCcInput { .. }
        | IrOp::LoadParam(_)
        | IrOp::NoteField(_)
        | IrOp::Copy(_) => eval_source_op(compiled, instr, ctx, frames, run_scalar, &mut slices),
        IrOp::Unary { .. }
        | IrOp::Binary { .. }
        | IrOp::Clamp { .. }
        | IrOp::MapRange { .. }
        | IrOp::Select { .. } => {
            eval_math_op(compiled, &instr.op, frames, run_scalar, &mut slices);
            run_scalar
        },
        IrOp::OscTone { .. } | IrOp::OscNoise { .. } | IrOp::EnvAdsr { .. } => {
            eval_osc_env_op(compiled, &instr.op, ctx, frames, &mut slices, state);
            false
        },
        IrOp::EnvFollower { .. }
        | IrOp::CompressorStereo { .. }
        | IrOp::Limiter { .. }
        | IrOp::Gate { .. }
        | IrOp::Bitcrush { .. } => {
            eval_dynamics_op(compiled, &instr.op, ctx, frames, &mut slices, state);
            false
        },
        IrOp::Biquad { .. } | IrOp::DelayStereo { .. } | IrOp::BufferSample { .. } => {
            eval_filter_delay_sample_op(compiled, &instr.op, ctx, frames, &mut slices, state);
            false
        },
        IrOp::StereoPan { .. }
        | IrOp::StereoGain { .. }
        | IrOp::StereoWidth { .. }
        | IrOp::StereoFromMono { .. }
        | IrOp::StereoSplitLeft { .. }
        | IrOp::StereoSplitRight { .. }
        | IrOp::StereoMix { .. } => {
            eval_routing_op(compiled, &instr.op, frames, run_scalar, &mut slices);
            run_scalar
        },
    }
}

fn eval_source_op(
    compiled: &CompiledGraph,
    instr: &IrInstr,
    ctx: &EvalContext<'_>,
    frames: usize,
    run_scalar: bool,
    slices: &mut EvalSlices<'_>,
) -> bool {
    match instr.op {
        IrOp::Const(raw) => {
            let val = sanitize_f32(raw);
            if run_scalar {
                slices.after[0][0] = val;
                true
            } else {
                slices.after[0][..frames].fill(val);
                false
            }
        },
        IrOp::ZeroStereo => {
            if run_scalar {
                slices.after[0][0] = 0.0;
                slices.after[1][0] = 0.0;
                true
            } else {
                slices.after[0][..frames].fill(0.0);
                slices.after[1][..frames].fill(0.0);
                false
            }
        },
        IrOp::AudioInput => {
            eval_stereo_external_input(ctx.input_left, ctx.input_right, frames, slices)
        },
        IrOp::SidechainInput => {
            eval_stereo_external_input(ctx.sidechain_left, ctx.sidechain_right, frames, slices)
        },
        IrOp::PitchBendInput => {
            let val = sanitize_f32(ctx.pitch_bend);
            if run_scalar {
                slices.after[0][0] = val;
                true
            } else {
                slices.after[0][..frames].fill(val);
                false
            }
        },
        IrOp::MidiCcInput { cc } => {
            let cc_in = mono_in(compiled, slices.before, slices.flags, cc);
            if run_scalar {
                let idx = midi_cc_index(cc_in.buf[0]);
                slices.after[0][0] = sanitize_f32(ctx.midi_cc[idx]);
                true
            } else {
                for (i, dst) in slices.after[0].iter_mut().enumerate().take(frames) {
                    let idx = midi_cc_index(cc_in.sample(i));
                    *dst = sanitize_f32(ctx.midi_cc[idx]);
                }
                false
            }
        },
        IrOp::LoadParam(param_id) => {
            let (curve, curve_scalar) = ctx.params.curve(param_id);
            if curve_scalar && run_scalar {
                slices.after[0][0] = curve[0];
                true
            } else if curve_scalar {
                slices.after[0][..frames].fill(curve[0]);
                false
            } else {
                slices.after[0][..frames].copy_from_slice(&curve[..frames]);
                false
            }
        },
        IrOp::NoteField(field) => {
            eval_note_field(field, ctx, frames, run_scalar, &mut slices.after[0])
        },
        IrOp::Copy(src) => eval_copy_op(compiled, instr.val_type, src, frames, run_scalar, slices),
        _ => false,
    }
}

fn eval_stereo_external_input(
    src_left: &[f32],
    src_right: &[f32],
    frames: usize,
    slices: &mut EvalSlices<'_>,
) -> bool {
    let (dst_l, rest) = slices.after.split_at_mut(1);
    let dst_l = &mut dst_l[0];
    let dst_r = &mut rest[0];
    let in_len = src_left.len().min(src_right.len()).min(frames);
    for i in 0..in_len {
        dst_l[i] = sanitize_f32(src_left[i]);
        dst_r[i] = sanitize_f32(src_right[i]);
    }
    if in_len < frames {
        dst_l[in_len..frames].fill(0.0);
        dst_r[in_len..frames].fill(0.0);
    }
    false
}

fn eval_copy_op(
    compiled: &CompiledGraph,
    val_type: ValType,
    src: ValId,
    frames: usize,
    run_scalar: bool,
    slices: &mut EvalSlices<'_>,
) -> bool {
    match val_type {
        ValType::Scalar => {
            let s = mono_in(compiled, slices.before, slices.flags, src);
            if run_scalar {
                slices.after[0][0] = s.buf[0];
                true
            } else {
                for (i, dst) in slices.after[0].iter_mut().enumerate().take(frames) {
                    *dst = s.sample(i);
                }
                false
            }
        },
        ValType::Stereo => {
            let s = stereo_in(compiled, slices.before, slices.flags, src);
            let mask = s.mask();
            if run_scalar {
                slices.after[0][0] = s.left[0];
                slices.after[1][0] = s.right[0];
                true
            } else {
                for i in 0..frames {
                    let idx = i & mask;
                    slices.after[0][i] = s.left[idx];
                    slices.after[1][i] = s.right[idx];
                }
                false
            }
        },
    }
}

fn eval_note_field(
    field: NoteField,
    ctx: &EvalContext<'_>,
    frames: usize,
    run_scalar: bool,
    dst: &mut [f32; DEFAULT_BLOCK_SIZE],
) -> bool {
    let Some(voice) = ctx.voice else {
        if run_scalar {
            dst[0] = 0.0;
            return true;
        }
        dst[..frames].fill(0.0);
        return false;
    };

    if field == NoteField::Time {
        let base_frame = voice.elapsed_frames.as_i64();
        let inv_sr = 1.0 / ctx.sample_rate.as_f64();
        for (i, out) in dst.iter_mut().enumerate().take(frames) {
            *out = ((base_frame + i as i64) as f64 * inv_sr) as f32;
        }
        return false;
    }

    let val = match field {
        NoteField::PitchHz => voice.pitch_hz,
        NoteField::Velocity => voice.velocity,
        NoteField::Gate => {
            if voice.gate {
                1.0
            } else {
                0.0
            }
        },
        NoteField::NoteIndex => f32::from(voice.note_index),
        NoteField::Time => 0.0,
    };
    if run_scalar {
        dst[0] = val;
        true
    } else {
        dst[..frames].fill(val);
        false
    }
}
