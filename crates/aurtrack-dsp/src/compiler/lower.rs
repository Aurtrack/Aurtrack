use std::collections::BTreeMap;

use aurtrack_core::NodeId;
use aurtrack_graph::{Node, node_types};

use super::lower_dsp::{lower_routing_node, lower_signal_node};
use super::{IncomingMap, IrBuilder, PortValue};
use crate::DspError;
use crate::ir::{BinaryOp, IrOp, NoteField, StructuredStmt, UnaryOp, ValId, ValType};

/// 单个作用域内用于降级原语节点的可变上下文视图。
pub(super) struct LowerCtx<'a, 's> {
    pub(super) builder: &'a mut IrBuilder<'s>,
    pub(super) incoming: &'a IncomingMap,
    pub(super) port_values: &'a mut BTreeMap<(NodeId, String), PortValue>,
    pub(super) out: &'a mut Vec<StructuredStmt>,
}

impl LowerCtx<'_, '_> {
    /// 解析标量/单声道/整数输入端口：活跃连线优先，其次节点静态参数，最后回退端口默认值。
    pub(super) fn read_scalar(
        &mut self,
        node: &Node,
        port: &str,
        fallback: f64,
    ) -> Result<ValId, DspError> {
        let key = (node.id.clone(), port.to_owned());
        if let Some(src) = self.incoming.single.get(&key) {
            let Some(&PortValue::Val(val_id, val_type)) = self.port_values.get(src) else {
                return Err(DspError::InvalidPortBinding {
                    node: node.id.clone(),
                    port: port.to_owned(),
                    reason: format!("上游端口 {}.{} 未产生标量或单声道值", src.0, src.1),
                });
            };
            if val_type != ValType::Scalar {
                return Err(DspError::InvalidPortBinding {
                    node: node.id.clone(),
                    port: port.to_owned(),
                    reason: "期望标量/单声道输入，但上游输出为立体声".to_owned(),
                });
            }
            return Ok(val_id);
        }
        let val = node.params.get(port).copied().unwrap_or(fallback);
        Ok(self.builder.emit_const(self.out, val as f32))
    }

    /// 解析可选立体声输入端口：存在活跃连线时返回 `Some(ValId)`，未连接时返回 `None`。
    pub(super) fn read_optional_stereo(
        &self,
        node: &Node,
        port: &str,
    ) -> Result<Option<ValId>, DspError> {
        let key = (node.id.clone(), port.to_owned());
        let Some(src) = self.incoming.single.get(&key) else {
            return Ok(None);
        };
        let Some(&PortValue::Val(val_id, val_type)) = self.port_values.get(src) else {
            return Err(DspError::InvalidPortBinding {
                node: node.id.clone(),
                port: port.to_owned(),
                reason: format!("上游端口 {}.{} 未产生立体声值", src.0, src.1),
            });
        };
        if val_type != ValType::Stereo {
            return Err(DspError::InvalidPortBinding {
                node: node.id.clone(),
                port: port.to_owned(),
                reason: "期望立体声输入，但上游输出为单声道/标量".to_owned(),
            });
        }
        Ok(Some(val_id))
    }

    /// 解析立体声输入端口：无活跃连线时返回零立体声。
    pub(super) fn read_stereo(&mut self, node: &Node, port: &str) -> Result<ValId, DspError> {
        if let Some(val_id) = self.read_optional_stereo(node, port)? {
            return Ok(val_id);
        }
        Ok(self.builder.emit_zero_stereo(self.out))
    }

    /// 解析多路立体声输入端口（用于 `stereo.mix`）。
    pub(super) fn read_multi_stereo(
        &self,
        node: &Node,
        port: &str,
    ) -> Result<Vec<ValId>, DspError> {
        let key = (node.id.clone(), port.to_owned());
        let Some(sources) = self.incoming.multi.get(&key) else {
            return Ok(Vec::new());
        };
        let mut vals = Vec::with_capacity(sources.len());
        for src in sources {
            let Some(&PortValue::Val(val_id, ValType::Stereo)) = self.port_values.get(src) else {
                return Err(DspError::InvalidPortBinding {
                    node: node.id.clone(),
                    port: port.to_owned(),
                    reason: format!("多路混音上游端口 {}.{} 未产生立体声值", src.0, src.1),
                });
            };
            vals.push(val_id);
        }
        Ok(vals)
    }

    /// 检查音符输入端口是否接入了活跃音符上下文。
    pub(super) fn has_active_note(&self, node: &Node, port: &str) -> bool {
        let key = (node.id.clone(), port.to_owned());
        self.incoming
            .single
            .get(&key)
            .and_then(|src| self.port_values.get(src))
            .is_some_and(|val| matches!(val, PortValue::NoteActive))
    }

