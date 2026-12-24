use std::collections::{HashMap, HashSet};

use crate::ir::{BinaryOp, IrInstr, IrOp, NoteField, OptimizationStats, UnaryOp, ValId};
use crate::math::{eval_binary, eval_clamp, eval_map_range, eval_unary, sanitize_f32};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CseKey {
    Const(u32),
    ZeroStereo,
    AudioInput,
    SidechainInput,
    PitchBendInput,
    MidiCcInput(ValId),
    LoadParam(u32),
    NoteField(NoteField),
    Unary(UnaryOp, ValId),
    Binary(BinaryOp, ValId, ValId),
    Clamp(ValId, ValId, ValId),
    MapRange(ValId, ValId, ValId, ValId, ValId),
    Select(ValId, ValId, ValId),
    StereoPan(ValId, ValId),
    StereoGain(ValId, ValId),
    StereoWidth(ValId, ValId),
    StereoFromMono(ValId),
    StereoSplitLeft(ValId),
    StereoSplitRight(ValId),
    StereoMix(Vec<ValId>),
}

enum Simplified {
    Alias(ValId),
    Op(IrOp),
}

/// 拓扑前向执行拷贝传播、常量折叠、代数恒等式化简与公共子表达式消除（CSE）。
pub(super) fn fold_and_cse(
    instrs: Vec<IrInstr>,
    output: ValId,
    stats: &mut OptimizationStats,
) -> (Vec<IrInstr>, ValId) {
    let mut alias: HashMap<ValId, ValId> = HashMap::new();
    let mut consts: HashMap<ValId, f32> = HashMap::new();
    let mut zero_stereos: HashSet<ValId> = HashSet::new();
    let mut cse_table: HashMap<CseKey, ValId> = HashMap::new();
    let mut out = Vec::with_capacity(instrs.len());

    for mut instr in instrs {
        instr.op.remap_operands(|id| resolve_alias(&alias, id));

        let op = match simplify_op(instr.op, &consts, &zero_stereos, stats) {
            Simplified::Alias(target) => {
                alias.insert(instr.result, target);
                continue;
            },
            Simplified::Op(op) => op,
        };

        if let Some(key) = make_cse_key(&op) {
            if let Some(&existing) = cse_table.get(&key) {
                alias.insert(instr.result, existing);
                stats.cse_eliminated += 1;
                continue;
            }
            cse_table.insert(key, instr.result);
        }

        match op {
            IrOp::Const(val) => {
                consts.insert(instr.result, sanitize_f32(val));
            },
            IrOp::ZeroStereo => {
                zero_stereos.insert(instr.result);
            },
            _ => {},
        }

        instr.op = op;
        out.push(instr);
    }

    let final_out = resolve_alias(&alias, output);
    (out, final_out)
}

fn resolve_alias(alias: &HashMap<ValId, ValId>, mut id: ValId) -> ValId {
    while let Some(&next) = alias.get(&id) {
        if next == id {
            break;
        }
        id = next;
    }
    id
}

fn is_zero_const(consts: &HashMap<ValId, f32>, id: ValId) -> bool {
    consts
        .get(&id)
        .is_some_and(|&v| v.to_bits() == 0.0_f32.to_bits() || v.to_bits() == (-0.0_f32).to_bits())
}

fn is_one_const(consts: &HashMap<ValId, f32>, id: ValId) -> bool {
    consts
        .get(&id)
        .is_some_and(|&v| v.to_bits() == 1.0_f32.to_bits())
}

fn canonical_f32_bits(value: f32) -> u32 {
    let clean = sanitize_f32(value);
    if clean.to_bits() == (-0.0_f32).to_bits() {
        0.0_f32.to_bits()
    } else {
        clean.to_bits()
    }
}

