use aurtrack_core::{GroupId, ParameterUnit};

use super::{
    GraphBuilder, PRESET_FX_CHORUS, PRESET_FX_DELAY, PRESET_FX_GAIN, PRESET_FX_LOWPASS,
    PRESET_FX_REVERB,
};
use crate::error::GraphError;
use crate::graph::{GroupSocket, NodeGroup, NodeGroupInterface};
use crate::registry::node_types;
use crate::types::{RepeatCarrySlot, RepeatZoneSpec, SocketType};

fn ctrl(
    id: &str,
    name: &str,
    default: f64,
    min: f64,
    max: f64,
    unit: ParameterUnit,
) -> GroupSocket {
    GroupSocket::new(id, name, SocketType::Control).with_range(default, min, max, unit)
}

fn stereo_fx_interface(controls: Vec<GroupSocket>) -> NodeGroupInterface {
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

/// 透明立体声低通滤波效果器：拆分为左右单声道 -> 并行二阶低通 -> 硬左/硬右声像重建 -> 立体声混合。
pub(super) fn build_fx_lowpass() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl(
            "cutoff",
            "截止频率",
            2000.0,
            20.0,
            20_000.0,
            ParameterUnit::Hertz,
        ),
        ctrl("q", "共振 Q 值", 0.707, 0.1, 20.0, ParameterUnit::Generic),
    ]);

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
pub(super) fn build_fx_delay() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl(
            "time_ms",
            "延迟时间",
            280.0,
            1.0,
            2000.0,
            ParameterUnit::Milliseconds,
        ),
        ctrl(
            "feedback",
            "反馈量",
            0.35,
            0.0,
            0.95,
            ParameterUnit::Percent,
        ),
        ctrl("mix", "干湿比", 0.25, 0.0, 1.0, ParameterUnit::Percent),
    ]);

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
pub(super) fn build_fx_gain() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![ctrl(
        "gain",
        "线性增益",
        1.0,
        0.0,
        4.0,
        ParameterUnit::Generic,
    )]);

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

/// 透明多抽头立体声混响：6 阶 `RepeatZone` 错峰反馈梳状延迟 + 双声道低通高频阻尼 + 干湿混合。
pub(super) fn build_fx_reverb() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl(
            "room_ms",
            "房间尺度",
            42.0,
            15.0,
            120.0,
            ParameterUnit::Milliseconds,
        ),
        ctrl("decay", "混响衰减", 0.58, 0.1, 0.88, ParameterUnit::Generic),
        ctrl(
            "damping",
            "高频阻尼",
            4500.0,
            600.0,
            16_000.0,
            ParameterUnit::Hertz,
        ),
        ctrl("mix", "干湿比", 0.35, 0.0, 1.0, ParameterUnit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    add_reverb_nodes(&mut b)?;
    wire_reverb_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_REVERB)?,
        "透明多抽头立体声混响",
        false,
        interface,
        b.build(),
    ))
}

fn add_reverb_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    let repeat_spec = RepeatZoneSpec::new(
        "reverb_taps",
        6,
        vec![RepeatCarrySlot::new(
            "accum",
            "混响累加和",
            SocketType::AudioStereo,
        )],
    );
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("init_stereo", node_types::STEREO_FROM_MONO),
        ("tap_time_raw", node_types::MATH_MUL),
        ("tap_split", node_types::MONO_TO_STEREO_SPLIT),
        ("damp_l", node_types::FILTER_BIQUAD_LOWPASS),
        ("damp_r", node_types::FILTER_BIQUAD_LOWPASS),
        ("tap_stereo", node_types::STEREO_MIX),
        ("accum_next", node_types::STEREO_MIX),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("init_zero", node_types::VALUE_FLOAT, &[("value", 0.0)])?;
    b.repeat_node("rep_in", node_types::ZONE_REPEAT_INPUT, repeat_spec.clone())?;
    b.repeat_node("rep_out", node_types::ZONE_REPEAT_OUTPUT, repeat_spec)?;
    b.node_with("tap_step", node_types::MATH_MUL, &[("b", 0.13)])?;
    b.node_with("tap_factor", node_types::MATH_ADD, &[("b", 0.45)])?;
    b.node_with(
        "tap_time",
        node_types::MATH_CLAMP,
        &[("min", 1.0), ("max", 2000.0)],
    )?;
    b.node_with("tap_delay", node_types::DELAY_STEREO, &[("mix", 1.0)])?;
    b.node_with("pan_l", node_types::STEREO_PAN, &[("pan", -1.0)])?;
    b.node_with("pan_r", node_types::STEREO_PAN, &[("pan", 1.0)])?;
    b.node_with("tap_gain", node_types::STEREO_GAIN, &[("gain", 0.18)])?;
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])
}