    pub(super) fn set_scalar(&mut self, node: &Node, port: &str, id: ValId) {
        self.port_values.insert(
            (node.id.clone(), port.to_owned()),
            PortValue::Val(id, ValType::Scalar),
        );
    }

    pub(super) fn set_stereo(&mut self, node: &Node, port: &str, id: ValId) {
        self.port_values.insert(
            (node.id.clone(), port.to_owned()),
            PortValue::Val(id, ValType::Stereo),
        );
    }
}

/// 将单个原语节点降级为 SSA 指令并登记其输出端口绑定。
pub(super) fn lower_primitive_node(
    ctx: &mut LowerCtx<'_, '_>,
    node: &Node,
) -> Result<(), DspError> {
    match node.type_id.as_str() {
        node_types::NOTE_INPUT => {
            ctx.builder.mark_note_input();
            ctx.port_values
                .insert((node.id.clone(), "note".to_owned()), PortValue::NoteActive);
            Ok(())
        },
        node_types::NOTE_SEPARATE => {
            lower_note_separate(ctx, node);
            Ok(())
        },
        node_types::AUDIO_INPUT => {
            let id = ctx.builder.emit(ctx.out, ValType::Stereo, IrOp::AudioInput);
            ctx.set_stereo(node, "audio", id);
            Ok(())
        },
        node_types::IO_SIDECHAIN_IN => {
            let id = ctx
                .builder
                .emit(ctx.out, ValType::Stereo, IrOp::SidechainInput);
            ctx.set_stereo(node, "out", id);
            Ok(())
        },
        node_types::IO_PITCH_BEND => {
            let id = ctx
                .builder
                .emit(ctx.out, ValType::Scalar, IrOp::PitchBendInput);
            ctx.set_scalar(node, "out", id);
            Ok(())
        },
        node_types::IO_MIDI_CC => {
            let cc = ctx.read_scalar(node, "cc", 1.0)?;
            let id = ctx
                .builder
                .emit(ctx.out, ValType::Scalar, IrOp::MidiCcInput { cc });
            ctx.set_scalar(node, "out", id);
            Ok(())
        },
        node_types::VALUE_FLOAT => {
            let val = ctx.read_scalar(node, "value", 0.0)?;
            ctx.set_scalar(node, "value", val);
            Ok(())
        },
        node_types::VALUE_INT => {
            let raw = ctx.read_scalar(node, "value", 0.0)?;
            let rounded = ctx.builder.emit(
                ctx.out,
                ValType::Scalar,
                IrOp::Unary {
                    op: UnaryOp::IntRound,
                    x: raw,
                },
            );
            ctx.set_scalar(node, "value", rounded);
            Ok(())
        },
        node_types::MATH_ADD
        | node_types::MATH_SUB
        | node_types::MATH_MUL
        | node_types::MATH_DIV
        | node_types::MATH_POW
        | node_types::MATH_SIN
        | node_types::MATH_COS
        | node_types::MATH_EXP
        | node_types::MATH_ABS
        | node_types::MATH_SQRT
        | node_types::MATH_TANH
        | node_types::MATH_CLAMP
        | node_types::MATH_MAP_RANGE
        | node_types::MATH_SELECT => lower_math_node(ctx, node),
        node_types::OSC_SINE
        | node_types::OSC_SAW
        | node_types::OSC_SQUARE
        | node_types::OSC_TRIANGLE
        | node_types::OSC_NOISE
        | node_types::ENV_ADSR
        | node_types::ENV_FOLLOWER
        | node_types::FILTER_BIQUAD_LOWPASS
        | node_types::FILTER_BIQUAD_HIGHPASS
        | node_types::FILTER_BIQUAD_BANDPASS
        | node_types::FILTER_BIQUAD_NOTCH
        | node_types::FILTER_BIQUAD_PEAKING
        | node_types::FILTER_BIQUAD_LOWSHELF
        | node_types::FILTER_BIQUAD_HIGHSHELF
        | node_types::FILTER_BIQUAD_ALLPASS
        | node_types::DYNAMICS_COMPRESSOR
        | node_types::DYNAMICS_LIMITER
        | node_types::DYNAMICS_GATE
        | node_types::DYNAMICS_BITCRUSH
        | node_types::DELAY_STEREO
        | node_types::BUFFER_SAMPLE => lower_signal_node(ctx, node),
        node_types::STEREO_PAN
        | node_types::STEREO_MIX
        | node_types::STEREO_GAIN
        | node_types::STEREO_WIDTH
        | node_types::STEREO_FROM_MONO
        | node_types::MONO_TO_STEREO_SPLIT => lower_routing_node(ctx, node),
        other => Err(DspError::UnsupportedNodeType {
            node: node.id.clone(),
            node_type: other.to_owned(),
        }),
    }
}

