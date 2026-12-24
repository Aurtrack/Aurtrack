//! [`JitCallFrame`] 偏移表、SSA 通道读取器与计数循环等共享底层辅助。

use core::mem::offset_of;

use aurtrack_dsp::EvalRate;
use aurtrack_dsp::jit_abi::JitCallFrame;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{BlockArg, InstBuilder, MemFlags, Type, Value};
use cranelift_frontend::FunctionBuilder;

/// 所有经编译期边界校验的栈帧与缓冲读写均自然对齐且不越界（且不标记 `readonly`）。
pub(crate) const MEM_FLAGS: MemFlags = MemFlags::trusted();

/// 通过 `core::mem::offset_of!` 计算的 [`JitCallFrame`] 字段字节偏移（零硬编码）。
#[derive(Clone, Copy)]
pub(crate) struct FrameOffsets {
    pub(crate) slots_ptr: i32,
    pub(crate) is_scalar_ptr: i32,
    pub(crate) params_ptr: i32,
    pub(crate) params_scalar_ptr: i32,
    pub(crate) audio_in_left: i32,
    pub(crate) audio_in_right: i32,
    pub(crate) sidechain_in_left: i32,
    pub(crate) sidechain_in_right: i32,
    pub(crate) midi_cc: i32,
    pub(crate) note_elapsed_frames: i32,
    pub(crate) note_pitch_hz: i32,
    pub(crate) note_velocity: i32,
    pub(crate) note_gate: i32,
    pub(crate) pitch_bend: i32,
    pub(crate) sample_rate: i32,
    pub(crate) frames: i32,
    pub(crate) note_index: i32,
    pub(crate) any_smoothing: i32,
    pub(crate) has_audio_in: i32,
    pub(crate) has_sidechain_in: i32,
    pub(crate) has_note: i32,
}

impl FrameOffsets {
    pub(crate) const fn new() -> Self {
        Self {
            slots_ptr: offset_of!(JitCallFrame, slots_ptr) as i32,
            is_scalar_ptr: offset_of!(JitCallFrame, is_scalar_ptr) as i32,
            params_ptr: offset_of!(JitCallFrame, params_ptr) as i32,
            params_scalar_ptr: offset_of!(JitCallFrame, params_scalar_ptr) as i32,
            audio_in_left: offset_of!(JitCallFrame, audio_in_left) as i32,
            audio_in_right: offset_of!(JitCallFrame, audio_in_right) as i32,
            sidechain_in_left: offset_of!(JitCallFrame, sidechain_in_left) as i32,
            sidechain_in_right: offset_of!(JitCallFrame, sidechain_in_right) as i32,
            midi_cc: offset_of!(JitCallFrame, midi_cc) as i32,
            note_elapsed_frames: offset_of!(JitCallFrame, note_elapsed_frames) as i32,
            note_pitch_hz: offset_of!(JitCallFrame, note_pitch_hz) as i32,
            note_velocity: offset_of!(JitCallFrame, note_velocity) as i32,
            note_gate: offset_of!(JitCallFrame, note_gate) as i32,
            pitch_bend: offset_of!(JitCallFrame, pitch_bend) as i32,
            sample_rate: offset_of!(JitCallFrame, sample_rate) as i32,
            frames: offset_of!(JitCallFrame, frames) as i32,
            note_index: offset_of!(JitCallFrame, note_index) as i32,
            any_smoothing: offset_of!(JitCallFrame, any_smoothing) as i32,
            has_audio_in: offset_of!(JitCallFrame, has_audio_in) as i32,
            has_sidechain_in: offset_of!(JitCallFrame, has_sidechain_in) as i32,
            has_note: offset_of!(JitCallFrame, has_note) as i32,
        }
    }
}

/// 静态已知的 SSA 值标量复用提示（仅在严格等价时省去运行期标志加载与位掩码）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScalarHint {
    AlwaysScalar,
    AlwaysBlock,
    Dynamic,
}

/// 将标准纯指令的 [`EvalRate`] 映射为结果值的静态标量复用提示。
#[inline]
pub(crate) const fn hint_for_rate(rate: EvalRate) -> ScalarHint {
    match rate {
        EvalRate::Scalar => ScalarHint::AlwaysScalar,
        EvalRate::ParamScalar => ScalarHint::Dynamic,
        _ => ScalarHint::AlwaysBlock,
    }
}

/// 预处理后的单通道 SSA 读取器（循环外加载标量值或掩码）。
#[derive(Clone, Copy)]
pub(crate) enum MonoReader {
    ScalarConst(Value),
    Block { slot_offset: i32 },
    Masked { slot_offset: i32, byte_mask: Value },
}

/// 预处理后的立体声 SSA 读取器（左通道 `left_offset`，右通道 `right_offset`）。
#[derive(Clone, Copy)]
pub(crate) enum StereoReader {
    ScalarConst(Value, Value),
    Block {
        left_offset: i32,
        right_offset: i32,
    },
    Masked {
        left_offset: i32,
        right_offset: i32,
        byte_mask: Value,
    },
}

/// 发射 `i_bytes = 0, 4, 8, ... < count_bytes` 的 `do..while` 循环。
///
/// 调用方必须保证 `count_bytes` 为 `4` 的正整数倍（`frames >= 1` 已在函数入口守卫）。
pub(crate) fn emit_counted_loop<F>(
    builder: &mut FunctionBuilder<'_>,
    ptr_ty: Type,
    count_bytes: Value,
    mut body: F,
) where
    F: FnMut(&mut FunctionBuilder<'_>, Value),
{
    let loop_block = builder.create_block();
    let exit_block = builder.create_block();
    let i_bytes = builder.append_block_param(loop_block, ptr_ty);
    let zero = builder.ins().iconst(ptr_ty, 0);
    builder.ins().jump(loop_block, &[BlockArg::from(zero)]);

    builder.switch_to_block(loop_block);
    body(builder, i_bytes);
    let next_i = builder.ins().iadd_imm(i_bytes, 4);
    let cont = builder
        .ins()
        .icmp(IntCC::UnsignedLessThan, next_i, count_bytes);
    builder
        .ins()
        .brif(cont, loop_block, &[BlockArg::from(next_i)], exit_block, &[]);

    builder.seal_block(loop_block);
    builder.switch_to_block(exit_block);
    builder.seal_block(exit_block);
}
