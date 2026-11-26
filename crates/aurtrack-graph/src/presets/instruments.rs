use std::f64::consts::TAU;

use aurtrack_core::{GroupId, ParameterUnit};

use super::{GraphBuilder, PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC, PRESET_SYNTH_BASIC};
use crate::error::GraphError;
use crate::graph::{GroupSocket, NodeGroup, NodeGroupInterface};
use crate::registry::node_types;
use crate::types::{RepeatCarrySlot, RepeatZoneSpec, SocketType};

/// 透明立体声减法合成器：锯齿波 + 轻微失谐正弦波 -> 低通滤波 -> ADSR 包络 -> 立体声声像。
pub(super) fn build_synth_basic() -> Result<NodeGroup, GraphError> {
    let interface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("note", "音符输入", SocketType::Note),
            GroupSocket::new("detune_ratio", "副振荡器失谐比", SocketType::Control).with_range(
                1.004,
                0.95,
                1.05,
                ParameterUnit::Generic,
            ),
            GroupSocket::new("sub_mix", "副振荡器比例", SocketType::Control).with_range(
                0.35,
                0.0,
                1.0,
                ParameterUnit::Percent,
            ),
            GroupSocket::new("cutoff", "滤波截止频率", SocketType::Control).with_range(
                2200.0,
                20.0,
                20_000.0,
                ParameterUnit::Hertz,
            ),
            GroupSocket::new("q", "滤波共振", SocketType::Control).with_range(
                0.85,
                0.1,
                20.0,
                ParameterUnit::Generic,
            ),
            GroupSocket::new("attack", "起音时间", SocketType::Control).with_range(
                0.01,
                0.001,
                10.0,
                ParameterUnit::Seconds,
            ),
            GroupSocket::new("decay", "衰减时间", SocketType::Control).with_range(
                0.18,
                0.001,
                10.0,
                ParameterUnit::Seconds,
            ),
            GroupSocket::new("sustain", "持续电平", SocketType::Control).with_range(
                0.65,
                0.0,
                1.0,
                ParameterUnit::Generic,
            ),
            GroupSocket::new("release", "释音时间", SocketType::Control).with_range(
                0.25,
                0.001,
                10.0,
                ParameterUnit::Seconds,
            ),
            GroupSocket::new("pan", "声像", SocketType::Control).with_range(
                0.0,
                -1.0,
                1.0,
                ParameterUnit::Pan,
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
        ("sep", node_types::NOTE_SEPARATE),
        ("osc_saw", node_types::OSC_SAW),
        ("detune_freq", node_types::MATH_MUL),
        ("osc_sine", node_types::OSC_SINE),
        ("sine_scaled", node_types::MATH_MUL),
        ("osc_sum", node_types::MATH_ADD),
        ("lpf", node_types::FILTER_BIQUAD_LOWPASS),
        ("adsr", node_types::ENV_ADSR),
        ("env_vel", node_types::MATH_MUL),
        ("amp", node_types::MATH_MUL),
        ("pan", node_types::STEREO_PAN),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("osc_norm", node_types::MATH_MUL, &[("b", 0.65)])?;

    b.wires(&[
        ("in", "note", "sep", "note"),
        ("sep", "pitch_hz", "osc_saw", "freq"),
        ("sep", "pitch_hz", "detune_freq", "a"),
        ("in", "detune_ratio", "detune_freq", "b"),
        ("detune_freq", "out", "osc_sine", "freq"),
        ("osc_sine", "out", "sine_scaled", "a"),
        ("in", "sub_mix", "sine_scaled", "b"),
        ("osc_saw", "out", "osc_sum", "a"),
        ("sine_scaled", "out", "osc_sum", "b"),
        ("osc_sum", "out", "osc_norm", "a"),
        ("osc_norm", "out", "lpf", "audio"),
        ("in", "cutoff", "lpf", "cutoff"),
        ("in", "q", "lpf", "q"),
        ("sep", "gate", "adsr", "gate"),
        ("in", "attack", "adsr", "attack"),
        ("in", "decay", "adsr", "decay"),
        ("in", "sustain", "adsr", "sustain"),
        ("in", "release", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("lpf", "out", "amp", "a"),
        ("env_vel", "out", "amp", "b"),
        ("amp", "out", "pan", "audio"),
        ("in", "pan", "pan", "pan"),
        ("pan", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_SYNTH_BASIC)?,
        "基础减法合成器",
        true,
        interface,
        b.build(),
    ))
}

/// 透明多泛音钢琴：重复区迭代 8 阶泛音（非谐性失谐 + 阶次相关指数衰减）-> ADSR -> 立体声声像。
pub(super) fn build_piano_transparent() -> Result<NodeGroup, GraphError> {
    let interface =
        NodeGroupInterface::new(
            vec![
                GroupSocket::new("note", "音符输入", SocketType::Note),
                GroupSocket::new("inharmonicity", "琴弦非谐性系数", SocketType::Control)
                    .with_range(0.0004, 0.0, 0.01, ParameterUnit::Generic),
                GroupSocket::new("decay_rate", "泛音衰减速率", SocketType::Control).with_range(
                    1.4,
                    0.05,
                    12.0,
                    ParameterUnit::Generic,
                ),
                GroupSocket::new("release", "释音时间", SocketType::Control).with_range(
                    0.35,
                    0.01,
                    6.0,
                    ParameterUnit::Seconds,
                ),
                GroupSocket::new("pan", "声像", SocketType::Control).with_range(
                    0.0,
                    -1.0,
                    1.0,
                    ParameterUnit::Pan,
                ),
            ],
            vec![GroupSocket::new(
                "audio",
                "立体声输出",
                SocketType::AudioStereo,
            )],
        );

    let mut b = GraphBuilder::new();
    add_piano_nodes(&mut b)?;
    wire_piano_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_PIANO_TRANSPARENT)?,
        "透明多泛音钢琴",
        true,
        interface,
        b.build(),
    ))
}

