use aurtrack_core::{GroupId, ParameterUnit as Unit};

use super::{GraphBuilder, PRESET_SYNTH_PLUCK, ctrl_socket as ctrl, instrument_interface};
use crate::error::GraphError;
use crate::graph::NodeGroup;
use crate::registry::node_types;
use crate::types::{RepeatCarrySlot, RepeatZoneSpec, SocketType};

/// 透明拨弦合成器：短指数衰减白噪声拨片瞬态 + 5 阶 `RepeatZone` 谐波正弦泛音叠加（高次泛音更快衰减）
/// -> 明亮度低通滤波 -> ADSR 包络与力度/电平控制 -> 立体声输出（覆盖 MIDI 21–108 全音域）。
pub(super) fn build_synth_pluck() -> Result<NodeGroup, GraphError> {
    let interface = instrument_interface(vec![
        ctrl("brightness", "明亮度", 0.65, 0.0, 1.0, Unit::Generic),
        ctrl("decay", "衰减时间", 0.85, 0.08, 4.0, Unit::Seconds),
        ctrl("pluck_click", "拨弦瞬态", 0.35, 0.0, 1.0, Unit::Generic),
        ctrl("release", "释音时间", 0.25, 0.01, 4.0, Unit::Seconds),
        ctrl("level", "输出电平", 0.85, 0.0, 2.0, Unit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    add_pluck_nodes(&mut b)?;
    wire_pluck_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_SYNTH_PLUCK)?,
        "透明拨弦合成器",
        true,
        interface,
        b.build(),
    ))
}

fn add_pluck_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    let repeat_spec = RepeatZoneSpec::new(
        "pluck_partials",
        5,
        vec![RepeatCarrySlot::new("acc", "谐波累加和", SocketType::AudioMono).with_default(0.0)],
    );
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("noise", node_types::OSC_NOISE),
        ("click_env", node_types::MATH_EXP),
        ("click_shaped", node_types::MATH_MUL),
        ("click_sig", node_types::MATH_MUL),
        ("partial_hz_raw", node_types::MATH_MUL),
        ("partial_osc", node_types::OSC_SINE),
        ("iter_damp", node_types::MATH_MUL),
        ("total_rate", node_types::MATH_MUL),
        ("decay_arg", node_types::MATH_MUL),
        ("partial_decay", node_types::MATH_EXP),
        ("partial_gain", node_types::MATH_MUL),
        ("partial_sig", node_types::MATH_MUL),
        ("acc_next", node_types::MATH_ADD),
        ("raw_sum", node_types::MATH_ADD),
        ("env_vel", node_types::MATH_MUL),
        ("env_level", node_types::MATH_MUL),
        ("amp", node_types::MATH_MUL),
        ("to_stereo", node_types::STEREO_FROM_MONO),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }

    b.node_with("init_zero", node_types::VALUE_FLOAT, &[("value", 0.0)])?;
    b.repeat_node("rep_in", node_types::ZONE_REPEAT_INPUT, repeat_spec.clone())?;
    b.repeat_node("rep_out", node_types::ZONE_REPEAT_OUTPUT, repeat_spec)?;
    b.node_with("neg_time", node_types::MATH_MUL, &[("b", -1.0)])?;
    b.node_with("click_arg", node_types::MATH_DIV, &[("b", 0.008)])?;
    b.node_with("click_level", node_types::MATH_MUL, &[("b", 0.35)])?;
    b.node_with("harmonic_n", node_types::MATH_ADD, &[("b", 1.0)])?;
    b.node_with(
        "partial_hz",
        node_types::MATH_CLAMP,
        &[("min", 20.0), ("max", 20_000.0)],
    )?;
    b.node_with(
        "damping_rate",
        node_types::MATH_MAP_RANGE,
        &[
            ("from_min", 0.0),
            ("from_max", 1.0),
            ("to_min", 3.2),
            ("to_max", 0.45),
        ],
    )?;
    b.node_with("damp_factor", node_types::MATH_ADD, &[("b", 1.0)])?;
    b.node_with("base_rate", node_types::MATH_DIV, &[("a", 1.0)])?;
    b.node_with("rolloff", node_types::MATH_DIV, &[("a", 1.0)])?;
    b.node_with("partials_norm", node_types::MATH_MUL, &[("b", 0.55)])?;
    b.node_with(
        "lpf_cutoff",
        node_types::MATH_MAP_RANGE,
        &[
            ("from_min", 0.0),
            ("from_max", 1.0),
            ("to_min", 900.0),
            ("to_max", 14_000.0),
        ],
    )?;
    b.node_with("lpf", node_types::FILTER_BIQUAD_LOWPASS, &[("q", 0.85)])?;
    b.node_with(
        "adsr",
        node_types::ENV_ADSR,
        &[("attack", 0.002), ("sustain", 0.0)],
    )
}

