use aurtrack_core::{GroupId, ParameterUnit};

use super::{
    GraphBuilder, PRESET_FX_COMPRESSOR, PRESET_FX_EQ3, PRESET_FX_SATURATOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR, ctrl_socket, stereo_fx_interface,
};
use crate::error::GraphError;
use crate::graph::NodeGroup;
use crate::registry::node_types;

/// 透明三段参数均衡器：左右拆分 -> 低架/中频峰值/高架串联 -> 硬左/硬右声像重建 -> 立体声混合。
pub(super) fn build_fx_eq3() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl_socket(
            "low_freq",
            "低频转折频率",
            120.0,
            20.0,
            800.0,
            ParameterUnit::Hertz,
        ),
        ctrl_socket(
            "low_gain_db",
            "低频增益",
            0.0,
            -18.0,
            18.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket(
            "mid_freq",
            "中频中心频率",
            1000.0,
            120.0,
            8000.0,
            ParameterUnit::Hertz,
        ),
        ctrl_socket("mid_q", "中频 Q 值", 1.0, 0.2, 12.0, ParameterUnit::Generic),
        ctrl_socket(
            "mid_gain_db",
            "中频增益",
            0.0,
            -18.0,
            18.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket(
            "high_freq",
            "高频转折频率",
            6000.0,
            1500.0,
            18_000.0,
            ParameterUnit::Hertz,
        ),
        ctrl_socket(
            "high_gain_db",
            "高频增益",
            0.0,
            -18.0,
            18.0,
            ParameterUnit::Decibels,
        ),
    ]);

    let mut b = GraphBuilder::new();
    add_eq3_nodes(&mut b)?;
    wire_eq3_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_EQ3)?,
        "透明三段参数均衡器",
        false,
        interface,
        b.build(),
    ))
}

fn add_eq3_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("split", node_types::MONO_TO_STEREO_SPLIT),
        ("low_l", node_types::FILTER_BIQUAD_LOWSHELF),
        ("mid_l", node_types::FILTER_BIQUAD_PEAKING),
        ("high_l", node_types::FILTER_BIQUAD_HIGHSHELF),
        ("low_r", node_types::FILTER_BIQUAD_LOWSHELF),
        ("mid_r", node_types::FILTER_BIQUAD_PEAKING),
        ("high_r", node_types::FILTER_BIQUAD_HIGHSHELF),
        ("mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("pan_l", node_types::STEREO_PAN, &[("pan", -1.0)])?;
    b.node_with("pan_r", node_types::STEREO_PAN, &[("pan", 1.0)])
}

fn wire_eq3_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "audio", "split", "audio"),
        // 左声道：lowshelf -> peaking -> highshelf
        ("split", "left", "low_l", "audio"),
        ("in", "low_freq", "low_l", "cutoff"),
        ("in", "low_gain_db", "low_l", "gain_db"),
        ("low_l", "out", "mid_l", "audio"),
        ("in", "mid_freq", "mid_l", "cutoff"),
        ("in", "mid_q", "mid_l", "q"),
        ("in", "mid_gain_db", "mid_l", "gain_db"),
        ("mid_l", "out", "high_l", "audio"),
        ("in", "high_freq", "high_l", "cutoff"),
        ("in", "high_gain_db", "high_l", "gain_db"),
        ("high_l", "out", "pan_l", "audio"),
        // 右声道：lowshelf -> peaking -> highshelf
        ("split", "right", "low_r", "audio"),
        ("in", "low_freq", "low_r", "cutoff"),
        ("in", "low_gain_db", "low_r", "gain_db"),
        ("low_r", "out", "mid_r", "audio"),
        ("in", "mid_freq", "mid_r", "cutoff"),
        ("in", "mid_q", "mid_r", "q"),
        ("in", "mid_gain_db", "mid_r", "gain_db"),
        ("mid_r", "out", "high_r", "audio"),
        ("in", "high_freq", "high_r", "cutoff"),
        ("in", "high_gain_db", "high_r", "gain_db"),
        ("high_r", "out", "pan_r", "audio"),
        // 硬左/硬右声像重建并输出
        ("pan_l", "out", "mix", "audio"),
        ("pan_r", "out", "mix", "audio"),
        ("mix", "out", "out", "audio"),
    ])
}

