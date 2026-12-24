mod drum_kit;
mod effects;
mod effects_m9;
mod effects_mixing;
mod instruments;
mod instruments_extended;
mod pluck;
mod synth_fm;

use std::collections::BTreeMap;

use aurtrack_core::{GroupId, NodeId, ParameterUnit};

use crate::error::GraphError;
use crate::graph::{
    Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PortRef,
};
use crate::types::{RepeatZoneSpec, SocketType};

use self::drum_kit::build_drum_kit;
use self::effects::{
    build_fx_chorus, build_fx_delay, build_fx_gain, build_fx_lowpass, build_fx_reverb,
};
use self::effects_m9::{build_fx_bitcrusher, build_fx_gate, build_fx_limiter, build_fx_phaser};
use self::effects_mixing::{
    build_fx_compressor, build_fx_eq3, build_fx_saturator, build_fx_sidechain_compressor,
};
use self::instruments::{build_piano_transparent, build_sampler_basic, build_synth_basic};
use self::instruments_extended::{build_drum_kick, build_synth_lead, build_synth_pad};
use self::pluck::build_synth_pluck;
use self::synth_fm::build_synth_fm;

/// 内置透明预设的稳定组标识常量。
pub const PRESET_SYNTH_BASIC: &str = "preset.synth.basic";
pub const PRESET_SYNTH_FM: &str = "preset.synth.fm";
pub const PRESET_SYNTH_LEAD: &str = "preset.synth.lead";
pub const PRESET_SYNTH_PAD: &str = "preset.synth.pad";
pub const PRESET_SYNTH_PLUCK: &str = "preset.synth.pluck";
pub const PRESET_DRUM_KICK: &str = "preset.drum.kick";
pub const PRESET_DRUM_KIT: &str = "preset.drum.kit";
pub const PRESET_PIANO_TRANSPARENT: &str = "preset.piano.transparent";
pub const PRESET_SAMPLER_BASIC: &str = "preset.sampler.basic";
pub const PRESET_FX_LOWPASS: &str = "preset.fx.lowpass";
pub const PRESET_FX_DELAY: &str = "preset.fx.delay";
pub const PRESET_FX_GAIN: &str = "preset.fx.gain";
pub const PRESET_FX_REVERB: &str = "preset.fx.reverb";
pub const PRESET_FX_CHORUS: &str = "preset.fx.chorus";
pub const PRESET_FX_EQ3: &str = "preset.fx.eq3";
pub const PRESET_FX_COMPRESSOR: &str = "preset.fx.compressor";
pub const PRESET_FX_SIDECHAIN_COMPRESSOR: &str = "preset.fx.sidechain_compressor";
pub const PRESET_FX_SATURATOR: &str = "preset.fx.saturator";
pub const PRESET_FX_LIMITER: &str = "preset.fx.limiter";
pub const PRESET_FX_GATE: &str = "preset.fx.gate";
pub const PRESET_FX_PHASER: &str = "preset.fx.phaser";
pub const PRESET_FX_BITCRUSHER: &str = "preset.fx.bitcrusher";

pub(super) fn ctrl_socket(
    id: &str,
    name: &str,
    default: f64,
    min: f64,
    max: f64,
    unit: ParameterUnit,
) -> GroupSocket {
    GroupSocket::new(id, name, SocketType::Control).with_range(default, min, max, unit)
}

pub(super) fn stereo_fx_interface(controls: Vec<GroupSocket>) -> NodeGroupInterface {
    let mut inputs = Vec::with_capacity(controls.len() + 1);
    inputs.push(GroupSocket::new(
        "audio",
        "立体声输入",
        SocketType::AudioStereo,
    ));
    inputs.extend(controls);
    NodeGroupInterface::new(
        inputs,
        vec![GroupSocket::new(
            "audio",
            "立体声输出",
            SocketType::AudioStereo,
        )],
    )
}

pub(super) fn instrument_interface(controls: Vec<GroupSocket>) -> NodeGroupInterface {
    let mut inputs = Vec::with_capacity(controls.len() + 1);
    inputs.push(GroupSocket::new("note", "音符输入", SocketType::Note));
    inputs.extend(controls);
    NodeGroupInterface::new(
        inputs,
        vec![GroupSocket::new(
            "audio",
            "立体声输出",
            SocketType::AudioStereo,
        )],
    )
}

pub(super) struct GraphBuilder {
    graph: NodeGraph,
}

impl GraphBuilder {
    pub(super) fn new() -> Self {
        Self {
            graph: NodeGraph::new(),
        }
    }

    pub(super) fn node(&mut self, id: &str, type_id: &str) -> Result<(), GraphError> {
        self.graph.add_node(Node::new(NodeId::new(id)?, type_id))
    }

    pub(super) fn node_with(
        &mut self,
        id: &str,
        type_id: &str,
        params: &[(&str, f64)],
    ) -> Result<(), GraphError> {
        let mut node = Node::new(NodeId::new(id)?, type_id);
        for &(key, value) in params {
            node = node.with_param(key, value);
        }
        self.graph.add_node(node)
    }

    pub(super) fn repeat_node(
        &mut self,
        id: &str,
        type_id: &str,
        spec: RepeatZoneSpec,
    ) -> Result<(), GraphError> {
        let node = Node::new(NodeId::new(id)?, type_id).with_repeat_zone(spec);
        self.graph.add_node(node)
    }

    pub(super) fn wires(&mut self, edges: &[(&str, &str, &str, &str)]) -> Result<(), GraphError> {
        for &(from_node, from_port, to_node, to_port) in edges {
            let conn = Connection::new(
                PortRef::new(NodeId::new(from_node)?, from_port),
                PortRef::new(NodeId::new(to_node)?, to_port),
            );
            self.graph.connect(conn)?;
        }
        Ok(())
    }

    pub(super) fn build(self) -> NodeGraph {
        self.graph
    }
}

/// 返回 Aurtrack v1 内置的全部透明乐器与效果器节点组（完全由公开原语拼装，无黑箱）。
pub fn builtin_groups() -> BTreeMap<GroupId, NodeGroup> {
    let builders: [fn() -> Result<NodeGroup, GraphError>; 22] = [
        build_synth_basic,
        build_synth_fm,
        build_synth_lead,
        build_synth_pad,
        build_synth_pluck,
        build_drum_kick,
        build_drum_kit,
        build_piano_transparent,
        build_sampler_basic,
        build_fx_lowpass,
        build_fx_delay,
        build_fx_gain,
        build_fx_reverb,
        build_fx_chorus,
        build_fx_eq3,
        build_fx_compressor,
        build_fx_sidechain_compressor,
        build_fx_saturator,
        build_fx_limiter,
        build_fx_gate,
        build_fx_phaser,
        build_fx_bitcrusher,
    ];

    let mut groups = BTreeMap::new();
    for build in builders {
        if let Ok(group) = build() {
            groups.insert(group.id.clone(), group);
        }
    }
    groups
}