fn wire_pluck_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "note", "sep", "note"),
        ("sep", "time", "neg_time", "a"),
        ("sep", "note_index", "noise", "seed"),
        // 8 ms 指数衰减拨弦瞬态噪声爆发
        ("neg_time", "out", "click_arg", "a"),
        ("click_arg", "out", "click_env", "x"),
        ("noise", "out", "click_shaped", "a"),
        ("click_env", "out", "click_shaped", "b"),
        ("in", "pluck_click", "click_level", "a"),
        ("click_shaped", "out", "click_sig", "a"),
        ("click_level", "out", "click_sig", "b"),
        // 5 阶谐波正弦重复区：基频倍频 + 高次泛音更快指数衰减
        ("init_zero", "value", "rep_in", "acc"),
        ("in", "brightness", "damping_rate", "value"),
        ("in", "decay", "base_rate", "b"),
        ("rep_in", "iteration", "harmonic_n", "a"),
        ("sep", "pitch_hz", "partial_hz_raw", "a"),
        ("harmonic_n", "out", "partial_hz_raw", "b"),
        ("partial_hz_raw", "out", "partial_hz", "value"),
        ("partial_hz", "out", "partial_osc", "freq"),
        ("rep_in", "iteration", "iter_damp", "a"),
        ("damping_rate", "out", "iter_damp", "b"),
        ("iter_damp", "out", "damp_factor", "a"),
        ("base_rate", "out", "total_rate", "a"),
        ("damp_factor", "out", "total_rate", "b"),
        ("neg_time", "out", "decay_arg", "a"),
        ("total_rate", "out", "decay_arg", "b"),
        ("decay_arg", "out", "partial_decay", "x"),
        ("harmonic_n", "out", "rolloff", "b"),
        ("partial_decay", "out", "partial_gain", "a"),
        ("rolloff", "out", "partial_gain", "b"),
        ("partial_osc", "out", "partial_sig", "a"),
        ("partial_gain", "out", "partial_sig", "b"),
        ("rep_in", "acc", "acc_next", "a"),
        ("partial_sig", "out", "acc_next", "b"),
        ("acc_next", "out", "rep_out", "acc"),
        // 谐波主体 + 拨片瞬态 -> 明亮度低通 -> ADSR 与力度/电平 -> 立体声输出
        ("rep_out", "acc", "partials_norm", "a"),
        ("partials_norm", "out", "raw_sum", "a"),
        ("click_sig", "out", "raw_sum", "b"),
        ("in", "brightness", "lpf_cutoff", "value"),
        ("raw_sum", "out", "lpf", "audio"),
        ("lpf_cutoff", "out", "lpf", "cutoff"),
        ("sep", "gate", "adsr", "gate"),
        ("in", "decay", "adsr", "decay"),
        ("in", "release", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("env_vel", "out", "env_level", "a"),
        ("in", "level", "env_level", "b"),
        ("lpf", "out", "amp", "a"),
        ("env_level", "out", "amp", "b"),
        ("amp", "out", "to_stereo", "audio"),
        ("to_stereo", "out", "out", "audio"),
    ])
}