/// 透明立体声压缩器：软拐点立体声动态压缩 + 平行干湿混合。
pub(super) fn build_fx_compressor() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl_socket(
            "threshold_db",
            "阈值",
            -18.0,
            -60.0,
            0.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket("ratio", "压缩比", 4.0, 1.0, 20.0, ParameterUnit::Generic),
        ctrl_socket(
            "attack_ms",
            "启动时间",
            10.0,
            0.1,
            200.0,
            ParameterUnit::Milliseconds,
        ),
        ctrl_socket(
            "release_ms",
            "释放时间",
            120.0,
            5.0,
            2000.0,
            ParameterUnit::Milliseconds,
        ),
        ctrl_socket(
            "knee_db",
            "拐点宽度",
            6.0,
            0.0,
            24.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket(
            "makeup_db",
            "补偿增益",
            0.0,
            -12.0,
            24.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket("mix", "干湿比", 1.0, 0.0, 1.0, ParameterUnit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("comp", node_types::DYNAMICS_COMPRESSOR),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])?;

    b.wires(&[
        ("in", "audio", "comp", "audio"),
        ("in", "threshold_db", "comp", "threshold_db"),
        ("in", "ratio", "comp", "ratio"),
        ("in", "attack_ms", "comp", "attack_ms"),
        ("in", "release_ms", "comp", "release_ms"),
        ("in", "knee_db", "comp", "knee_db"),
        ("in", "makeup_db", "comp", "makeup_db"),
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("comp", "out", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_COMPRESSOR)?,
        "透明立体声压缩器",
        false,
        interface,
        b.build(),
    ))
}

/// 透明侧链压缩器：主立体声输入 + 外部侧链 `io.sidechain_in` -> `dynamics.compressor` -> 干湿比 `mix` -> 输出。
pub(super) fn build_fx_sidechain_compressor() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl_socket(
            "threshold_db",
            "阈值",
            -24.0,
            -60.0,
            0.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket("ratio", "压缩比", 6.0, 1.0, 20.0, ParameterUnit::Generic),
        ctrl_socket(
            "attack_ms",
            "启动时间",
            5.0,
            0.1,
            200.0,
            ParameterUnit::Milliseconds,
        ),
        ctrl_socket(
            "release_ms",
            "释放时间",
            120.0,
            5.0,
            2000.0,
            ParameterUnit::Milliseconds,
        ),
        ctrl_socket(
            "knee_db",
            "拐点宽度",
            6.0,
            0.0,
            24.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket(
            "makeup_db",
            "补偿增益",
            0.0,
            -12.0,
            24.0,
            ParameterUnit::Decibels,
        ),
        ctrl_socket("mix", "干湿比", 1.0, 0.0, 1.0, ParameterUnit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sc_in", node_types::IO_SIDECHAIN_IN),
        ("comp", node_types::DYNAMICS_COMPRESSOR),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])?;

    b.wires(&[
        ("in", "audio", "comp", "audio"),
        ("sc_in", "out", "comp", "sidechain"),
        ("in", "threshold_db", "comp", "threshold_db"),
        ("in", "ratio", "comp", "ratio"),
        ("in", "attack_ms", "comp", "attack_ms"),
        ("in", "release_ms", "comp", "release_ms"),
        ("in", "knee_db", "comp", "knee_db"),
        ("in", "makeup_db", "comp", "makeup_db"),
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("comp", "out", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_SIDECHAIN_COMPRESSOR)?,
        "透明侧链压缩器",
        false,
        interface,
        b.build(),
    ))
}

/// 透明温暖饱和器：左右拆分 -> 高增益 `math.mul` 驱动 `math.tanh` -> 音色低通 -> 干湿混合 -> 输出电平。
pub(super) fn build_fx_saturator() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl_socket("drive", "驱动强度", 2.5, 0.5, 12.0, ParameterUnit::Generic),
        ctrl_socket(
            "tone",
            "音色滤波",
            8000.0,
            800.0,
            20_000.0,
            ParameterUnit::Hertz,
        ),
        ctrl_socket("mix", "干湿比", 0.65, 0.0, 1.0, ParameterUnit::Generic),
        ctrl_socket("output", "输出电平", 0.8, 0.0, 2.0, ParameterUnit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    add_saturator_nodes(&mut b)?;
    wire_saturator_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_SATURATOR)?,
        "透明温暖饱和器",
        false,
        interface,
        b.build(),
    ))
}

fn add_saturator_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("split", node_types::MONO_TO_STEREO_SPLIT),
        ("drive_l", node_types::MATH_MUL),
        ("drive_r", node_types::MATH_MUL),
        ("sat_l", node_types::MATH_TANH),
        ("sat_r", node_types::MATH_TANH),
        ("wet_stereo", node_types::STEREO_MIX),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out_gain", node_types::STEREO_GAIN),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("tone_l", node_types::FILTER_BIQUAD_LOWPASS, &[("q", 0.707)])?;
    b.node_with("tone_r", node_types::FILTER_BIQUAD_LOWPASS, &[("q", 0.707)])?;
    b.node_with("pan_l", node_types::STEREO_PAN, &[("pan", -1.0)])?;
    b.node_with("pan_r", node_types::STEREO_PAN, &[("pan", 1.0)])?;
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])
}

fn wire_saturator_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "audio", "split", "audio"),
        // 左声道驱动 -> tanh 软削波 -> 音色低通
        ("split", "left", "drive_l", "a"),
        ("in", "drive", "drive_l", "b"),
        ("drive_l", "out", "sat_l", "x"),
        ("sat_l", "out", "tone_l", "audio"),
        ("in", "tone", "tone_l", "cutoff"),
        ("tone_l", "out", "pan_l", "audio"),
        // 右声道驱动 -> tanh 软削波 -> 音色低通
        ("split", "right", "drive_r", "a"),
        ("in", "drive", "drive_r", "b"),
        ("drive_r", "out", "sat_r", "x"),
        ("sat_r", "out", "tone_r", "audio"),
        ("in", "tone", "tone_r", "cutoff"),
        ("tone_r", "out", "pan_r", "audio"),
        // 重建湿声立体声 -> 干湿比混合 -> 输出增益
        ("pan_l", "out", "wet_stereo", "audio"),
        ("pan_r", "out", "wet_stereo", "audio"),
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("wet_stereo", "out", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out_gain", "audio"),
        ("in", "output", "out_gain", "gain"),
        ("out_gain", "out", "out", "audio"),
    ])
}