fn add_piano_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    let repeat_spec = RepeatZoneSpec::new(
        "piano_partials",
        8,
        vec![RepeatCarrySlot::new("acc", "泛音累加和", SocketType::AudioMono).with_default(0.0)],
    );
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("n_sq", node_types::MATH_MUL),
        ("inharm_term", node_types::MATH_MUL),
        ("base_partial_hz", node_types::MATH_MUL),
        ("partial_hz", node_types::MATH_MUL),
        ("phase", node_types::MATH_MUL),
        ("partial_wave", node_types::MATH_SIN),
        ("decay_n", node_types::MATH_MUL),
        ("decay_arg", node_types::MATH_MUL),
        ("partial_decay", node_types::MATH_EXP),
        ("partial_gain", node_types::MATH_MUL),
        ("partial_sig", node_types::MATH_MUL),
        ("acc_next", node_types::MATH_ADD),
        ("env_vel", node_types::MATH_MUL),
        ("amp", node_types::MATH_MUL),
        ("pan", node_types::STEREO_PAN),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("init_zero", node_types::VALUE_FLOAT, &[("value", 0.0)])?;
    b.repeat_node("rep_in", node_types::ZONE_REPEAT_INPUT, repeat_spec.clone())?;
    b.repeat_node("rep_out", node_types::ZONE_REPEAT_OUTPUT, repeat_spec)?;
    b.node_with("harmonic_n", node_types::MATH_ADD, &[("b", 1.0)])?;
    b.node_with("detune_factor", node_types::MATH_ADD, &[("b", 1.0)])?;
    b.node_with("omega", node_types::MATH_MUL, &[("b", TAU)])?;
    b.node_with("neg_rate", node_types::MATH_MUL, &[("b", -1.0)])?;
    b.node_with("rolloff", node_types::MATH_DIV, &[("a", 1.0)])?;
    b.node_with("norm", node_types::MATH_MUL, &[("b", 0.35)])?;
    b.node_with(
        "adsr",
        node_types::ENV_ADSR,
        &[("attack", 0.004), ("decay", 0.6), ("sustain", 0.25)],
    )
}

