use std::collections::HashMap;

use crate::DspError;
use crate::ir::{EvalRate, IrInstr, IrOp, RepeatRegion, StructuredStmt, ValId, ValType};

/// 编译展开后允许的最大平坦指令数，避免极端嵌套重复区导致实时预算失控。
pub(crate) const MAX_COMPILED_INSTRS: usize = 16_384;

/// 将包含结构化 `RepeatRegion` 的语句序列静态展开为单一平坦 SSA 指令序列。
///
/// 每次迭代都会为循环体内指令分配全新 `ValId`（后续布局阶段也会为有状态节点分配独立状态槽），
/// 并自动将本次迭代的携带槽出口绑定到下一次迭代的入口。
pub(crate) fn unroll_structured(
    stmts: &[StructuredStmt],
    output_val: ValId,
) -> Result<(Vec<IrInstr>, ValId), DspError> {
    let mut ctx = UnrollCtx {
        flat: Vec::with_capacity(stmts.len().saturating_mul(2)),
        next_val: 0,
        val_map: HashMap::new(),
    };
    ctx.unroll_block(stmts)?;
    let mapped_output = ctx.resolve(output_val);
    Ok((ctx.flat, mapped_output))
}

struct UnrollCtx {
    flat: Vec<IrInstr>,
    next_val: u32,
    val_map: HashMap<ValId, ValId>,
}

impl UnrollCtx {
    fn alloc_val(&mut self) -> ValId {
        let id = ValId(self.next_val);
        self.next_val += 1;
        id
    }

    fn resolve(&self, id: ValId) -> ValId {
        self.val_map.get(&id).copied().unwrap_or(id)
    }

    fn check_budget(&self) -> Result<(), DspError> {
        if self.flat.len() >= MAX_COMPILED_INSTRS {
            return Err(DspError::ProgramTooLarge {
                instructions: self.flat.len() + 1,
                limit: MAX_COMPILED_INSTRS,
            });
        }
        Ok(())
    }

    fn unroll_block(&mut self, stmts: &[StructuredStmt]) -> Result<(), DspError> {
        for stmt in stmts {
            match stmt {
                StructuredStmt::Instr(instr) => self.emit_instr(instr)?,
                StructuredStmt::Repeat(region) => self.unroll_repeat(region)?,
            }
        }
        Ok(())
    }

    fn emit_instr(&mut self, instr: &IrInstr) -> Result<(), DspError> {
        self.check_budget()?;
        let mut op = instr.op.clone();
        op.remap_operands(|operand| self.resolve(operand));
        let fresh = self.alloc_val();
        self.val_map.insert(instr.result, fresh);
        self.flat.push(IrInstr {
            result: fresh,
            val_type: instr.val_type,
            rate: instr.rate,
            op,
        });
        Ok(())
    }

    fn unroll_repeat(&mut self, region: &RepeatRegion) -> Result<(), DspError> {
        let mut current_carries: Vec<ValId> = region
            .carries
            .iter()
            .map(|carry| self.resolve(carry.init_val))
            .collect();

        for iter_idx in 0..region.iterations {
            self.check_budget()?;
            let iter_const = self.alloc_val();
            self.flat.push(IrInstr {
                result: iter_const,
                val_type: ValType::Scalar,
                rate: EvalRate::Scalar,
                op: IrOp::Const(iter_idx as f32),
            });
            self.val_map.insert(region.iter_val, iter_const);

            for (carry, &val) in region.carries.iter().zip(&current_carries) {
                self.val_map.insert(carry.entry_val, val);
            }

            self.unroll_block(&region.body)?;

            for (slot_idx, carry) in region.carries.iter().enumerate() {
                current_carries[slot_idx] = self.resolve(carry.next_val);
            }
        }

        for (carry, &final_val) in region.carries.iter().zip(&current_carries) {
            // 直接将重复区出口携带槽映射为最终迭代值，避免冗余拷贝指令。
            self.val_map.insert(carry.exit_val, final_val);
        }
        Ok(())
    }
}
