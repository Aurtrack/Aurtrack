use aurtrack_core::{GroupId, ParameterUnit as Unit};

use super::{
    GraphBuilder, PRESET_FX_BITCRUSHER, PRESET_FX_GATE, PRESET_FX_LIMITER, PRESET_FX_PHASER,
    ctrl_socket as ctrl, stereo_fx_interface,
};
use crate::error::GraphError;
use crate::graph::NodeGroup;
use crate::registry::node_types;
use crate::types::{RepeatCarrySlot, RepeatZoneSpec, SocketType};

/// 透明母带限制器：`dynamics.limiter` 立体声峰值限制 + 干湿比并行混合。
pub(super) fn build_fx_limiter() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl("drive_db", "输入驱动", 0.0, 0.0, 24.0, Unit::Decibels),
        ctrl("ceiling_db", "输出上限", -1.0, -24.0, 0.0, Unit::Decibels),
        ctrl(
            "release_ms",
            "释放时间",
            80.0,
            5.0,
            1000.0,
            Unit::Milliseconds,
        ),
        ctrl("mix", "干湿比", 1.0, 0.0, 1.0, Unit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("lim", node_types::DYNAMICS_LIMITER),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])?;

    b.wires(&[
        ("in", "audio", "lim", "audio"),
        ("in", "drive_db", "lim", "drive_db"),
        ("in", "ceiling_db", "lim", "ceiling_db"),
        ("in", "release_ms", "lim", "release_ms"),
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("lim", "out", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_LIMITER)?,
        "透明母带限制器",
        false,
        interface,
        b.build(),
    ))
}

/// 透明噪声门：`io.sidechain_in` 外部侧链（未接入时回退主音频）-> `dynamics.gate` -> 干湿混合。
pub(super) fn build_fx_gate() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl("threshold_db", "阈值", -40.0, -80.0, 0.0, Unit::Decibels),
        ctrl("ratio", "扩展比", 10.0, 1.0, 20.0, Unit::Generic),
        ctrl("attack_ms", "启动时间", 2.0, 0.1, 200.0, Unit::Milliseconds),
        ctrl("hold_ms", "保持时间", 40.0, 0.0, 500.0, Unit::Milliseconds),
        ctrl(
            "release_ms",
            "释放时间",
            120.0,
            5.0,
            2000.0,
            Unit::Milliseconds,
        ),
        ctrl("range_db", "衰减深度", -60.0, -80.0, 0.0, Unit::Decibels),
        ctrl("mix", "干湿比", 1.0, 0.0, 1.0, Unit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sc_in", node_types::IO_SIDECHAIN_IN),
        ("gate", node_types::DYNAMICS_GATE),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])?;

    b.wires(&[
        ("in", "audio", "gate", "audio"),
        ("sc_in", "out", "gate", "sidechain"),
        ("in", "threshold_db", "gate", "threshold_db"),
        ("in", "ratio", "gate", "ratio"),
        ("in", "attack_ms", "gate", "attack_ms"),
        ("in", "hold_ms", "gate", "hold_ms"),
        ("in", "release_ms", "gate", "release_ms"),
        ("in", "range_db", "gate", "range_db"),
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("gate", "out", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_GATE)?,
        "透明噪声门",
        false,
        interface,
        b.build(),
    ))
}

/// 透明四级移相器：4 阶 `RepeatZone` 级联双声道 `filter.biquad.allpass` + 反相立体声正弦 LFO 扫频 + 干湿混合。
pub(super) fn build_fx_phaser() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl("rate", "调制速率", 0.5, 0.05, 8.0, Unit::Hertz),
        ctrl("depth", "调制深度", 0.7, 0.0, 1.0, Unit::Generic),
        ctrl("center_hz", "中心频率", 900.0, 200.0, 4000.0, Unit::Hertz),
        ctrl("q", "共振 Q 值", 1.2, 0.3, 6.0, Unit::Generic),
        ctrl("mix", "干湿比", 0.5, 0.0, 1.0, Unit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    add_phaser_nodes(&mut b)?;
    wire_phaser_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_PHASER)?,
        "透明四级移相器",
        false,
        interface,
        b.build(),
    ))
}

fn add_phaser_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    let repeat_spec = RepeatZoneSpec::new(
        "phaser_stages",
        4,
        vec![
            RepeatCarrySlot::new("sig_l", "左声道级联信号", SocketType::AudioMono),
            RepeatCarrySlot::new("sig_r", "右声道级联信号", SocketType::AudioMono),
        ],
    );
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("split", node_types::MONO_TO_STEREO_SPLIT),
        ("depth_l", node_types::MATH_MUL),
        ("depth_r", node_types::MATH_MUL),
        ("exp_l", node_types::MATH_EXP),
        ("exp_r", node_types::MATH_EXP),
        ("base_hz_l", node_types::MATH_MUL),
        ("base_hz_r", node_types::MATH_MUL),
        ("freq_l_raw", node_types::MATH_MUL),
        ("freq_r_raw", node_types::MATH_MUL),
        ("ap_l", node_types::FILTER_BIQUAD_ALLPASS),
        ("ap_r", node_types::FILTER_BIQUAD_ALLPASS),
        ("wet_stereo", node_types::STEREO_MIX),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("lfo_l", node_types::OSC_SINE, &[("phase", 0.0)])?;
    b.node_with("lfo_r", node_types::OSC_SINE, &[("phase", 0.5)])?;
    b.node_with("sweep_l", node_types::MATH_MUL, &[("b", 1.1)])?;
    b.node_with("sweep_r", node_types::MATH_MUL, &[("b", 1.1)])?;
    b.repeat_node("rep_in", node_types::ZONE_REPEAT_INPUT, repeat_spec.clone())?;
    b.repeat_node("rep_out", node_types::ZONE_REPEAT_OUTPUT, repeat_spec)?;
    b.node_with("stage_step", node_types::MATH_MUL, &[("b", 0.15)])?;
    b.node_with("stage_scale", node_types::MATH_ADD, &[("b", 0.8)])?;
    b.node_with(
        "freq_l",
        node_types::MATH_CLAMP,
        &[("min", 20.0), ("max", 18_000.0)],
    )?;
    b.node_with(
        "freq_r",
        node_types::MATH_CLAMP,
        &[("min", 20.0), ("max", 18_000.0)],
    )?;
    b.node_with("pan_l", node_types::STEREO_PAN, &[("pan", -1.0)])?;
    b.node_with("pan_r", node_types::STEREO_PAN, &[("pan", 1.0)])?;
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])
}

