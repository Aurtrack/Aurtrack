use std::f32::consts::TAU;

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

/// 构造包含全部 11 个 M4 新原语边界场景的合成效果器节点图：
/// - `osc.square`（音频速率 PWM 调制并越界触发 `[0.05, 0.95]` 钳制）、`osc.triangle`
/// - `math.tanh`（常规/过驱动/极端 `±500`/`exp(999)`）
/// - 5 种新 RBJ 滤波器（`bandpass`/`notch`/`peaking`/`lowshelf`/`highshelf`，含 `±24 dB`）
/// - `env.follower`（正常 + 越界起释时间钳制）
/// - `dynamics.compressor`（硬拐点极端阈值压缩/宽软拐点负补偿/直通态）
/// - `stereo.width`（`0.0/0.5/1.0/2.0/-5.0/9.0`/纯标量/音频速率调制）
pub(crate) fn build_m4_primitives_graph() -> Result<NodeGraph, BoxError> {
    let mut g = NodeGraph::new();
    add_m4_osc_filter_nodes(&mut g)?;
    add_m4_dynamics_width_nodes(&mut g)?;
    wire_m4_osc_filter(&mut g)?;
    wire_m4_dynamics_width(&mut g)?;
    Ok(g)
}

fn add_m4_osc_filter_nodes(g: &mut NodeGraph) -> Result<(), BoxError> {
    for (id, ty) in [
        ("in", nt::AUDIO_INPUT),
        ("split", nt::MONO_TO_STEREO_SPLIT),
        ("osc_sq", nt::OSC_SQUARE),
        ("osc_tri", nt::OSC_TRIANGLE),
        ("tanh_audio", nt::MATH_TANH),
        ("tanh_hi", nt::MATH_TANH),
        ("tanh_lo", nt::MATH_TANH),
        ("tanh_exp", nt::MATH_TANH),
        ("exp_hi", nt::MATH_EXP),
        ("env_f", nt::ENV_FOLLOWER),
        ("env_f_clamp", nt::ENV_FOLLOWER),
        ("env_mod", nt::MATH_MUL),
        ("mono_mix1", nt::MATH_ADD),
        ("mono_mix2", nt::MATH_ADD),
        ("mono_mix3", nt::MATH_ADD),
        ("mono_mix4", nt::MATH_ADD),
        ("mono_mix5", nt::MATH_ADD),
        ("mono_to_st", nt::STEREO_FROM_MONO),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    g.add_node(Node::new(nid("pwm_lfo")?, nt::OSC_SINE).with_param("freq", 3.5))?;
    g.add_node(
        Node::new(nid("pwm_map")?, nt::MATH_MAP_RANGE)
            .with_param("from_min", -1.0)
            .with_param("from_max", 1.0)
            .with_param("to_min", -0.2)
            .with_param("to_max", 1.2),
    )?;
    g.add_node(Node::new(nid("drive_in")?, nt::MATH_MUL).with_param("b", 10.0))?;
    g.add_node(Node::new(nid("mono_scale")?, nt::MATH_MUL).with_param("b", 0.08))?;
    g.add_node(
        Node::new(nid("bp")?, nt::FILTER_BIQUAD_BANDPASS)
            .with_param("cutoff", 1200.0)
            .with_param("q", 2.0),
    )?;
    g.add_node(
        Node::new(nid("notch")?, nt::FILTER_BIQUAD_NOTCH)
            .with_param("cutoff", 800.0)
            .with_param("q", 3.0),
    )?;
    for (id, ty, cutoff, q, gain_db) in [
        ("peak_hi", nt::FILTER_BIQUAD_PEAKING, 1000.0, 1.5, 24.0),
        ("peak_lo", nt::FILTER_BIQUAD_PEAKING, 1600.0, 2.0, -24.0),
        ("ls_lo", nt::FILTER_BIQUAD_LOWSHELF, 250.0, 0.707, -24.0),
        ("ls_hi", nt::FILTER_BIQUAD_LOWSHELF, 180.0, 1.2, 24.0),
        ("hs_hi", nt::FILTER_BIQUAD_HIGHSHELF, 4000.0, 0.707, 24.0),
        ("hs_lo", nt::FILTER_BIQUAD_HIGHSHELF, 5000.0, 1.0, -24.0),
    ] {
        g.add_node(
            Node::new(nid(id)?, ty)
                .with_param("cutoff", cutoff)
                .with_param("q", q)
                .with_param("gain_db", gain_db),
        )?;
    }
    Ok(())
}

fn add_m4_dynamics_width_nodes(g: &mut NodeGraph) -> Result<(), BoxError> {
    for (id, val) in [
        ("c_500", 500.0),
        ("c_neg500", -500.0),
        ("c_999", 999.0),
        ("c_neg10", -10.0),
        ("c_9999", 9999.0),
        ("c_w_neg", -5.0),
        ("c_w_hi", 9.0),
        ("c_scalar", 0.25),
        ("c_sq_freq", 220.0),
        ("c_tri_freq", 110.0),
        ("c_tri_phase", 0.25),
    ] {
        g.add_node(Node::new(nid(id)?, nt::VALUE_FLOAT).with_param("value", val))?;
    }
    g.add_node(
        Node::new(nid("comp_hard")?, nt::DYNAMICS_COMPRESSOR)
            .with_param("threshold_db", -60.0)
            .with_param("ratio", 20.0)
            .with_param("attack_ms", 0.1)
            .with_param("release_ms", 5.0)
            .with_param("knee_db", 0.0)
            .with_param("makeup_db", 24.0),
    )?;
    g.add_node(
        Node::new(nid("comp_soft")?, nt::DYNAMICS_COMPRESSOR)
            .with_param("threshold_db", -18.0)
            .with_param("ratio", 4.0)
            .with_param("attack_ms", 50.0)
            .with_param("release_ms", 300.0)
            .with_param("knee_db", 24.0)
            .with_param("makeup_db", -12.0),
    )?;
    g.add_node(
        Node::new(nid("comp_unity")?, nt::DYNAMICS_COMPRESSOR)
            .with_param("threshold_db", 0.0)
            .with_param("ratio", 1.0)
            .with_param("knee_db", 6.0)
            .with_param("makeup_db", 0.0),
    )?;
    for (id, width) in [
        ("w_0", 0.0),
        ("w_05", 0.5),
        ("w_1", 1.0),
        ("w_2", 2.0),
        ("w_scalar", 1.5),
    ] {
        g.add_node(Node::new(nid(id)?, nt::STEREO_WIDTH).with_param("width", width))?;
    }
    for (id, ty) in [
        ("w_neg", nt::STEREO_WIDTH),
        ("w_hi", nt::STEREO_WIDTH),
        ("w_audio", nt::STEREO_WIDTH),
        ("s_const", nt::STEREO_FROM_MONO),
        ("mix_all", nt::STEREO_MIX),
        ("out_gain", nt::STEREO_GAIN),
        ("out", nt::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    g.add_node(
        Node::new(nid("w_audio_map")?, nt::MATH_MAP_RANGE)
            .with_param("from_min", -1.0)
            .with_param("from_max", 1.0)
            .with_param("to_min", -1.0)
            .with_param("to_max", 3.0),
    )?;
    g.add_node(Node::new(nid("final_scale")?, nt::VALUE_FLOAT).with_param("value", 0.1))?;
    Ok(())
}

fn wire_m4_osc_filter(g: &mut NodeGraph) -> Result<(), BoxError> {
    connect_all(
        g,
        &[
            ("in", "audio", "split", "audio"),
            ("pwm_lfo", "out", "pwm_map", "value"),
            ("c_sq_freq", "value", "osc_sq", "freq"),
            ("pwm_map", "out", "osc_sq", "pulse_width"),
            ("c_tri_freq", "value", "osc_tri", "freq"),
            ("c_tri_phase", "value", "osc_tri", "phase"),
            ("split", "left", "drive_in", "a"),
            ("drive_in", "out", "tanh_audio", "x"),
            ("c_500", "value", "tanh_hi", "x"),
            ("c_neg500", "value", "tanh_lo", "x"),
            ("c_999", "value", "exp_hi", "x"),
            ("exp_hi", "out", "tanh_exp", "x"),
            // 串联全部 5 种新 RBJ 滤波器（含 ±24 dB 增益极端值）
            ("osc_sq", "out", "bp", "audio"),
            ("bp", "out", "notch", "audio"),
            ("notch", "out", "peak_hi", "audio"),
            ("peak_hi", "out", "peak_lo", "audio"),
            ("peak_lo", "out", "ls_lo", "audio"),
            ("ls_lo", "out", "ls_hi", "audio"),
            ("ls_hi", "out", "hs_hi", "audio"),
            ("hs_hi", "out", "hs_lo", "audio"),
            // 双包络跟随器（常规 + 越界起释钳制）调制三角波
            ("hs_lo", "out", "env_f", "audio"),
            ("split", "right", "env_f_clamp", "audio"),
            ("c_neg10", "value", "env_f_clamp", "attack_ms"),
            ("c_9999", "value", "env_f_clamp", "release_ms"),
            ("osc_tri", "out", "env_mod", "a"),
            ("env_f", "out", "env_mod", "b"),
            // 汇总全部单声道测试分支
            ("tanh_audio", "out", "mono_mix1", "a"),
            ("env_mod", "out", "mono_mix1", "b"),
            ("tanh_hi", "out", "mono_mix2", "a"),
            ("tanh_lo", "out", "mono_mix2", "b"),
            ("tanh_exp", "out", "mono_mix3", "a"),
            ("env_f_clamp", "out", "mono_mix3", "b"),
            ("mono_mix1", "out", "mono_mix4", "a"),
            ("mono_mix2", "out", "mono_mix4", "b"),
            ("mono_mix4", "out", "mono_mix5", "a"),
            ("mono_mix3", "out", "mono_mix5", "b"),
            ("mono_mix5", "out", "mono_scale", "a"),
            ("mono_scale", "out", "mono_to_st", "audio"),
        ],
    )
}

fn wire_m4_dynamics_width(g: &mut NodeGraph) -> Result<(), BoxError> {
    connect_all(
        g,
        &[
            ("in", "audio", "comp_hard", "audio"),
            ("in", "audio", "comp_soft", "audio"),
            ("in", "audio", "comp_unity", "audio"),
            ("in", "audio", "w_0", "audio"),
            ("in", "audio", "w_05", "audio"),
            ("in", "audio", "w_1", "audio"),
            ("in", "audio", "w_2", "audio"),
            ("in", "audio", "w_neg", "audio"),
            ("c_w_neg", "value", "w_neg", "width"),
            ("in", "audio", "w_hi", "audio"),
            ("c_w_hi", "value", "w_hi", "width"),
            ("c_scalar", "value", "s_const", "audio"),
            ("s_const", "out", "w_scalar", "audio"),
            ("pwm_lfo", "out", "w_audio_map", "value"),
            ("in", "audio", "w_audio", "audio"),
            ("w_audio_map", "out", "w_audio", "width"),
            ("mono_to_st", "out", "mix_all", "audio"),
            ("comp_hard", "out", "mix_all", "audio"),
            ("comp_soft", "out", "mix_all", "audio"),
            ("comp_unity", "out", "mix_all", "audio"),
            ("w_0", "out", "mix_all", "audio"),
            ("w_05", "out", "mix_all", "audio"),
            ("w_1", "out", "mix_all", "audio"),
            ("w_2", "out", "mix_all", "audio"),
            ("w_neg", "out", "mix_all", "audio"),
            ("w_hi", "out", "mix_all", "audio"),
            ("w_scalar", "out", "mix_all", "audio"),
            ("w_audio", "out", "mix_all", "audio"),
            ("mix_all", "out", "out_gain", "audio"),
            ("final_scale", "value", "out_gain", "gain"),
            ("out_gain", "out", "out", "audio"),
        ],
    )
}

/// 构造包含 `NaN` / `±Inf` / 强瞬态 / 左右非对称立体声的 128 帧边界输入。
pub(crate) fn make_m4_input() -> StereoBlock {
    let mut input = StereoBlock::with_capacity(128);
    for i in 0..128 {
        input.left_mut()[i] = match i % 11 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => 0.95,
            4 => -0.85,
            _ => (TAU * 330.0 * (i as f32 / 48_000.0)).sin() * 0.7,
        };
        input.right_mut()[i] = match i % 9 {
            0 => f32::NEG_INFINITY,
            1 => f32::NAN,
            2 => 0.25,
            _ => (TAU * 523.25 * (i as f32 / 48_000.0)).cos() * 0.5,
        };
    }
    input
}
