mod simplify;

use std::collections::{HashMap, HashSet};

use self::simplify::fold_and_cse;
use crate::ir::{
    CompileOptions, EvalRate, IrInstr, IrOp, NoteField, OptimizationStats, StateLayout,
    StructuredStmt, ValId,
};

/// 优化与紧凑重排后的最终平坦指令与布局产物。
pub(crate) struct FinalizedIr {
    pub(crate) instructions: Vec<IrInstr>,
    pub(crate) output: ValId,
    pub(crate) state_layout: StateLayout,
    pub(crate) val_offsets: Vec<usize>,
    pub(crate) total_buffer_slots: usize,
}

/// 自底向上对所有 `RepeatZone` 执行循环不变式提升（LICM）。
///
/// 任何不依赖 `iteration` 与携带槽的纯计算指令都会被提升到重复区之前仅计算一次，
/// 显著降低 `preset.piano.transparent` 等多泛音循环的运行期重复计算量。
pub(crate) fn hoist_repeat_invariants(
    stmts: &mut Vec<StructuredStmt>,
    stats: &mut OptimizationStats,
) {
    let original = std::mem::take(stmts);
    let mut rebuilt = Vec::with_capacity(original.len());

    for stmt in original {
        match stmt {
            StructuredStmt::Instr(instr) => rebuilt.push(StructuredStmt::Instr(instr)),
            StructuredStmt::Repeat(mut region) => {
                // 先对内层嵌套重复区执行提升，使内层提升出的指令也可继续向外层提升。
                hoist_repeat_invariants(&mut region.body, stats);

                let mut variant: HashSet<ValId> = HashSet::new();
                variant.insert(region.iter_val);
                for carry in &region.carries {
                    variant.insert(carry.entry_val);
                }

                let mut hoisted = Vec::new();
                let mut kept = Vec::with_capacity(region.body.len());

                for body_stmt in region.body {
                    match body_stmt {
                        StructuredStmt::Instr(instr) => {
                            let mut depends_on_loop = !instr.op.is_pure();
                            instr.op.visit_operands(|operand| {
                                if variant.contains(&operand) {
                                    depends_on_loop = true;
                                }
                            });
                            if depends_on_loop {
                                variant.insert(instr.result);
                                kept.push(StructuredStmt::Instr(instr));
                            } else {
                                stats.licm_hoisted += 1;
                                hoisted.push(StructuredStmt::Instr(instr));
                            }
                        },
                        StructuredStmt::Repeat(inner) => {
                            for carry in &inner.carries {
                                variant.insert(carry.exit_val);
                            }
                            kept.push(StructuredStmt::Repeat(inner));
                        },
                    }
                }

                rebuilt.extend(hoisted);
                region.body = kept;
                rebuilt.push(StructuredStmt::Repeat(region));
            },
        }
    }

    *stmts = rebuilt;
}

/// 对展开后的平坦 SSA 指令执行常量折叠、CSE、DCE、紧凑重排、状态槽分配与标量速率提升。
pub(crate) fn finalize_flat_ir(
    mut instrs: Vec<IrInstr>,
    mut output: ValId,
    options: CompileOptions,
    stats: &mut OptimizationStats,
) -> FinalizedIr {
    if options.optimize {
        let (folded, folded_out) = fold_and_cse(instrs, output, stats);
        let (live, live_out) = eliminate_dead_code(folded, folded_out, stats);
        instrs = live;
        output = live_out;
    }

    compact_and_assign_layout(instrs, output, options.enable_scalar_promotion, stats)
}

fn eliminate_dead_code(
    instrs: Vec<IrInstr>,
    output: ValId,
    stats: &mut OptimizationStats,
) -> (Vec<IrInstr>, ValId) {
    let mut def_index: HashMap<ValId, usize> = HashMap::with_capacity(instrs.len());
    for (idx, instr) in instrs.iter().enumerate() {
        def_index.insert(instr.result, idx);
    }

    let mut live = vec![false; instrs.len()];
    let mut stack = vec![output];
    while let Some(val_id) = stack.pop() {
        if let Some(&idx) = def_index.get(&val_id)
            && !live[idx]
        {
            live[idx] = true;
            instrs[idx].op.visit_operands(|op_id| stack.push(op_id));
        }
    }

    let before = instrs.len();
    let kept: Vec<IrInstr> = instrs
        .into_iter()
        .enumerate()
        .filter_map(|(idx, instr)| live[idx].then_some(instr))
        .collect();
    stats.dce_removed += before.saturating_sub(kept.len());
    (kept, output)
}

