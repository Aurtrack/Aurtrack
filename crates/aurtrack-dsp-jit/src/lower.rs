//! SSA 降级上下文、槽位读写接口、跳板指针刷新与主降级入口。

use aurtrack_core::DEFAULT_BLOCK_SIZE;
use aurtrack_dsp::jit_abi::SLOT_STRIDE_BYTES;
use aurtrack_dsp::{CompiledGraph, EvalRate, ValId};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{FuncRef, Function, InstBuilder, Type, Value, types};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};

use crate::error::JitError;
use crate::lower_io::{
    FrameOffsets, MEM_FLAGS, MonoReader, ScalarHint, StereoReader, emit_counted_loop,
};
use crate::lower_ops::lower_instr;
use crate::validate::ValidatedGraph;

/// 单个 `CompiledGraph` 降级过程中的 SSA 上下文。
pub(crate) struct LowerCtx<'a> {
    pub(crate) validated: &'a ValidatedGraph,
    pub(crate) offsets: FrameOffsets,
    pub(crate) ptr_ty: Type,
    pub(crate) frame_ptr: Value,
    pub(crate) host_ptr: Value,
    pub(crate) eval_instr_ref: FuncRef,
    pub(crate) slots_ptr: Value,
    pub(crate) flags_ptr: Value,
    pub(crate) params_ptr: Value,
    pub(crate) params_scalar_ptr: Value,
    pub(crate) audio_in_left: Value,
    pub(crate) audio_in_right: Value,
    pub(crate) sidechain_in_left: Value,
    pub(crate) sidechain_in_right: Value,
    pub(crate) midi_cc_ptr: Value,
    pub(crate) frames_bytes: Value,
    pub(crate) param_is_scalar: Value,
    pub(crate) param_scalar_flag: Value,
    pub(crate) param_count_bytes: Value,
    pub(crate) has_audio_in: Value,
    pub(crate) has_sidechain_in: Value,
    pub(crate) has_note: Value,
    pub(crate) scalar_hints: Vec<ScalarHint>,
}

