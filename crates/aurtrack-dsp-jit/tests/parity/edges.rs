use aurtrack_core::{NodeId, StereoBlock};
use aurtrack_graph::{Connection, Node, NodeGraph, PortRef, node_types as nt};

use super::BoxError;

fn nid(id: &str) -> Result<NodeId, BoxError> {
    Ok(NodeId::new(id)?)
}

fn connect_all(g: &mut NodeGraph, edges: &[(&str, &str, &str, &str)]) -> Result<(), BoxError> {
    for &(fn_, fp, tn, tp) in edges {
        g.connect(Connection::new(
            PortRef::new(nid(fn_)?, fp),
            PortRef::new(nid(tn)?, tp),
        ))?;
    }
    Ok(())
}

/// 构造覆盖除零、负数开方、超大指数、反转 Clamp、零宽 MapRange、Select、IntRound、
/// StereoMix（0/1/多路）与 StereoGain 越界钳制的合成效果器节点图。
pub(crate) fn build_edge_effect_graph() -> Result<NodeGraph, BoxError> {
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("in", nt::AUDIO_INPUT),
        ("split", nt::MONO_TO_STEREO_SPLIT),
        ("div0", nt::MATH_DIV),
        ("div_tiny", nt::MATH_DIV),
        ("div_ok", nt::MATH_DIV),
        ("sqrt_neg", nt::MATH_SQRT),
        ("abs_v", nt::MATH_ABS),
        ("sqrt_ok", nt::MATH_SQRT),
        ("exp_hi", nt::MATH_EXP),
        ("pow_bad", nt::MATH_POW),
        ("sin_v", nt::MATH_SIN),
        ("cos_v", nt::MATH_COS),
        ("sub1", nt::MATH_SUB),
        ("mul1", nt::MATH_MUL),
        ("s_audio", nt::STEREO_FROM_MONO),
        ("s_scalar", nt::STEREO_FROM_MONO),
        ("pan_v", nt::STEREO_PAN),
        ("g_over", nt::STEREO_GAIN),
        ("g_under", nt::STEREO_GAIN),
        ("mix0", nt::STEREO_MIX),
        ("mix1", nt::STEREO_MIX),
        ("mix3", nt::STEREO_MIX),
        ("out", nt::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    for id in ["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9"] {
        g.add_node(Node::new(nid(id)?, nt::MATH_ADD))?;
    }
    for (id, val) in [
        ("zero", 0.0),
        ("tiny", 1.0e-13),
        ("neg4", -4.0),
        ("big999", 999.0),
        ("half", 0.5),
        ("gain_hi", 9.0),
        ("gain_lo", -3.0),
    ] {
        g.add_node(Node::new(nid(id)?, nt::VALUE_FLOAT).with_param("value", val))?;
    }
    g.add_node(Node::new(nid("round_v")?, nt::VALUE_INT).with_param("value", 2.5))?;
    g.add_node(
        Node::new(nid("map_deg")?, nt::MATH_MAP_RANGE)
            .with_param("from_min", 2.0)
            .with_param("from_max", 2.0)
            .with_param("to_min", 0.25)
            .with_param("to_max", 1.0),
    )?;
    g.add_node(
        Node::new(nid("clamp_rev")?, nt::MATH_CLAMP)
            .with_param("min", 5.0)
            .with_param("max", 1.0),
    )?;
    g.add_node(
        Node::new(nid("exp_clamp")?, nt::MATH_CLAMP)
            .with_param("min", 0.0)
            .with_param("max", 1.0),
    )?;
    g.add_node(
        Node::new(nid("sel")?, nt::MATH_SELECT)
            .with_param("when_true", 0.3)
            .with_param("when_false", -0.2),
    )?;
    connect_edge_effect_wires(&mut g)?;
    Ok(g)
}

fn connect_edge_effect_wires(g: &mut NodeGraph) -> Result<(), BoxError> {
    connect_all(
        g,
        &[
            ("in", "audio", "split", "audio"),
            ("split", "left", "div0", "a"),
            ("zero", "value", "div0", "b"),
            ("split", "left", "div_tiny", "a"),
            ("tiny", "value", "div_tiny", "b"),
            ("split", "left", "div_ok", "a"),
            ("half", "value", "div_ok", "b"),
            ("neg4", "value", "sqrt_neg", "x"),
            ("split", "right", "abs_v", "x"),
            ("abs_v", "out", "sqrt_ok", "x"),
            ("big999", "value", "exp_hi", "x"),
            ("neg4", "value", "pow_bad", "base"),
            ("half", "value", "pow_bad", "exponent"),
            ("split", "left", "sin_v", "x"),
            ("split", "right", "cos_v", "x"),
            ("split", "left", "map_deg", "value"),
            ("split", "right", "clamp_rev", "value"),
            ("split", "left", "sel", "condition"),
            ("div_ok", "out", "sub1", "a"),
            ("sqrt_ok", "out", "sub1", "b"),
            ("sin_v", "out", "mul1", "a"),
            ("cos_v", "out", "mul1", "b"),
            ("div0", "out", "a1", "a"),
            ("div_tiny", "out", "a1", "b"),
            ("sqrt_neg", "out", "a2", "a"),
            ("pow_bad", "out", "a2", "b"),
            ("map_deg", "out", "a3", "a"),
            ("clamp_rev", "out", "a3", "b"),
            ("sel", "out", "a4", "a"),
            ("sub1", "out", "a4", "b"),
            ("a1", "out", "a5", "a"),
            ("a2", "out", "a5", "b"),
            ("a3", "out", "a6", "a"),
            ("a4", "out", "a6", "b"),
            ("exp_hi", "out", "exp_clamp", "value"),
            ("exp_clamp", "out", "a7", "a"),
            ("mul1", "out", "a7", "b"),
            ("a5", "out", "a8", "a"),
            ("a6", "out", "a8", "b"),
            ("a8", "out", "a9", "a"),
            ("a7", "out", "a9", "b"),
            ("a9", "out", "s_audio", "audio"),
            ("round_v", "value", "s_scalar", "audio"),
            ("round_v", "value", "pan_v", "audio"),
            ("s_audio", "out", "g_over", "audio"),
            ("gain_hi", "value", "g_over", "gain"),
            ("s_scalar", "out", "g_under", "audio"),
            ("gain_lo", "value", "g_under", "gain"),
            ("g_over", "out", "mix1", "audio"),
            ("mix0", "out", "mix3", "audio"),
            ("mix1", "out", "mix3", "audio"),
            ("g_under", "out", "mix3", "audio"),
            ("pan_v", "out", "mix3", "audio"),
            ("in", "audio", "mix3", "audio"),
            ("mix3", "out", "out", "audio"),
        ],
    )?;
    Ok(())
}

/// 构造包含 `NoteField::{Time, Velocity, NoteIndex}` 与 3 路混合标量/音频 `StereoMix` 的乐器图。
pub(crate) fn build_note_mix_graph() -> Result<NodeGraph, BoxError> {
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("note", nt::NOTE_INPUT),
        ("sep", nt::NOTE_SEPARATE),
        ("s_time", nt::STEREO_FROM_MONO),
        ("s_vel", nt::STEREO_FROM_MONO),
        ("s_idx", nt::STEREO_FROM_MONO),
        ("mix", nt::STEREO_MIX),
        ("out", nt::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    connect_all(
        &mut g,
        &[
            ("note", "note", "sep", "note"),
            ("sep", "time", "s_time", "audio"),
            ("sep", "velocity", "s_vel", "audio"),
            ("sep", "note_index", "s_idx", "audio"),
            ("s_time", "out", "mix", "audio"),
            ("s_vel", "out", "mix", "audio"),
            ("s_idx", "out", "mix", "audio"),
            ("mix", "out", "out", "audio"),
        ],
    )?;
    Ok(g)
}

/// 构造包含 `NaN` / `±Inf` / 零值 / 负数 / 正弦的 100 帧立体声边界输入。
pub(crate) fn make_edge_input() -> StereoBlock {
    let mut input = StereoBlock::with_capacity(100);
    for i in 0..100 {
        input.left_mut()[i] = match i % 7 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => 0.0,
            4 => -0.75,
            _ => (i as f32 * 0.13).sin(),
        };
        input.right_mut()[i] = match i % 5 {
            0 => f32::NEG_INFINITY,
            1 => 3.0,
            _ => (i as f32 * 0.21).cos(),
        };
    }
    input
}
