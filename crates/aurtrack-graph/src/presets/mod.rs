mod instruments;

use std::collections::BTreeMap;

use aurtrack_core::{GroupId, NodeId, ParameterUnit};

use crate::error::GraphError;
use crate::graph::{
    Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PortRef,
};
use crate::registry::node_types;
use crate::types::{RepeatZoneSpec, SocketType};

use self::instruments::{build_piano_transparent, build_sampler_basic, build_synth_basic};

/// 内置透明预设的稳定组标识常量。
pub const PRESET_SYNTH_BASIC: &str = "preset.synth.basic";
pub const PRESET_PIANO_TRANSPARENT: &str = "preset.piano.transparent";
pub const PRESET_SAMPLER_BASIC: &str = "preset.sampler.basic";
pub const PRESET_FX_LOWPASS: &str = "preset.fx.lowpass";
pub const PRESET_FX_DELAY: &str = "preset.fx.delay";
pub const PRESET_FX_GAIN: &str = "preset.fx.gain";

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
    let builders: [fn() -> Result<NodeGroup, GraphError>; 6] = [
        build_synth_basic,
        build_piano_transparent,
        build_sampler_basic,
        build_fx_lowpass,
        build_fx_delay,
        build_fx_gain,
    ];

    let mut groups = BTreeMap::new();
    for build in builders {
        if let Ok(group) = build() {
            groups.insert(group.id.clone(), group);
        }
    }
    groups
}

/// 透明立体声低通滤波效果器：拆分为左右单声道 -> 并行二阶低通 -> 硬左/硬右声像重建 -> 立体声混合。
fn build_fx_lowpass() -> Result<NodeGroup, GraphError> {
    let interface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("audio", "立体声输入", SocketType::AudioStereo),
            GroupSocket::new("cutoff", "截止频率", SocketType::Control).with_range(
                2000.0,
                20.0,
                20_000.0,
                ParameterUnit::Hertz,
            ),
            GroupSocket::new("q", "共振 Q 值", SocketType::Control).with_range(
                0.707,
                0.1,
                20.0,
                ParameterUnit::Generic,
            ),
        ],
        vec![GroupSocket::new(
            "audio",
            "立体声输出",
            SocketType::AudioStereo,
        )],
    );

    let mut b = GraphBuilder::new();
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("split", node_types::MONO_TO_STEREO_SPLIT),
        ("lpf_l", node_types::FILTER_BIQUAD_LOWPASS),
        ("lpf_r", node_types::FILTER_BIQUAD_LOWPASS),
        ("mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("pan_l", node_types::STEREO_PAN, &[("pan", -1.0)])?;
    b.node_with("pan_r", node_types::STEREO_PAN, &[("pan", 1.0)])?;

    b.wires(&[
        ("in", "audio", "split", "audio"),
        ("split", "left", "lpf_l", "audio"),
        ("in", "cutoff", "lpf_l", "cutoff"),
        ("in", "q", "lpf_l", "q"),
        ("split", "right", "lpf_r", "audio"),
        ("in", "cutoff", "lpf_r", "cutoff"),
        ("in", "q", "lpf_r", "q"),
        ("lpf_l", "out", "pan_l", "audio"),
        ("lpf_r", "out", "pan_r", "audio"),
        ("pan_l", "out", "mix", "audio"),
        ("pan_r", "out", "mix", "audio"),
        ("mix", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_LOWPASS)?,
        "立体声低通滤波",
        false,
        interface,
        b.build(),
    ))
}

/// 透明立体声反馈延迟效果器。
fn build_fx_delay() -> Result<NodeGroup, GraphError> {
    let interface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("audio", "立体声输入", SocketType::AudioStereo),
            GroupSocket::new("time_ms", "延迟时间", SocketType::Control).with_range(
                280.0,
                1.0,
                2000.0,
                ParameterUnit::Milliseconds,
            ),
            GroupSocket::new("feedback", "反馈量", SocketType::Control).with_range(
                0.35,
                0.0,
                0.95,
                ParameterUnit::Percent,
            ),
            GroupSocket::new("mix", "干湿比", SocketType::Control).with_range(
                0.25,
                0.0,
                1.0,
                ParameterUnit::Percent,
            ),
        ],
        vec![GroupSocket::new(
            "audio",
            "立体声输出",
            SocketType::AudioStereo,
        )],
    );

    let mut b = GraphBuilder::new();
    b.node("in", node_types::GROUP_INPUT)?;
    b.node("delay", node_types::DELAY_STEREO)?;
    b.node("out", node_types::GROUP_OUTPUT)?;
    b.wires(&[
        ("in", "audio", "delay", "audio"),
        ("in", "time_ms", "delay", "time_ms"),
        ("in", "feedback", "delay", "feedback"),
        ("in", "mix", "delay", "mix"),
        ("delay", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_DELAY)?,
        "立体声反馈延迟",
        false,
        interface,
        b.build(),
    ))
}

/// 透明立体声增益效果器。
fn build_fx_gain() -> Result<NodeGroup, GraphError> {
    let interface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("audio", "立体声输入", SocketType::AudioStereo),
            GroupSocket::new("gain", "线性增益", SocketType::Control).with_range(
                1.0,
                0.0,
                4.0,
                ParameterUnit::Generic,
            ),
        ],
        vec![GroupSocket::new(
            "audio",
            "立体声输出",
            SocketType::AudioStereo,
        )],
    );

    let mut b = GraphBuilder::new();
    b.node("in", node_types::GROUP_INPUT)?;
    b.node("amp", node_types::STEREO_GAIN)?;
    b.node("out", node_types::GROUP_OUTPUT)?;
    b.wires(&[
        ("in", "audio", "amp", "audio"),
        ("in", "gain", "amp", "gain"),
        ("amp", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_GAIN)?,
        "立体声增益",
        false,
        interface,
        b.build(),
    ))
}
