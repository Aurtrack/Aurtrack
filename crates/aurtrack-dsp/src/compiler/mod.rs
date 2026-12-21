mod lower;
mod lower_dsp;
mod scope;
mod unroll;
mod zones;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use aurtrack_core::{AssetId, GroupId, NodeId, ParameterDescriptor, safe_clamp_f64};
use aurtrack_graph::{
    Node, NodeGraph, NodeGroup, NodeGroupInterface, SocketType, validate_graph, validate_group,
};

use self::scope::lower_graph;
use self::unroll::unroll_structured;
use crate::ir::{
    BinaryOp, CompileOptions, CompiledGraph, EvalRate, IrInstr, IrOp, OptimizationStats,
    StructuredStmt, ValId, ValType,
};
use crate::optimize::{finalize_flat_ir, hoist_repeat_invariants};
use crate::{DspError, SampleBank, SampleData};

/// 端口在降级期的静态 SSA 绑定值。
#[derive(Debug, Clone, Copy)]
pub(super) enum PortValue {
    Val(ValId, ValType),
    NoteActive,
}

/// 活跃（非 muted）输入连线索引，区分单输入端口与多路输入端口（如 `stereo.mix`）。
pub(super) struct IncomingMap {
    pub(super) single: BTreeMap<(NodeId, String), (NodeId, String)>,
    pub(super) multi: BTreeMap<(NodeId, String), Vec<(NodeId, String)>>,
}

impl IncomingMap {
    pub(super) fn build(graph: &NodeGraph, live_nodes: &BTreeSet<NodeId>) -> Self {
        let mut single = BTreeMap::new();
        let mut multi: BTreeMap<(NodeId, String), Vec<(NodeId, String)>> = BTreeMap::new();
        for conn in &graph.connections {
            if conn.muted
                || !live_nodes.contains(&conn.from.node)
                || !live_nodes.contains(&conn.to.node)
            {
                continue;
            }
            let target = (conn.to.node.clone(), conn.to.port.clone());
            let source = (conn.from.node.clone(), conn.from.port.clone());
            single
                .entry(target.clone())
                .or_insert_with(|| source.clone());
            multi.entry(target).or_default().push(source);
        }
        Self { single, multi }
    }
}

/// 全图共享的 SSA 值分配器与采样资源绑定器。
pub(super) struct IrBuilder<'s> {
    sample_bank: &'s SampleBank,
    bound_samples: Vec<Arc<SampleData>>,
    asset_slots: BTreeMap<AssetId, u32>,
    default_sample_slot: Option<u32>,
    next_val: u32,
    uses_note_input: bool,
}

impl<'s> IrBuilder<'s> {
    fn new(sample_bank: &'s SampleBank) -> Self {
        Self {
            sample_bank,
            bound_samples: Vec::new(),
            asset_slots: BTreeMap::new(),
            default_sample_slot: None,
            next_val: 0,
            uses_note_input: false,
        }
    }

    pub(super) fn alloc_val(&mut self) -> ValId {
        let id = ValId(self.next_val);
        self.next_val += 1;
        id
    }

    pub(super) fn emit(
        &mut self,
        out: &mut Vec<StructuredStmt>,
        val_type: ValType,
        op: IrOp,
    ) -> ValId {
        let result = self.alloc_val();
        out.push(StructuredStmt::Instr(IrInstr {
            result,
            val_type,
            rate: EvalRate::Audio,
            op,
        }));
        result
    }

    pub(super) fn emit_const(&mut self, out: &mut Vec<StructuredStmt>, value: f32) -> ValId {
        self.emit(out, ValType::Scalar, IrOp::Const(value))
    }

    pub(super) fn emit_zero_stereo(&mut self, out: &mut Vec<StructuredStmt>) -> ValId {
        self.emit(out, ValType::Stereo, IrOp::ZeroStereo)
    }

    pub(super) fn mark_note_input(&mut self) {
        self.uses_note_input = true;
    }