impl LowerCtx<'_> {
    /// 调用 `aurtrack_jit_eval_instr` 后**立即**从 `frame_ptr` 重新加载 `slots_ptr` 与
    /// `is_scalar_ptr`，确保严格满足 Stacked Borrows / Tree Borrows 契约。
    pub(crate) fn call_trampoline(&mut self, builder: &mut FunctionBuilder<'_>, instr_index: u32) {
        let idx_val = builder.ins().iconst(types::I32, i64::from(instr_index));
        builder.ins().call(
            self.eval_instr_ref,
            &[self.frame_ptr, self.host_ptr, idx_val],
        );
        let (pt, fp) = (self.ptr_ty, self.frame_ptr);
        self.slots_ptr = builder
            .ins()
            .load(pt, MEM_FLAGS, fp, self.offsets.slots_ptr);
        self.flags_ptr = builder
            .ins()
            .load(pt, MEM_FLAGS, fp, self.offsets.is_scalar_ptr);
    }

    #[inline]
    pub(crate) fn dst_offset(&self, id: ValId) -> i32 {
        self.validated.slot_offset(id)
    }

    #[inline]
    pub(crate) fn write_scalar_flag(
        &self,
        builder: &mut FunctionBuilder<'_>,
        dst: ValId,
        flag: Value,
    ) {
        builder
            .ins()
            .store(MEM_FLAGS, flag, self.flags_ptr, dst.0 as i32);
    }

    #[inline]
    pub(crate) fn write_mono(
        &self,
        builder: &mut FunctionBuilder<'_>,
        dst_offset: i32,
        i_bytes: Option<Value>,
        val: Value,
    ) {
        let base = self.slot_base(builder, i_bytes, None);
        builder.ins().store(MEM_FLAGS, val, base, dst_offset);
    }

    #[inline]
    pub(crate) fn write_stereo(
        &self,
        builder: &mut FunctionBuilder<'_>,
        left_offset: i32,
        i_bytes: Option<Value>,
        left: Value,
        right: Value,
    ) {
        let base = self.slot_base(builder, i_bytes, None);
        let right_offset = left_offset + SLOT_STRIDE_BYTES as i32;
        builder.ins().store(MEM_FLAGS, left, base, left_offset);
        builder.ins().store(MEM_FLAGS, right, base, right_offset);
    }

    /// 构造单通道读取器（`channel_shift` 为 `0` 读单声道/左声道，为 `SLOT_STRIDE_BYTES` 读右声道）。
    pub(crate) fn prepare_mono_channel(
        &self,
        builder: &mut FunctionBuilder<'_>,
        id: ValId,
        channel_shift: i32,
        scalar_dst: bool,
    ) -> MonoReader {
        let slot_offset = self.validated.slot_offset(id) + channel_shift;
        let hint = self.scalar_hints[id.index()];
        if scalar_dst || hint == ScalarHint::AlwaysScalar {
            let val = builder
                .ins()
                .load(types::F32, MEM_FLAGS, self.slots_ptr, slot_offset);
            MonoReader::ScalarConst(val)
        } else if hint == ScalarHint::AlwaysBlock {
            MonoReader::Block { slot_offset }
        } else {
            let byte_mask = self.load_byte_mask(builder, id);
            MonoReader::Masked {
                slot_offset,
                byte_mask,
            }
        }
    }

    #[inline]
    pub(crate) fn prepare_mono(
        &self,
        builder: &mut FunctionBuilder<'_>,
        id: ValId,
        scalar_dst: bool,
    ) -> MonoReader {
        self.prepare_mono_channel(builder, id, 0, scalar_dst)
    }

    /// 构造立体声读取器。
    pub(crate) fn prepare_stereo(
        &self,
        builder: &mut FunctionBuilder<'_>,
        id: ValId,
        scalar_dst: bool,
    ) -> StereoReader {
        let left_offset = self.validated.slot_offset(id);
        let right_offset = left_offset + SLOT_STRIDE_BYTES as i32;
        let hint = self.scalar_hints[id.index()];
        if scalar_dst || hint == ScalarHint::AlwaysScalar {
            let l = builder
                .ins()
                .load(types::F32, MEM_FLAGS, self.slots_ptr, left_offset);
            let r = builder
                .ins()
                .load(types::F32, MEM_FLAGS, self.slots_ptr, right_offset);
            StereoReader::ScalarConst(l, r)
        } else if hint == ScalarHint::AlwaysBlock {
            StereoReader::Block {
                left_offset,
                right_offset,
            }
        } else {
            let byte_mask = self.load_byte_mask(builder, id);
            StereoReader::Masked {
                left_offset,
                right_offset,
                byte_mask,
            }
        }
    }

    fn load_byte_mask(&self, builder: &mut FunctionBuilder<'_>, id: ValId) -> Value {
        let flag = builder
            .ins()
            .load(types::I8, MEM_FLAGS, self.flags_ptr, id.0 as i32);
        let is_scalar = builder.ins().icmp_imm(IntCC::NotEqual, flag, 0);
        let zero = builder.ins().iconst(self.ptr_ty, 0);
        let all_ones = builder.ins().iconst(self.ptr_ty, -1);
        builder.ins().select(is_scalar, zero, all_ones)
    }

    #[inline]
    fn slot_base(
        &self,
        builder: &mut FunctionBuilder<'_>,
        i_bytes: Option<Value>,
        mask: Option<Value>,
    ) -> Value {
        i_bytes.map_or(self.slots_ptr, |i| {
            let off = mask.map_or(i, |m| builder.ins().band(i, m));
            builder.ins().iadd(self.slots_ptr, off)
        })
    }

    #[inline]
    pub(crate) fn read_mono(
        &self,
        builder: &mut FunctionBuilder<'_>,
        reader: MonoReader,
        i_bytes: Option<Value>,
    ) -> Value {
        let (slot_offset, mask) = match reader {
            MonoReader::ScalarConst(val) => return val,
            MonoReader::Block { slot_offset } => (slot_offset, None),
            MonoReader::Masked {
                slot_offset,
                byte_mask,
            } => (slot_offset, Some(byte_mask)),
        };
        let base = self.slot_base(builder, i_bytes, mask);
        builder.ins().load(types::F32, MEM_FLAGS, base, slot_offset)
    }

    #[inline]
    pub(crate) fn read_stereo(
        &self,
        builder: &mut FunctionBuilder<'_>,
        reader: StereoReader,
        i_bytes: Option<Value>,
    ) -> (Value, Value) {
        let (left_offset, right_offset, mask) = match reader {
            StereoReader::ScalarConst(l, r) => return (l, r),
            StereoReader::Block {
                left_offset,
                right_offset,
            } => (left_offset, right_offset, None),
            StereoReader::Masked {
                left_offset,
                right_offset,
                byte_mask,
            } => (left_offset, right_offset, Some(byte_mask)),
        };
        let base = self.slot_base(builder, i_bytes, mask);
        let l = builder.ins().load(types::F32, MEM_FLAGS, base, left_offset);
        let r = builder
            .ins()
            .load(types::F32, MEM_FLAGS, base, right_offset);
        (l, r)
    }

    /// 按指令的 [`EvalRate`] 发射单次求值（`Scalar`）或 `0..count` 循环，并写回目标标量标志。
    pub(crate) fn emit_rate_loop<F>(
        &self,
        builder: &mut FunctionBuilder<'_>,
        dst: ValId,
        rate: EvalRate,
        mut body: F,
    ) where
        F: FnMut(&Self, &mut FunctionBuilder<'_>, Option<Value>),
    {
        match rate {
            EvalRate::Scalar => {
                body(self, builder, None);
                let one = builder.ins().iconst(types::I8, 1);
                self.write_scalar_flag(builder, dst, one);
            },
            EvalRate::ParamScalar => {
                emit_counted_loop(builder, self.ptr_ty, self.param_count_bytes, |b, i| {
                    body(self, b, Some(i));
                });
                self.write_scalar_flag(builder, dst, self.param_scalar_flag);
            },
            _ => {
                emit_counted_loop(builder, self.ptr_ty, self.frames_bytes, |b, i| {
                    body(self, b, Some(i));
                });
                let zero = builder.ins().iconst(types::I8, 0);
                self.write_scalar_flag(builder, dst, zero);
            },
        }
    }
}