fn wire_reverb_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        // 初始化零立体声累加器
        ("init_zero", "value", "init_stereo", "audio"),
        ("init_stereo", "out", "rep_in", "accum"),
        // 抽头延迟时间 = room_ms * (0.45 + 0.13 * iteration)
        ("rep_in", "iteration", "tap_step", "a"),
        ("tap_step", "out", "tap_factor", "a"),
        ("in", "room_ms", "tap_time_raw", "a"),
        ("tap_factor", "out", "tap_time_raw", "b"),
        ("tap_time_raw", "out", "tap_time", "value"),
        // 反馈延迟 -> 左右拆分低通阻尼 -> 硬左/硬右声像重建立体声
        ("in", "audio", "tap_delay", "audio"),
        ("tap_time", "out", "tap_delay", "time_ms"),
        ("in", "decay", "tap_delay", "feedback"),
        ("tap_delay", "out", "tap_split", "audio"),
        ("tap_split", "left", "damp_l", "audio"),
        ("in", "damping", "damp_l", "cutoff"),
        ("tap_split", "right", "damp_r", "audio"),
        ("in", "damping", "damp_r", "cutoff"),
        ("damp_l", "out", "pan_l", "audio"),
        ("damp_r", "out", "pan_r", "audio"),
        ("pan_l", "out", "tap_stereo", "audio"),
        ("pan_r", "out", "tap_stereo", "audio"),
        // 抽头增益归一化并跨迭代累加至 accum
        ("tap_stereo", "out", "tap_gain", "audio"),
        ("rep_in", "accum", "accum_next", "audio"),
        ("tap_gain", "out", "accum_next", "audio"),
        ("accum_next", "out", "rep_out", "accum"),
        // 干湿声混合：(1 - mix) * dry + mix * wet
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("rep_out", "accum", "wet_gain", "audio"),
        ("in", "mix", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])
}

/// 透明立体声合唱：反相双正弦 LFO 调制双路短延迟抽头 -> 立体声混合与干湿比控制。
pub(super) fn build_fx_chorus() -> Result<NodeGroup, GraphError> {
    let interface = stereo_fx_interface(vec![
        ctrl("rate", "调制速率", 0.8, 0.1, 6.0, ParameterUnit::Hertz),
        ctrl(
            "depth_ms",
            "调制深度",
            3.5,
            0.5,
            8.0,
            ParameterUnit::Milliseconds,
        ),
        ctrl("mix", "干湿比", 0.45, 0.0, 1.0, ParameterUnit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    add_chorus_nodes(&mut b)?;
    wire_chorus_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_FX_CHORUS)?,
        "透明立体声合唱",
        false,
        interface,
        b.build(),
    ))
}

fn add_chorus_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("mod_a", node_types::MATH_MUL),
        ("mod_b", node_types::MATH_MUL),
        ("wet_sum", node_types::STEREO_MIX),
        ("dry_gain", node_types::STEREO_GAIN),
        ("wet_gain", node_types::STEREO_GAIN),
        ("dry_wet_mix", node_types::STEREO_MIX),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("lfo_a", node_types::OSC_SINE, &[("phase", 0.0)])?;
    b.node_with("lfo_b", node_types::OSC_SINE, &[("phase", 0.5)])?;
    b.node_with("time_a_raw", node_types::MATH_ADD, &[("b", 12.0)])?;
    b.node_with("time_b_raw", node_types::MATH_ADD, &[("b", 16.0)])?;
    b.node_with(
        "time_a",
        node_types::MATH_CLAMP,
        &[("min", 1.0), ("max", 2000.0)],
    )?;
    b.node_with(
        "time_b",
        node_types::MATH_CLAMP,
        &[("min", 1.0), ("max", 2000.0)],
    )?;
    b.node_with(
        "tap_a",
        node_types::DELAY_STEREO,
        &[("feedback", 0.15), ("mix", 1.0)],
    )?;
    b.node_with(
        "tap_b",
        node_types::DELAY_STEREO,
        &[("feedback", 0.15), ("mix", 1.0)],
    )?;
    b.node_with("dry_inv", node_types::MATH_SUB, &[("a", 1.0)])?;
    b.node_with("wet_scale", node_types::MATH_MUL, &[("b", 0.5)])
}

fn wire_chorus_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        // 反相双 LFO 调制 12 ms / 16 ms 基准延迟
        ("in", "rate", "lfo_a", "freq"),
        ("in", "rate", "lfo_b", "freq"),
        ("lfo_a", "out", "mod_a", "a"),
        ("in", "depth_ms", "mod_a", "b"),
        ("lfo_b", "out", "mod_b", "a"),
        ("in", "depth_ms", "mod_b", "b"),
        ("mod_a", "out", "time_a_raw", "a"),
        ("mod_b", "out", "time_b_raw", "a"),
        ("time_a_raw", "out", "time_a", "value"),
        ("time_b_raw", "out", "time_b", "value"),
        // 双路低反馈延迟并合并湿声
        ("in", "audio", "tap_a", "audio"),
        ("time_a", "out", "tap_a", "time_ms"),
        ("in", "audio", "tap_b", "audio"),
        ("time_b", "out", "tap_b", "time_ms"),
        ("tap_a", "out", "wet_sum", "audio"),
        ("tap_b", "out", "wet_sum", "audio"),
        // 干湿声混合：(1 - mix) * dry + (0.5 * mix) * (tap_a + tap_b)
        ("in", "mix", "dry_inv", "b"),
        ("in", "audio", "dry_gain", "audio"),
        ("dry_inv", "out", "dry_gain", "gain"),
        ("in", "mix", "wet_scale", "a"),
        ("wet_sum", "out", "wet_gain", "audio"),
        ("wet_scale", "out", "wet_gain", "gain"),
        ("dry_gain", "out", "dry_wet_mix", "audio"),
        ("wet_gain", "out", "dry_wet_mix", "audio"),
        ("dry_wet_mix", "out", "out", "audio"),
    ])
}