fn lower_note_separate(ctx: &mut LowerCtx<'_, '_>, node: &Node) {
    let active = ctx.has_active_note(node, "note");
    let fields = [
        ("pitch_hz", NoteField::PitchHz),
        ("velocity", NoteField::Velocity),
        ("gate", NoteField::Gate),
        ("time", NoteField::Time),
        ("note_index", NoteField::NoteIndex),
    ];
    for (port, field) in fields {
        let id = if active {
            ctx.builder
                .emit(ctx.out, ValType::Scalar, IrOp::NoteField(field))
        } else {
            ctx.builder.emit_const(ctx.out, 0.0)
        };
        ctx.set_scalar(node, port, id);
    }
}

fn lower_math_node(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    let out_id = match node.type_id.as_str() {
        node_types::MATH_ADD => lower_binary(ctx, node, BinaryOp::Add, ("a", 0.0), ("b", 0.0))?,
        node_types::MATH_SUB => lower_binary(ctx, node, BinaryOp::Sub, ("a", 0.0), ("b", 0.0))?,
        node_types::MATH_MUL => lower_binary(ctx, node, BinaryOp::Mul, ("a", 1.0), ("b", 1.0))?,
        node_types::MATH_DIV => lower_binary(ctx, node, BinaryOp::Div, ("a", 0.0), ("b", 1.0))?,
        node_types::MATH_POW => {
            lower_binary(ctx, node, BinaryOp::Pow, ("base", 1.0), ("exponent", 1.0))?
        },
        node_types::MATH_SIN => lower_unary(ctx, node, UnaryOp::Sin)?,
        node_types::MATH_COS => lower_unary(ctx, node, UnaryOp::Cos)?,
        node_types::MATH_EXP => lower_unary(ctx, node, UnaryOp::Exp)?,
        node_types::MATH_ABS => lower_unary(ctx, node, UnaryOp::Abs)?,
        node_types::MATH_SQRT => lower_unary(ctx, node, UnaryOp::Sqrt)?,
        node_types::MATH_TANH => lower_unary(ctx, node, UnaryOp::Tanh)?,
        node_types::MATH_CLAMP => {
            let value = ctx.read_scalar(node, "value", 0.0)?;
            if node.bypassed {
                value
            } else {
                let min = ctx.read_scalar(node, "min", 0.0)?;
                let max = ctx.read_scalar(node, "max", 1.0)?;
                ctx.builder
                    .emit(ctx.out, ValType::Scalar, IrOp::Clamp { value, min, max })
            }
        },
        node_types::MATH_MAP_RANGE => {
            let value = ctx.read_scalar(node, "value", 0.0)?;
            if node.bypassed {
                value
            } else {
                let from_min = ctx.read_scalar(node, "from_min", 0.0)?;
                let from_max = ctx.read_scalar(node, "from_max", 1.0)?;
                let to_min = ctx.read_scalar(node, "to_min", 0.0)?;
                let to_max = ctx.read_scalar(node, "to_max", 1.0)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::MapRange {
                        value,
                        from_min,
                        from_max,
                        to_min,
                        to_max,
                    },
                )
            }
        },
        node_types::MATH_SELECT => {
            let when_false = ctx.read_scalar(node, "when_false", 0.0)?;
            if node.bypassed {
                when_false
            } else {
                let condition = ctx.read_scalar(node, "condition", 0.0)?;
                let when_true = ctx.read_scalar(node, "when_true", 1.0)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::Select {
                        condition,
                        when_true,
                        when_false,
                    },
                )
            }
        },
        other => {
            return Err(DspError::UnsupportedNodeType {
                node: node.id.clone(),
                node_type: other.to_owned(),
            });
        },
    };
    ctx.set_scalar(node, "out", out_id);
    Ok(())
}

fn lower_binary(
    ctx: &mut LowerCtx<'_, '_>,
    node: &Node,
    op: BinaryOp,
    lhs: (&str, f64),
    rhs: (&str, f64),
) -> Result<ValId, DspError> {
    let a = ctx.read_scalar(node, lhs.0, lhs.1)?;
    if node.bypassed {
        return Ok(a);
    }
    let b = ctx.read_scalar(node, rhs.0, rhs.1)?;
    Ok(ctx
        .builder
        .emit(ctx.out, ValType::Scalar, IrOp::Binary { op, a, b }))
}

fn lower_unary(ctx: &mut LowerCtx<'_, '_>, node: &Node, op: UnaryOp) -> Result<ValId, DspError> {
    let x = ctx.read_scalar(node, "x", 0.0)?;
    if node.bypassed {
        return Ok(x);
    }
    Ok(ctx
        .builder
        .emit(ctx.out, ValType::Scalar, IrOp::Unary { op, x }))
}