fn simplify_op(
    op: IrOp,
    consts: &HashMap<ValId, f32>,
    zero_stereos: &HashSet<ValId>,
    stats: &mut OptimizationStats,
) -> Simplified {
    match op {
        IrOp::Copy(src) => Simplified::Alias(src),
        IrOp::Unary { op: unary, x } => {
            if let Some(&cx) = consts.get(&x) {
                stats.const_folded += 1;
                Simplified::Op(IrOp::Const(eval_unary(unary, cx)))
            } else {
                Simplified::Op(IrOp::Unary { op: unary, x })
            }
        },
        IrOp::Binary { op: bin, a, b } => simplify_binary(bin, a, b, consts, stats),
        IrOp::Clamp { value, min, max } => {
            if let (Some(&cv), Some(&lo), Some(&hi)) =
                (consts.get(&value), consts.get(&min), consts.get(&max))
            {
                stats.const_folded += 1;
                Simplified::Op(IrOp::Const(eval_clamp(cv, lo, hi)))
            } else {
                Simplified::Op(IrOp::Clamp { value, min, max })
            }
        },
        IrOp::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
        } => {
            if let (Some(&cv), Some(&src_lo), Some(&src_hi), Some(&dst_lo), Some(&dst_hi)) = (
                consts.get(&value),
                consts.get(&from_min),
                consts.get(&from_max),
                consts.get(&to_min),
                consts.get(&to_max),
            ) {
                stats.const_folded += 1;
                Simplified::Op(IrOp::Const(eval_map_range(
                    cv, src_lo, src_hi, dst_lo, dst_hi,
                )))
            } else {
                Simplified::Op(IrOp::MapRange {
                    value,
                    from_min,
                    from_max,
                    to_min,
                    to_max,
                })
            }
        },
        IrOp::Select {
            condition,
            when_true,
            when_false,
        } => {
            if let Some(&cond) = consts.get(&condition) {
                stats.const_folded += 1;
                Simplified::Alias(if cond > 0.0 { when_true } else { when_false })
            } else {
                Simplified::Op(IrOp::Select {
                    condition,
                    when_true,
                    when_false,
                })
            }
        },
        stereo_or_other => simplify_stereo_op(stereo_or_other, consts, zero_stereos, stats),
    }
}

fn simplify_stereo_op(
    op: IrOp,
    consts: &HashMap<ValId, f32>,
    zero_stereos: &HashSet<ValId>,
    stats: &mut OptimizationStats,
) -> Simplified {
    match op {
        IrOp::StereoGain { audio, gain } => {
            if zero_stereos.contains(&audio) || consts.get(&gain).is_some_and(|&g| g <= 0.0) {
                stats.const_folded += 1;
                Simplified::Op(IrOp::ZeroStereo)
            } else if is_one_const(consts, gain) {
                stats.const_folded += 1;
                Simplified::Alias(audio)
            } else {
                Simplified::Op(IrOp::StereoGain { audio, gain })
            }
        },
        IrOp::StereoWidth { audio, width } => {
            if zero_stereos.contains(&audio) {
                stats.const_folded += 1;
                Simplified::Op(IrOp::ZeroStereo)
            } else if is_one_const(consts, width) {
                stats.const_folded += 1;
                Simplified::Alias(audio)
            } else {
                Simplified::Op(IrOp::StereoWidth { audio, width })
            }
        },
        IrOp::StereoMix { inputs } => {
            let non_zero: Vec<ValId> = inputs
                .into_iter()
                .filter(|id| !zero_stereos.contains(id))
                .collect();
            match non_zero.as_slice() {
                [] => {
                    stats.const_folded += 1;
                    Simplified::Op(IrOp::ZeroStereo)
                },
                [only] => {
                    stats.const_folded += 1;
                    Simplified::Alias(*only)
                },
                _ => Simplified::Op(IrOp::StereoMix { inputs: non_zero }),
            }
        },
        IrOp::StereoSplitLeft { audio } | IrOp::StereoSplitRight { audio }
            if zero_stereos.contains(&audio) =>
        {
            stats.const_folded += 1;
            Simplified::Op(IrOp::Const(0.0))
        },
        other => Simplified::Op(other),
    }
}