    pub(super) fn bind_sample(&mut self, node: &Node) -> Result<u32, DspError> {
        if let Some(asset_id) = &node.asset_ref {
            if let Some(&slot) = self.asset_slots.get(asset_id) {
                return Ok(slot);
            }
            let Some(data) = self.sample_bank.get(asset_id) else {
                return Err(DspError::MissingSampleAsset {
                    node: node.id.clone(),
                    asset_id: asset_id.clone(),
                });
            };
            let slot = self.bound_samples.len() as u32;
            self.bound_samples.push(Arc::clone(data));
            self.asset_slots.insert(asset_id.clone(), slot);
            return Ok(slot);
        }

        if let Some(slot) = self.default_sample_slot {
            return Ok(slot);
        }
        let Some(data) = self.sample_bank.default_sample() else {
            return Err(DspError::UnboundSampleAsset {
                node: node.id.clone(),
            });
        };
        let slot = self.bound_samples.len() as u32;
        self.bound_samples.push(Arc::clone(data));
        self.default_sample_slot = Some(slot);
        Ok(slot)
    }
}

/// 将任意合法 `NodeGroup` 编译为唯一统一的平坦块级 SSA `CompiledGraph`。
pub fn compile_group_ir(
    group: &NodeGroup,
    groups: &BTreeMap<GroupId, NodeGroup>,
    samples: &SampleBank,
    options: CompileOptions,
) -> Result<CompiledGraph, DspError> {
    validate_group(group, groups)?;

    let mut builder = IrBuilder::new(samples);
    let mut stmts = Vec::new();
    let (parameters, param_key_to_id, top_inputs) =
        build_group_interface_bindings(&group.interface, &mut builder, &mut stmts);

    let outputs = lower_graph(
        &group.graph,
        Some(&group.interface),
        Some(&top_inputs),
        groups,
        &mut builder,
        &mut stmts,
        0,
    )?;

    let output_val =
        resolve_group_stereo_output(&group.interface, &outputs, &mut builder, &mut stmts)?;
    finish_compilation(
        stmts,
        output_val,
        group.is_instrument,
        parameters,
        param_key_to_id,
        builder,
        options,
    )
}

/// 将任意合法顶层 `NodeGraph`（含 `audio.output`）编译为统一平坦块级 `CompiledGraph`。
pub fn compile_graph_ir(
    graph: &NodeGraph,
    groups: &BTreeMap<GroupId, NodeGroup>,
    samples: &SampleBank,
    options: CompileOptions,
) -> Result<CompiledGraph, DspError> {
    validate_graph(graph, groups)?;

    let mut builder = IrBuilder::new(samples);
    let mut stmts = Vec::new();
    let outputs = lower_graph(graph, None, None, groups, &mut builder, &mut stmts, 0)?;
    let Some(&PortValue::Val(output_val, ValType::Stereo)) = outputs.get("audio") else {
        return Err(DspError::MissingAudioOutput);
    };
    let is_instrument = builder.uses_note_input;
    finish_compilation(
        stmts,
        output_val,
        is_instrument,
        Vec::new(),
        BTreeMap::new(),
        builder,
        options,
    )
}

type InterfaceBindings = (
    Vec<ParameterDescriptor>,
    BTreeMap<String, u32>,
    BTreeMap<String, PortValue>,
);

fn build_group_interface_bindings(
    interface: &NodeGroupInterface,
    builder: &mut IrBuilder<'_>,
    stmts: &mut Vec<StructuredStmt>,
) -> InterfaceBindings {
    let mut parameters = Vec::new();
    let mut param_key_to_id = BTreeMap::new();
    let mut top_inputs = BTreeMap::new();
    let mut shared_audio_in: Option<ValId> = None;

    for socket in &interface.inputs {
        match socket.socket_type {
            SocketType::Note => {
                builder.mark_note_input();
                top_inputs.insert(socket.id.clone(), PortValue::NoteActive);
            },
            SocketType::AudioStereo => {
                let id = *shared_audio_in
                    .get_or_insert_with(|| builder.emit(stmts, ValType::Stereo, IrOp::AudioInput));
                top_inputs.insert(socket.id.clone(), PortValue::Val(id, ValType::Stereo));
            },
            SocketType::AudioMono => {
                let stereo = *shared_audio_in
                    .get_or_insert_with(|| builder.emit(stmts, ValType::Stereo, IrOp::AudioInput));
                let mono = emit_stereo_to_mono_sum(builder, stmts, stereo);
                top_inputs.insert(socket.id.clone(), PortValue::Val(mono, ValType::Scalar));
            },
            SocketType::Control | SocketType::Int => {
                let param_id = parameters.len() as u32;
                let min = socket.min.unwrap_or(-1_000_000.0);
                let max = socket.max.unwrap_or(1_000_000.0);
                let default = socket
                    .default_value
                    .unwrap_or_else(|| safe_clamp_f64(0.0, min, max));
                parameters.push(ParameterDescriptor::new(
                    param_id,
                    socket.id.clone(),
                    socket.name.clone(),
                    min,
                    max,
                    default,
                    socket.unit,
                ));
                param_key_to_id.insert(socket.id.clone(), param_id);
                let val_id = builder.emit(stmts, ValType::Scalar, IrOp::LoadParam(param_id));
                top_inputs.insert(socket.id.clone(), PortValue::Val(val_id, ValType::Scalar));
            },
            _ => {},
        }
    }
    (parameters, param_key_to_id, top_inputs)
}

