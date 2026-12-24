//! 降级前的 `CompiledGraph` 静态安全校验（索引、偏移、拓扑顺序、通道类型与状态槽边界）。

use aurtrack_dsp::jit_abi::SLOT_STRIDE_BYTES;
use aurtrack_dsp::{CompiledGraph, IrInstr, IrOp, StateLayout, ValId, ValType};

use crate::error::JitError;

/// 通过静态校验后的 SSA 值字节偏移表（按 `ValId.index()` 索引）。
pub(crate) struct ValidatedGraph {
    /// 每个 SSA 值在 `slots_ptr` 中的起始字节偏移（`slot * SLOT_STRIDE_BYTES`）。
    pub(crate) slot_byte_offsets: Vec<i32>,
    /// 标量标志数组所需长度（等于最大已校验 `ValId + 1`）。
    pub(crate) value_table_len: usize,
}

impl ValidatedGraph {
    #[inline]
    pub(crate) fn slot_offset(&self, id: ValId) -> i32 {
        self.slot_byte_offsets[id.index()]
    }
}

/// 在降级前静态校验 `CompiledGraph` 的全部索引、偏移、拓扑顺序、通道类型、参数与状态槽边界。
pub(crate) fn validate_graph(compiled: &CompiledGraph) -> Result<ValidatedGraph, JitError> {
    if compiled.instructions.len() > u32::MAX as usize {
        return Err(JitError::InvalidGraph("指令数量超出 u32 上限".to_owned()));
    }
    let total_slots = compiled.total_buffer_slots();
    let max_slots = (i32::MAX as usize) / SLOT_STRIDE_BYTES;
    if total_slots > max_slots {
        return Err(JitError::InvalidGraph(format!(
            "缓冲槽总数 {total_slots} 超出 32 位字节偏移上限 {max_slots}"
        )));
    }
    let param_count = compiled.parameters.len();
    if param_count > max_slots {
        return Err(JitError::InvalidGraph(format!(
            "参数数量 {param_count} 超出 32 位字节偏移上限 {max_slots}"
        )));
    }

    // 先通过 `compiled.val_offset` 确认所有结果与输出 `ValId` 均在真实 `val_offsets` 范围内，
    // 防止异常 `ValId(u32::MAX)` 触发超大元数据表分配。
    let out_off = compiled.val_offset(compiled.output).ok_or_else(|| {
        JitError::InvalidGraph(format!("输出 ValId({}) 缺少槽位偏移", compiled.output.0))
    })?;
    let mut max_val_id = compiled.output.index();
    for (idx, instr) in compiled.instructions.iter().enumerate() {
        let dst = instr.result;
        if compiled.val_offset(dst).is_none() {
            return Err(JitError::InvalidGraph(format!(
                "指令 {idx} 的结果 ValId({}) 缺少槽位偏移",
                dst.0
            )));
        }
        max_val_id = max_val_id.max(dst.index());
    }

    let table_len = max_val_id + 1;
    let mut slot_byte_offsets = vec![0_i32; table_len];
    let mut slot_ends = vec![0_usize; table_len];
    let mut val_types = vec![None; table_len];

    for (idx, instr) in compiled.instructions.iter().enumerate() {
        validate_single_instr(
            compiled,
            idx,
            instr,
            total_slots,
            param_count,
            &mut slot_byte_offsets,
            &mut slot_ends,
            &mut val_types,
        )?;
    }

    if !compiled.instructions.is_empty() && out_off.saturating_add(2) > total_slots {
        return Err(JitError::InvalidGraph(format!(
            "输出 ValId({}) 的立体声槽位越界（offset={out_off}, total={total_slots}）",
            compiled.output.0
        )));
    }

    Ok(ValidatedGraph {
        slot_byte_offsets,
        value_table_len: table_len,
    })
}

#[allow(clippy::too_many_arguments)]
fn validate_single_instr(
    compiled: &CompiledGraph,
    idx: usize,
    instr: &IrInstr,
    total_slots: usize,
    param_count: usize,
    slot_byte_offsets: &mut [i32],
    slot_ends: &mut [usize],
    val_types: &mut [Option<ValType>],
) -> Result<(), JitError> {
    let dst = instr.result;
    if i32::try_from(dst.0).is_err() {
        return Err(JitError::InvalidGraph(format!(
            "指令 {idx} 的结果 ValId({}) 超出 i32 偏移上限",
            dst.0
        )));
    }
    let dst_off = compiled.val_offset(dst).ok_or_else(|| {
        JitError::InvalidGraph(format!("指令 {idx} 的结果 ValId({}) 缺少槽位偏移", dst.0))
    })?;
    let needed = instr.val_type.buffer_slots();
    let dst_end = dst_off
        .checked_add(needed)
        .ok_or_else(|| JitError::InvalidGraph(format!("指令 {idx} 的槽位结束偏移溢出")))?;
    if dst_end > total_slots {
        return Err(JitError::InvalidGraph(format!(
            "指令 {idx} 的槽位范围 [{dst_off}, {dst_end}) 越界（总数 {total_slots}）"
        )));
    }

    validate_instr_operands(idx, instr, dst_off, slot_ends, val_types)?;
    validate_instr_side_indices(idx, instr, param_count, compiled.state_layout)?;

    slot_byte_offsets[dst.index()] = (dst_off * SLOT_STRIDE_BYTES) as i32;
    slot_ends[dst.index()] = dst_end;
    val_types[dst.index()] = Some(instr.val_type);
    Ok(())
}