fn compact_and_assign_layout(
    instrs: Vec<IrInstr>,
    output: ValId,
    promote_scalars: bool,
    stats: &mut OptimizationStats,
) -> FinalizedIr {
    let mut id_map: HashMap<ValId, ValId> = HashMap::with_capacity(instrs.len());
    let mut val_offsets = Vec::with_capacity(instrs.len());
    let mut rates = Vec::with_capacity(instrs.len());
    let mut total_buffer_slots = 0usize;
    let mut layout = StateLayout::default();
    let mut compacted = Vec::with_capacity(instrs.len());

    for (new_idx, mut instr) in instrs.into_iter().enumerate() {
        let new_id = ValId(new_idx as u32);
        id_map.insert(instr.result, new_id);
        instr.result = new_id;
        instr
            .op
            .remap_operands(|old| id_map.get(&old).copied().unwrap_or(old));

        assign_state_slot(&mut instr.op, &mut layout);
        let rate = if promote_scalars {
            compute_eval_rate(&instr.op, &rates, stats)
        } else {
            EvalRate::Audio
        };
        instr.rate = rate;
        rates.push(rate);

        val_offsets.push(total_buffer_slots);
        total_buffer_slots += instr.val_type.buffer_slots();
        compacted.push(instr);
    }

    let final_output = id_map.get(&output).copied().unwrap_or(ValId(0));
    FinalizedIr {
        instructions: compacted,
        output: final_output,
        state_layout: layout,
        val_offsets,
        total_buffer_slots,
    }
}

fn assign_state_slot(op: &mut IrOp, layout: &mut StateLayout) {
    match op {
        IrOp::OscTone { state_slot, .. } => {
            *state_slot = layout.osc_tones as u32;
            layout.osc_tones += 1;
        },
        IrOp::OscNoise { state_slot, .. } => {
            *state_slot = layout.osc_noises as u32;
            layout.osc_noises += 1;
        },
        IrOp::EnvAdsr { state_slot, .. } => {
            *state_slot = layout.adsrs as u32;
            layout.adsrs += 1;
        },
        IrOp::EnvFollower { state_slot, .. } => {
            *state_slot = layout.env_followers as u32;
            layout.env_followers += 1;
        },
        IrOp::Biquad { state_slot, .. } => {
            *state_slot = layout.biquads as u32;
            layout.biquads += 1;
        },
        IrOp::CompressorStereo { state_slot, .. } => {
            *state_slot = layout.compressors as u32;
            layout.compressors += 1;
        },
        IrOp::Limiter { state_slot, .. } => {
            *state_slot = layout.limiters as u32;
            layout.limiters += 1;
        },
        IrOp::Gate { state_slot, .. } => {
            *state_slot = layout.gates as u32;
            layout.gates += 1;
        },
        IrOp::Bitcrush { state_slot, .. } => {
            *state_slot = layout.bitcrushers as u32;
            layout.bitcrushers += 1;
        },
        IrOp::DelayStereo { state_slot, .. } => {
            *state_slot = layout.delays as u32;
            layout.delays += 1;
        },
        IrOp::BufferSample { state_slot, .. } => {
            *state_slot = layout.samplers as u32;
            layout.samplers += 1;
        },
        _ => {},
    }
}

fn compute_eval_rate(op: &IrOp, rates: &[EvalRate], stats: &mut OptimizationStats) -> EvalRate {
    match op {
        IrOp::Const(_)
        | IrOp::ZeroStereo
        | IrOp::PitchBendInput
        | IrOp::NoteField(
            NoteField::PitchHz | NoteField::Velocity | NoteField::Gate | NoteField::NoteIndex,
        ) => EvalRate::Scalar,
        IrOp::LoadParam(_) => EvalRate::ParamScalar,
        IrOp::AudioInput
        | IrOp::SidechainInput
        | IrOp::NoteField(NoteField::Time)
        | IrOp::OscTone { .. }
        | IrOp::OscNoise { .. }
        | IrOp::EnvAdsr { .. }
        | IrOp::EnvFollower { .. }
        | IrOp::Biquad { .. }
        | IrOp::CompressorStereo { .. }
        | IrOp::Limiter { .. }
        | IrOp::Gate { .. }
        | IrOp::Bitcrush { .. }
        | IrOp::DelayStereo { .. }
        | IrOp::BufferSample { .. } => EvalRate::Audio,
        pure_compute => {
            let mut max_rate = EvalRate::Scalar;
            pure_compute.visit_operands(|operand| {
                if let Some(&r) = rates.get(operand.index()) {
                    max_rate = max_rate.max(r);
                }
            });
            if max_rate != EvalRate::Audio {
                stats.scalar_promoted += 1;
            }
            max_rate
        },
    }
}