fn finish_compilation(
    mut stmts: Vec<StructuredStmt>,
    output_val: ValId,
    is_instrument: bool,
    parameters: Vec<ParameterDescriptor>,
    param_key_to_id: BTreeMap<String, u32>,
    builder: IrBuilder<'_>,
    options: CompileOptions,
) -> Result<CompiledGraph, DspError> {
    let mut stats = OptimizationStats::default();
    if options.enable_licm {
        hoist_repeat_invariants(&mut stmts, &mut stats);
    }

    let (flat_instrs, flat_output) = unroll_structured(&stmts, output_val)?;
    let finalized = finalize_flat_ir(flat_instrs, flat_output, options, &mut stats);
    let uses_audio_input = finalized
        .instructions
        .iter()
        .any(|instr| matches!(instr.op, IrOp::AudioInput));
    let uses_sidechain_input = finalized
        .instructions
        .iter()
        .any(|instr| matches!(instr.op, IrOp::SidechainInput));

    Ok(CompiledGraph {
        instructions: finalized.instructions,
        output: finalized.output,
        is_instrument,
        uses_audio_input,
        uses_sidechain_input,
        state_layout: finalized.state_layout,
        parameters,
        param_key_to_id,
        samples: builder.bound_samples,
        stats,
        val_offsets: finalized.val_offsets,
        total_buffer_slots: finalized.total_buffer_slots,
    })
}

fn emit_stereo_to_mono_sum(
    builder: &mut IrBuilder<'_>,
    out: &mut Vec<StructuredStmt>,
    stereo: ValId,
) -> ValId {
    let left = builder.emit(
        out,
        ValType::Scalar,
        IrOp::StereoSplitLeft { audio: stereo },
    );
    let right = builder.emit(
        out,
        ValType::Scalar,
        IrOp::StereoSplitRight { audio: stereo },
    );
    let sum = builder.emit(
        out,
        ValType::Scalar,
        IrOp::Binary {
            op: BinaryOp::Add,
            a: left,
            b: right,
        },
    );
    let half = builder.emit_const(out, 0.5);
    builder.emit(
        out,
        ValType::Scalar,
        IrOp::Binary {
            op: BinaryOp::Mul,
            a: sum,
            b: half,
        },
    )
}

fn resolve_group_stereo_output(
    interface: &NodeGroupInterface,
    outputs: &BTreeMap<String, PortValue>,
    builder: &mut IrBuilder<'_>,
    out: &mut Vec<StructuredStmt>,
) -> Result<ValId, DspError> {
    for socket in &interface.outputs {
        if socket.socket_type == SocketType::AudioStereo
            && let Some(&PortValue::Val(val, ValType::Stereo)) = outputs.get(&socket.id)
        {
            return Ok(val);
        }
    }
    for socket in &interface.outputs {
        if socket.socket_type == SocketType::AudioMono
            && let Some(&PortValue::Val(val, ValType::Scalar)) = outputs.get(&socket.id)
        {
            return Ok(builder.emit(out, ValType::Stereo, IrOp::StereoFromMono { audio: val }));
        }
    }
    Err(DspError::MissingAudioOutput)
}