fn validate_instr_operands(
    idx: usize,
    instr: &IrInstr,
    dst_off: usize,
    slot_ends: &[usize],
    val_types: &[Option<ValType>],
) -> Result<(), JitError> {
    let mut err: Option<JitError> = None;
    instr.op.visit_operands(|op_id| {
        if err.is_some() {
            return;
        }
        let op_idx = op_id.index();
        if op_idx >= val_types.len() || val_types[op_idx].is_none() {
            err = Some(JitError::InvalidGraph(format!(
                "指令 {idx} 引用了尚未定义的 ValId({})",
                op_id.0
            )));
            return;
        }
        if slot_ends[op_idx] > dst_off {
            err = Some(JitError::InvalidGraph(format!(
                "指令 {idx} 的操作数 ValId({}) 槽位与目标重叠或乱序",
                op_id.0
            )));
        }
    });
    if let Some(error) = err {
        return Err(error);
    }

    let check_type = |id: ValId, expected: ValType| -> Result<(), JitError> {
        if val_types[id.index()] != Some(expected) {
            return Err(JitError::InvalidGraph(format!(
                "指令 {idx} 的操作数 ValId({}) 期望类型为 {expected:?}",
                id.0
            )));
        }
        Ok(())
    };
    match &instr.op {
        IrOp::Copy(src) => check_type(*src, instr.val_type)?,
        IrOp::MidiCcInput { cc } => check_type(*cc, ValType::Scalar)?,
        IrOp::CompressorStereo {
            audio, sidechain, ..
        }
        | IrOp::Gate {
            audio, sidechain, ..
        } => {
            check_type(*audio, ValType::Stereo)?;
            if let Some(sc) = sidechain {
                check_type(*sc, ValType::Stereo)?;
            }
        },
        IrOp::Limiter { audio, .. }
        | IrOp::Bitcrush { audio, .. }
        | IrOp::DelayStereo { audio, .. }
        | IrOp::StereoGain { audio, .. }
        | IrOp::StereoWidth { audio, .. }
        | IrOp::StereoSplitLeft { audio }
        | IrOp::StereoSplitRight { audio } => check_type(*audio, ValType::Stereo)?,
        IrOp::StereoMix { inputs } => {
            for &id in inputs {
                check_type(id, ValType::Stereo)?;
            }
        },
        _ => {},
    }
    Ok(())
}

fn validate_instr_side_indices(
    idx: usize,
    instr: &IrInstr,
    param_count: usize,
    layout: StateLayout,
) -> Result<(), JitError> {
    let check_state = |slot: u32, cap: usize, kind: &str| -> Result<(), JitError> {
        if (slot as usize) >= cap {
            return Err(JitError::InvalidGraph(format!(
                "指令 {idx} 的 {kind} 状态槽 {slot} 越界（容量 {cap}）"
            )));
        }
        Ok(())
    };
    let check_stereo = || -> Result<(), JitError> {
        if instr.val_type != ValType::Stereo {
            return Err(JitError::InvalidGraph(format!(
                "指令 {idx} 期望立体声结果类型，实际为 {:?}",
                instr.val_type
            )));
        }
        Ok(())
    };
    match instr.op {
        IrOp::LoadParam(pid) if (pid as usize) >= param_count => Err(JitError::InvalidGraph(
            format!("指令 {idx} 的参数编号 {pid} 越界（总数 {param_count}）"),
        )),
        IrOp::OscTone { state_slot, .. } => check_state(state_slot, layout.osc_tones, "OscTone"),
        IrOp::OscNoise { state_slot, .. } => check_state(state_slot, layout.osc_noises, "OscNoise"),
        IrOp::EnvAdsr { state_slot, .. } => check_state(state_slot, layout.adsrs, "EnvAdsr"),
        IrOp::EnvFollower { state_slot, .. } => {
            check_state(state_slot, layout.env_followers, "EnvFollower")
        },
        IrOp::Biquad { state_slot, .. } => check_state(state_slot, layout.biquads, "Biquad"),
        IrOp::CompressorStereo { state_slot, .. } => {
            check_stereo()?;
            check_state(state_slot, layout.compressors, "CompressorStereo")
        },
        IrOp::Limiter { state_slot, .. } => {
            check_stereo()?;
            check_state(state_slot, layout.limiters, "Limiter")
        },
        IrOp::Gate { state_slot, .. } => {
            check_stereo()?;
            check_state(state_slot, layout.gates, "Gate")
        },
        IrOp::Bitcrush { state_slot, .. } => {
            check_stereo()?;
            check_state(state_slot, layout.bitcrushers, "Bitcrush")
        },
        IrOp::DelayStereo { state_slot, .. } => {
            check_stereo()?;
            check_state(state_slot, layout.delays, "DelayStereo")
        },
        IrOp::BufferSample { state_slot, .. } => {
            check_stereo()?;
            check_state(state_slot, layout.samplers, "BufferSample")
        },
        IrOp::ZeroStereo
        | IrOp::AudioInput
        | IrOp::SidechainInput
        | IrOp::StereoPan { .. }
        | IrOp::StereoGain { .. }
        | IrOp::StereoWidth { .. }
        | IrOp::StereoFromMono { .. }
        | IrOp::StereoMix { .. } => check_stereo(),
        IrOp::PitchBendInput | IrOp::MidiCcInput { .. } => {
            if instr.val_type != ValType::Scalar {
                return Err(JitError::InvalidGraph(format!(
                    "指令 {idx} 期望标量结果类型，实际为 {:?}",
                    instr.val_type
                )));
            }
            Ok(())
        },
        _ => Ok(()),
    }
}