fn init_lower_ctx<'a>(
    validated: &'a ValidatedGraph,
    ptr_ty: Type,
    eval_instr_ref: FuncRef,
    builder: &mut FunctionBuilder<'_>,
) -> Result<LowerCtx<'a>, JitError> {
    let off = FrameOffsets::new();
    let entry_block = builder.create_block();
    let body_block = builder.create_block();
    let ret_block = builder.create_block();
    builder.append_block_params_for_function_params(entry_block);
    builder.switch_to_block(entry_block);
    builder.seal_block(entry_block);

    let &[frame_ptr, host_ptr] = builder.block_params(entry_block) else {
        return Err(JitError::Cranelift("内核入口函数参数数量不为 2".to_owned()));
    };

    // 入口守卫：将 `frames` 钳制至 `0..=64`，若为 `0` 则立即返回。
    let raw_frames = builder
        .ins()
        .load(types::I32, MEM_FLAGS, frame_ptr, off.frames);
    let max_frames = builder.ins().iconst(types::I32, DEFAULT_BLOCK_SIZE as i64);
    let clamped = builder.ins().umin(raw_frames, max_frames);
    let is_zero = builder.ins().icmp_imm(IntCC::Equal, clamped, 0);
    builder.ins().brif(is_zero, ret_block, &[], body_block, &[]);

    builder.switch_to_block(ret_block);
    builder.seal_block(ret_block);
    builder.ins().return_(&[]);

    builder.switch_to_block(body_block);
    builder.seal_block(body_block);

    let frames_ptr = if ptr_ty == types::I32 {
        clamped
    } else {
        builder.ins().uextend(ptr_ty, clamped)
    };
    let frames_bytes = builder.ins().ishl_imm(frames_ptr, 2);

    let any_smooth = builder
        .ins()
        .load(types::I8, MEM_FLAGS, frame_ptr, off.any_smoothing);
    let param_is_scalar = builder.ins().icmp_imm(IntCC::Equal, any_smooth, 0);
    let zero_i8 = builder.ins().iconst(types::I8, 0);
    let one_i8 = builder.ins().iconst(types::I8, 1);
    let param_scalar_flag = builder.ins().select(param_is_scalar, one_i8, zero_i8);
    let four = builder.ins().iconst(ptr_ty, 4);
    let param_count_bytes = builder.ins().select(param_is_scalar, four, frames_bytes);

    let load_ptr =
        |b: &mut FunctionBuilder<'_>, disp: i32| b.ins().load(ptr_ty, MEM_FLAGS, frame_ptr, disp);
    let load_u8 = |b: &mut FunctionBuilder<'_>, disp: i32| {
        b.ins().load(types::I8, MEM_FLAGS, frame_ptr, disp)
    };

    Ok(LowerCtx {
        validated,
        offsets: off,
        ptr_ty,
        frame_ptr,
        host_ptr,
        eval_instr_ref,
        slots_ptr: load_ptr(builder, off.slots_ptr),
        flags_ptr: load_ptr(builder, off.is_scalar_ptr),
        params_ptr: load_ptr(builder, off.params_ptr),
        params_scalar_ptr: load_ptr(builder, off.params_scalar_ptr),
        audio_in_left: load_ptr(builder, off.audio_in_left),
        audio_in_right: load_ptr(builder, off.audio_in_right),
        sidechain_in_left: load_ptr(builder, off.sidechain_in_left),
        sidechain_in_right: load_ptr(builder, off.sidechain_in_right),
        midi_cc_ptr: load_ptr(builder, off.midi_cc),
        frames_bytes,
        param_is_scalar,
        param_scalar_flag,
        param_count_bytes,
        has_audio_in: load_u8(builder, off.has_audio_in),
        has_sidechain_in: load_u8(builder, off.has_sidechain_in),
        has_note: load_u8(builder, off.has_note),
        scalar_hints: vec![ScalarHint::Dynamic; validated.value_table_len],
    })
}

/// 将已校验的 `CompiledGraph` 降级为完整的 Cranelift IR 函数体。
pub(crate) fn lower_graph(
    compiled: &CompiledGraph,
    validated: &ValidatedGraph,
    ptr_ty: Type,
    eval_instr_ref: FuncRef,
    func: &mut Function,
    fn_builder_ctx: &mut FunctionBuilderContext,
) -> Result<(), JitError> {
    let mut builder = FunctionBuilder::new(func, fn_builder_ctx);
    let mut ctx = init_lower_ctx(validated, ptr_ty, eval_instr_ref, &mut builder)?;

    for (idx, instr) in compiled.instructions.iter().enumerate() {
        let hint = lower_instr(&mut ctx, &mut builder, idx as u32, instr);
        ctx.scalar_hints[instr.result.index()] = hint;
    }

    builder.ins().return_(&[]);
    builder.finalize();
    Ok(())
}
