mod effects;
mod instruments;
mod synth_fm;

use std::collections::BTreeMap;

use aurtrack_core::{GroupId, NodeId};

use crate::error::GraphError;
use crate::graph::{Connection, Node, NodeGraph, NodeGroup, PortRef};
use crate::types::RepeatZoneSpec;

use self::effects::{
    build_fx_chorus, build_fx_delay, build_fx_gain, build_fx_lowpass, build_fx_reverb,
};
use self::instruments::{build_piano_transparent, build_sampler_basic, build_synth_basic};
use self::synth_fm::build_synth_fm;

/// 内置透明预设的稳定组标识常量。
pub const PRESET_SYNTH_BASIC: &str = "preset.synth.basic";
pub const PRESET_SYNTH_FM: &str = "preset.synth.fm";
pub const PRESET_PIANO_TRANSPARENT: &str = "preset.piano.transparent";
pub const PRESET_SAMPLER_BASIC: &str = "preset.sampler.basic";
pub const PRESET_FX_LOWPASS: &str = "preset.fx.lowpass";
pub const PRESET_FX_DELAY: &str = "preset.fx.delay";
pub const PRESET_FX_GAIN: &str = "preset.fx.gain";
pub const PRESET_FX_REVERB: &str = "preset.fx.reverb";
pub const PRESET_FX_CHORUS: &str = "preset.fx.chorus";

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
    let builders: [fn() -> Result<NodeGroup, GraphError>; 9] = [
        build_synth_basic,
        build_synth_fm,
        build_piano_transparent,
        build_sampler_basic,
        build_fx_lowpass,
        build_fx_delay,
        build_fx_gain,
        build_fx_reverb,
        build_fx_chorus,
    ];

    let mut groups = BTreeMap::new();
    for build in builders {
        if let Ok(group) = build() {
            groups.insert(group.id.clone(), group);
        }
    }
    groups
}
