use aurtrack_core::{GroupId, ParameterUnit};

use super::{GraphBuilder, PRESET_SYNTH_FM};
use crate::error::GraphError;
use crate::graph::{GroupSocket, NodeGroup, NodeGroupInterface};
use crate::registry::node_types;
use crate::types::SocketType;

/// 透明双算子 FM 合成器：调制器正弦波按包络与力度调制载波瞬时频率 -> 载波正弦波 -> ADSR 振幅塑形 -> 立体声声像。
pub(super) fn build_synth_fm() -> Result<NodeGroup, GraphError> {
    let interface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("note", "音符输入", SocketType::Note),
            GroupSocket::new("mod_ratio", "调制频率比", SocketType::Control).with_range(
                2.0,
                0.5,
                8.0,
                ParameterUnit::Generic,
            ),
            GroupSocket::new("mod_index", "调制深度", SocketType::Control).with_range(
                180.0,
                0.0,
                800.0,
                ParameterUnit::Hertz,
            ),
            GroupSocket::new("attack", "起音时间", SocketType::Control).with_range(
                0.008,
                0.001,
                5.0,
                ParameterUnit::Seconds,
            ),
            GroupSocket::new("decay", "衰减时间", SocketType::Control).with_range(
                0.28,
                0.001,
                5.0,
                ParameterUnit::Seconds,
            ),
            GroupSocket::new("sustain", "持续电平", SocketType::Control).with_range(
                0.45,
                0.0,
                1.0,
                ParameterUnit::Generic,
            ),
            GroupSocket::new("release", "释音时间", SocketType::Control).with_range(
                0.3,
                0.001,
                5.0,
                ParameterUnit::Seconds,
            ),
        ],
        vec![GroupSocket::new(
            "audio",
            "立体声输出",
            SocketType::AudioStereo,
        )],
    );

    let graph = build_fm_graph()?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_SYNTH_FM)?,
        "透明双算子 FM 合成器",
        true,
        interface,
        graph,
    ))
}

fn build_fm_graph() -> Result<crate::graph::NodeGraph, GraphError> {
    let mut b = GraphBuilder::new();
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("adsr", node_types::ENV_ADSR),
        ("env_vel", node_types::MATH_MUL),
        ("mod_freq", node_types::MATH_MUL),
        ("mod_osc", node_types::OSC_SINE),
        ("mod_depth", node_types::MATH_MUL),
        ("mod_sig", node_types::MATH_MUL),
        ("carrier_freq_raw", node_types::MATH_ADD),
        ("carrier_osc", node_types::OSC_SINE),
        ("amp", node_types::MATH_MUL),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with(
        "carrier_freq",
        node_types::MATH_CLAMP,
        &[("min", 20.0), ("max", 20_000.0)],
    )?;
    b.node_with("pan", node_types::STEREO_PAN, &[("pan", 0.0)])?;

    b.wires(&[
        ("in", "note", "sep", "note"),
        // 共享 ADSR 包络并乘以力度，同时塑形调制指数与载波电平
        ("sep", "gate", "adsr", "gate"),
        ("in", "attack", "adsr", "attack"),
        ("in", "decay", "adsr", "decay"),
        ("in", "sustain", "adsr", "sustain"),
        ("in", "release", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        // 调制器：freq = pitch_hz * mod_ratio，瞬时频偏 = mod_osc * mod_index * env_vel
        ("sep", "pitch_hz", "mod_freq", "a"),
        ("in", "mod_ratio", "mod_freq", "b"),
        ("mod_freq", "out", "mod_osc", "freq"),
        ("in", "mod_index", "mod_depth", "a"),
        ("env_vel", "out", "mod_depth", "b"),
        ("mod_osc", "out", "mod_sig", "a"),
        ("mod_depth", "out", "mod_sig", "b"),
        // 载波瞬时频率 = clamp(pitch_hz + mod_sig, 20, 20000) -> 载波正弦 -> 振幅包络 -> 立体声
        ("sep", "pitch_hz", "carrier_freq_raw", "a"),
        ("mod_sig", "out", "carrier_freq_raw", "b"),
        ("carrier_freq_raw", "out", "carrier_freq", "value"),
        ("carrier_freq", "out", "carrier_osc", "freq"),
        ("carrier_osc", "out", "amp", "a"),
        ("env_vel", "out", "amp", "b"),
        ("amp", "out", "pan", "audio"),
        ("pan", "out", "out", "audio"),
    ])?;

    Ok(b.build())
}