fn wire_phaser_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        // 拆分立体声作为四级全通重复区的左右单声道初始携带值
        ("in", "audio", "split", "audio"),
        ("split", "left", "rep_in", "sig_l"),
        ("split", "right", "rep_in", "sig_r"),
        // 反相双正弦 LFO 以指数比例围绕 center_hz 调制截止频率
        ("in", "rate", "lfo_l", "freq"),
        ("in", "rate", "lfo_r", "freq"),
        ("lfo_l", "out", "depth_l", "a"),
        ("in", "depth", "depth_l", "b"),
        ("lfo_r", "out", "depth_r", "a"),
        ("in", "depth", "depth_r", "b"),
        ("depth_l", "out", "sweep_l", "a"),
        ("depth_r", "out", "sweep_r", "a"),
        ("sweep_l", "out", "exp_l", "x"),
        ("sweep_r", "out", "exp_r", "x"),
        ("in", "center_hz", "base_hz_l", "a"),
        ("exp_l", "out", "base_hz_l", "b"),
        ("in", "center_hz", "base_hz_r", "a"),
        ("exp_r", "out", "base_hz_r", "b"),
        // 4 级全通级联：每级按 (0.8 + 0.15 * iteration) 错开中心频率
        ("rep_in", "iteration", "stage_step", "a"),
        ("stage_step", "out", "stage_scale", "a"),
        ("base_hz_l", "out", "freq_l_raw", "a"),
        ("stage_scale", "out", "freq_l_raw", "b"),
        ("base_hz_r", "out", "freq_r_raw", "a"),
        ("stage_scale", "out", "freq_r_raw", "b"),
        ("freq_l_raw", "out", "freq_l", "value"),
        ("freq_r_raw", "out", "freq_r", "value"),
        ("rep_in", "sig_l", "ap_l", "audio"),
        ("freq_l", "out", "ap_l", "cutoff"),
        ("in", "q", "ap_l", "q"),
        ("rep_in", "sig_r", "ap_r", "audio"),
        ("freq_r", "out", "ap_r", "cutoff"),
        ("in", "q", "ap_r", "q"),
        ("ap_l", "out", "rep_out", "sig_l"),
        ("ap_r", "out", "rep_out", "sig_r"),
        // 硬左/硬右声像重建湿声并执行干湿混合
        ("rep_out", "sig_l", "pan_l", "audio"),
        ("rep_out", "sig_r", "pan_r", "audio"),
        ("pan_l", "out", "wet_stereo", "audio"),
        ("pan_r", "out", "wet_stereo", "audio"),
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("wet_stereo", "out", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])
}

/// 透明降采样破碎器：`dynamics.bitcrush` -> 双声道温暖音色低通滤波 -> 干湿比并行混合。
pub(super) fn build_fx_bitcrusher() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl("bits", "量化位深", 12.0, 1.0, 24.0, Unit::Generic),
        ctrl("downsample", "降采样倍数", 4.0, 1.0, 64.0, Unit::Generic),
        ctrl("tone", "音色低通", 8500.0, 500.0, 20_000.0, Unit::Hertz),
        ctrl("mix", "干湿比", 0.85, 0.0, 1.0, Unit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("split", node_types::MONO_TO_STEREO_SPLIT),
        ("wet_stereo", node_types::STEREO_MIX),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("crush", node_types::DYNAMICS_BITCRUSH, &[("mix", 1.0)])?;
    b.node_with("tone_l", node_types::FILTER_BIQUAD_LOWPASS, &[("q", 0.707)])?;
    b.node_with("tone_r", node_types::FILTER_BIQUAD_LOWPASS, &[("q", 0.707)])?;
    b.node_with("pan_l", node_types::STEREO_PAN, &[("pan", -1.0)])?;
    b.node_with("pan_r", node_types::STEREO_PAN, &[("pan", 1.0)])?;
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])?;

    b.wires(&[
        ("in", "audio", "crush", "audio"),
        ("in", "bits", "crush", "bits"),
        ("in", "downsample", "crush", "downsample"),
        ("crush", "out", "split", "audio"),
        ("split", "left", "tone_l", "audio"),
        ("in", "tone", "tone_l", "cutoff"),
        ("tone_l", "out", "pan_l", "audio"),
        ("split", "right", "tone_r", "audio"),
        ("in", "tone", "tone_r", "cutoff"),
        ("tone_r", "out", "pan_r", "audio"),
        ("pan_l", "out", "wet_stereo", "audio"),
        ("pan_r", "out", "wet_stereo", "audio"),
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("wet_stereo", "out", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_BITCRUSHER)?,
        "透明降采样破碎器",
        false,
        interface,
        b.build(),
    ))
}