fn simplify_binary(
    op: BinaryOp,
    a: ValId,
    b: ValId,
    consts: &HashMap<ValId, f32>,
    stats: &mut OptimizationStats,
) -> Simplified {
    if let (Some(&ca), Some(&cb)) = (consts.get(&a), consts.get(&b)) {
        stats.const_folded += 1;
        return Simplified::Op(IrOp::Const(eval_binary(op, ca, cb)));
    }

    match op {
        BinaryOp::Add => {
            if is_zero_const(consts, a) {
                stats.const_folded += 1;
                return Simplified::Alias(b);
            }
            if is_zero_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Alias(a);
            }
        },
        BinaryOp::Sub => {
            if is_zero_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Alias(a);
            }
        },
        BinaryOp::Mul => {
            if is_zero_const(consts, a) || is_zero_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Op(IrOp::Const(0.0));
            }
            if is_one_const(consts, a) {
                stats.const_folded += 1;
                return Simplified::Alias(b);
            }
            if is_one_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Alias(a);
            }
        },
        BinaryOp::Div => {
            if is_zero_const(consts, a) || is_zero_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Op(IrOp::Const(0.0));
            }
            if is_one_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Alias(a);
            }
        },
        BinaryOp::Pow => {
            if is_one_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Alias(a);
            }
            if is_zero_const(consts, b) {
                stats.const_folded += 1;
                return Simplified::Op(IrOp::Const(1.0));
            }
        },
    }
    Simplified::Op(IrOp::Binary { op, a, b })
}

fn make_cse_key(op: &IrOp) -> Option<CseKey> {
    match op {
        IrOp::Const(val) => Some(CseKey::Const(canonical_f32_bits(*val))),
        IrOp::ZeroStereo => Some(CseKey::ZeroStereo),
        IrOp::AudioInput => Some(CseKey::AudioInput),
        IrOp::SidechainInput => Some(CseKey::SidechainInput),
        IrOp::PitchBendInput => Some(CseKey::PitchBendInput),
        IrOp::MidiCcInput { cc } => Some(CseKey::MidiCcInput(*cc)),
        IrOp::LoadParam(id) => Some(CseKey::LoadParam(*id)),
        IrOp::NoteField(field) => Some(CseKey::NoteField(*field)),
        IrOp::Unary { op, x } => Some(CseKey::Unary(*op, *x)),
        IrOp::Binary { op, a, b } => {
            let (lhs, rhs) = if op.is_commutative() && b < a {
                (*b, *a)
            } else {
                (*a, *b)
            };
            Some(CseKey::Binary(*op, lhs, rhs))
        },
        IrOp::Clamp { value, min, max } => Some(CseKey::Clamp(*value, *min, *max)),
        IrOp::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
        } => Some(CseKey::MapRange(
            *value, *from_min, *from_max, *to_min, *to_max,
        )),
        IrOp::Select {
            condition,
            when_true,
            when_false,
        } => Some(CseKey::Select(*condition, *when_true, *when_false)),
        IrOp::StereoPan { audio, pan } => Some(CseKey::StereoPan(*audio, *pan)),
        IrOp::StereoGain { audio, gain } => Some(CseKey::StereoGain(*audio, *gain)),
        IrOp::StereoWidth { audio, width } => Some(CseKey::StereoWidth(*audio, *width)),
        IrOp::StereoFromMono { audio } => Some(CseKey::StereoFromMono(*audio)),
        IrOp::StereoSplitLeft { audio } => Some(CseKey::StereoSplitLeft(*audio)),
        IrOp::StereoSplitRight { audio } => Some(CseKey::StereoSplitRight(*audio)),
        IrOp::StereoMix { inputs } => {
            let mut sorted = inputs.clone();
            sorted.sort_unstable();
            Some(CseKey::StereoMix(sorted))
        },
        _ => None,
    }
}