fn wire_piano_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "note", "sep", "note"),
        ("init_zero", "value", "rep_in", "acc"),
        // 泛音阶数 n = iteration + 1，以及琴弦非谐性因子 1 + B * n^2
        ("rep_in", "iteration", "harmonic_n", "a"),
        ("harmonic_n", "out", "n_sq", "a"),
        ("harmonic_n", "out", "n_sq", "b"),
        ("n_sq", "out", "inharm_term", "a"),
        ("in", "inharmonicity", "inharm_term", "b"),
        ("inharm_term", "out", "detune_factor", "a"),
        // 泛音频率 f_n = pitch_hz * n * (1 + B * n^2)，正弦相位 2*pi*f_n*time
        ("sep", "pitch_hz", "base_partial_hz", "a"),
        ("harmonic_n", "out", "base_partial_hz", "b"),
        ("base_partial_hz", "out", "partial_hz", "a"),
        ("detune_factor", "out", "partial_hz", "b"),
        ("partial_hz", "out", "omega", "a"),
        ("omega", "out", "phase", "a"),
        ("sep", "time", "phase", "b"),
        ("phase", "out", "partial_wave", "x"),
        // 高次泛音衰减更快：exp(-decay_rate * n * time) / n
        ("in", "decay_rate", "neg_rate", "a"),
        ("neg_rate", "out", "decay_n", "a"),
        ("harmonic_n", "out", "decay_n", "b"),
        ("decay_n", "out", "decay_arg", "a"),
        ("sep", "time", "decay_arg", "b"),
        ("decay_arg", "out", "partial_decay", "x"),
        ("harmonic_n", "out", "rolloff", "b"),
        ("partial_decay", "out", "partial_gain", "a"),
        ("rolloff", "out", "partial_gain", "b"),
        ("partial_wave", "out", "partial_sig", "a"),
        ("partial_gain", "out", "partial_sig", "b"),
        // 跨迭代累加并送出重复区
        ("rep_in", "acc", "acc_next", "a"),
        ("partial_sig", "out", "acc_next", "b"),
        ("acc_next", "out", "rep_out", "acc"),
        // 归一化、整音包络与声像定位
        ("rep_out", "acc", "norm", "a"),
        ("sep", "gate", "adsr", "gate"),
        ("in", "release", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("norm", "out", "amp", "a"),
        ("env_vel", "out", "amp", "b"),
        ("amp", "out", "pan", "audio"),
        ("in", "pan", "pan", "pan"),
        ("pan", "out", "out", "audio"),
    ])
}

/// 透明立体声采样器：音符拆解 -> 采样回放 -> ADSR 包络与力度调制 -> 立体声增益。
pub(super) fn build_sampler_basic() -> Result<NodeGroup, GraphError> {
    let interface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("note", "音符输入", SocketType::Note),
            GroupSocket::new("root_hz", "采样根频", SocketType::Control).with_range(
                261.625_565,
                8.0,
                24_000.0,
                ParameterUnit::Hertz,
            ),
            GroupSocket::new("gain", "输出增益", SocketType::Control).with_range(
                1.0,
                0.0,
                4.0,
                ParameterUnit::Generic,
            ),
            GroupSocket::new("attack", "起音时间", SocketType::Control).with_range(
                0.005,
                0.001,
                10.0,
                ParameterUnit::Seconds,
            ),
            GroupSocket::new("decay", "衰减时间", SocketType::Control).with_range(
                0.1,
                0.001,
                10.0,
                ParameterUnit::Seconds,
            ),
            GroupSocket::new("sustain", "持续电平", SocketType::Control).with_range(
                1.0,
                0.0,
                1.0,
                ParameterUnit::Generic,
            ),
            GroupSocket::new("release", "释音时间", SocketType::Control).with_range(
                0.2,
                0.001,
                10.0,
                ParameterUnit::Seconds,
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
        ("sep", node_types::NOTE_SEPARATE),
        ("sampler", node_types::BUFFER_SAMPLE),
        ("adsr", node_types::ENV_ADSR),
        ("env_vel", node_types::MATH_MUL),
        ("total_gain", node_types::MATH_MUL),
        ("amp", node_types::STEREO_GAIN),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }

    b.wires(&[
        ("in", "note", "sep", "note"),
        ("sep", "gate", "sampler", "gate"),
        ("sep", "pitch_hz", "sampler", "pitch_hz"),
        ("in", "root_hz", "sampler", "root_hz"),
        ("sep", "gate", "adsr", "gate"),
        ("in", "attack", "adsr", "attack"),
        ("in", "decay", "adsr", "decay"),
        ("in", "sustain", "adsr", "sustain"),
        ("in", "release", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("env_vel", "out", "total_gain", "a"),
        ("in", "gain", "total_gain", "b"),
        ("sampler", "out", "amp", "audio"),
        ("total_gain", "out", "amp", "gain"),
        ("amp", "out", "out", "audio"),
    ])?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_SAMPLER_BASIC)?,
        "基础立体声采样器",
        true,
        interface,
        b.build(),
    ))
}
