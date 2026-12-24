use aurtrack_core::{GroupId, ParameterUnit as Unit};

use super::{GraphBuilder, PRESET_DRUM_KIT, ctrl_socket as ctrl, instrument_interface};
use crate::error::GraphError;
use crate::graph::NodeGroup;
use crate::registry::node_types;

/// 透明合成鼓组：完全由公开原语拼装，按 GM MIDI 音高分区映射底鼓、军鼓、闭镲与开镲。
///
/// - 底鼓区（`note <= 37`，如 C1 = 36）：扫频正弦鼓身 + 短带通噪声敲击 + `tanh` 软削波
/// - 军鼓区（`38 <= note <= 41`，如 D1 = 38）：约 185 Hz 中频正弦鼓身 + 带通噪声爆发
/// - 闭镲区（`42 <= note <= 45`，如 F#1 = 42）：约 45 ms 短衰减高通金属噪声
/// - 开镲区（`note >= 46`，如 A#1 = 46）：可调长衰减（默认 280 ms）高通金属噪声
pub(super) fn build_drum_kit() -> Result<NodeGroup, GraphError> {
    let interface = instrument_interface(vec![
        ctrl("level", "输出电平", 0.85, 0.0, 2.0, Unit::Generic),
        ctrl("kick_punch", "底鼓冲击", 0.65, 0.0, 1.0, Unit::Generic),
        ctrl("snare_tone", "军鼓音色", 0.5, 0.0, 1.0, Unit::Generic),
        ctrl("hat_decay", "踩镲衰减", 0.28, 0.05, 0.8, Unit::Seconds),
        ctrl("drive", "饱和驱动", 1.3, 1.0, 4.0, Unit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    add_drum_kit_nodes(&mut b)?;
    add_drum_kit_param_nodes(&mut b)?;
    wire_drum_kit_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_DRUM_KIT)?,
        "透明合成鼓组",
        true,
        interface,
        b.build(),
    ))
}

fn add_drum_kit_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("noise", node_types::OSC_NOISE),
        // 底鼓（扫频正弦 + 瞬态敲击）
        ("kick_pitch_env", node_types::MATH_EXP),
        ("kick_sweep_mod", node_types::MATH_MUL),
        ("kick_body", node_types::OSC_SINE),
        ("kick_click_env", node_types::MATH_EXP),
        ("kick_click_shaped", node_types::MATH_MUL),
        ("kick_click", node_types::MATH_MUL),
        ("kick_sum", node_types::MATH_ADD),
        // 军鼓（185 Hz 正弦鼓身 + 带通噪声）
        ("snare_pitch_env", node_types::MATH_EXP),
        ("snare_body_osc", node_types::OSC_SINE),
        ("snare_body_env", node_types::MATH_EXP),
        ("snare_body_decayed", node_types::MATH_MUL),
        ("snare_body", node_types::MATH_MUL),
        ("snare_noise", node_types::MATH_MUL),
        ("snare_sum", node_types::MATH_ADD),
        // 踩镲（高通金属噪声）
        ("hat_raw", node_types::MATH_ADD),
        // 四分区音色与衰减选择 + 总线饱和 + 包络输出
        ("sel_snare_hat", node_types::MATH_SELECT),
        ("voice_raw", node_types::MATH_SELECT),
        ("driven", node_types::MATH_MUL),
        ("sat", node_types::MATH_TANH),
        ("env_vel", node_types::MATH_MUL),
        ("env_level", node_types::MATH_MUL),
        ("amp", node_types::MATH_MUL),
        ("to_stereo", node_types::STEREO_FROM_MONO),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }

    b.node_with("neg_time", node_types::MATH_MUL, &[("b", -1.0)])?;
    b.node_with("cond_gt_37", node_types::MATH_SUB, &[("b", 37.5)])?;
    b.node_with("cond_gt_41", node_types::MATH_SUB, &[("b", 41.5)])?;
    b.node_with("cond_gt_45", node_types::MATH_SUB, &[("b", 45.5)])
}

fn add_drum_kit_param_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.node_with(
        "kick_sweep_hz",
        node_types::MATH_MAP_RANGE,
        &[
            ("from_min", 0.0),
            ("from_max", 1.0),
            ("to_min", 40.0),
            ("to_max", 240.0),
        ],
    )?;
    b.node_with("kick_pitch_arg", node_types::MATH_DIV, &[("b", 0.032)])?;
    b.node_with("kick_freq", node_types::MATH_ADD, &[("b", 50.0)])?;
    b.node_with(
        "kick_click_bpf",
        node_types::FILTER_BIQUAD_BANDPASS,
        &[("cutoff", 2600.0), ("q", 1.4)],
    )?;
    b.node_with("kick_click_arg", node_types::MATH_DIV, &[("b", 0.005)])?;
    b.node_with("kick_click_gain", node_types::MATH_MUL, &[("b", 0.28)])?;

    b.node_with("snare_pitch_arg", node_types::MATH_DIV, &[("b", 0.015)])?;
    b.node_with("snare_sweep", node_types::MATH_MUL, &[("b", 55.0)])?;
    b.node_with("snare_freq", node_types::MATH_ADD, &[("b", 185.0)])?;
    b.node_with("snare_body_arg", node_types::MATH_DIV, &[("b", 0.075)])?;
    b.node_with(
        "snare_body_mix",
        node_types::MATH_MAP_RANGE,
        &[
            ("from_min", 0.0),
            ("from_max", 1.0),
            ("to_min", 0.85),
            ("to_max", 0.35),
        ],
    )?;
    b.node_with(
        "snare_cutoff",
        node_types::MATH_MAP_RANGE,
        &[
            ("from_min", 0.0),
            ("from_max", 1.0),
            ("to_min", 1200.0),
            ("to_max", 4800.0),
        ],
    )?;
    b.node_with(
        "snare_bpf",
        node_types::FILTER_BIQUAD_BANDPASS,
        &[("q", 0.9)],
    )?;
    b.node_with(
        "snare_noise_mix",
        node_types::MATH_MAP_RANGE,
        &[
            ("from_min", 0.0),
            ("from_max", 1.0),
            ("to_min", 0.45),
            ("to_max", 1.15),
        ],
    )?;

    b.node_with(
        "hat_metal_osc",
        node_types::OSC_SQUARE,
        &[("freq", 3370.0), ("pulse_width", 0.5)],
    )?;
    b.node_with("hat_metal_scaled", node_types::MATH_MUL, &[("b", 0.35)])?;
    b.node_with(
        "hat_hp",
        node_types::FILTER_BIQUAD_HIGHPASS,
        &[("cutoff", 6800.0), ("q", 1.2)],
    )?;

    b.node_with(
        "sel_hat_decay",
        node_types::MATH_SELECT,
        &[("when_false", 0.045)],
    )?;
    b.node_with(
        "sel_snare_hat_decay",
        node_types::MATH_SELECT,
        &[("when_false", 0.20)],
    )?;
    b.node_with(
        "voice_decay",
        node_types::MATH_SELECT,
        &[("when_false", 0.32)],
    )?;
    b.node_with(
        "adsr",
        node_types::ENV_ADSR,
        &[("attack", 0.001), ("sustain", 0.0)],
    )
}

fn wire_drum_kit_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "note", "sep", "note"),
        ("sep", "time", "neg_time", "a"),
        ("sep", "note_index", "noise", "seed"),
        ("sep", "note_index", "cond_gt_37", "a"),
        ("sep", "note_index", "cond_gt_41", "a"),
        ("sep", "note_index", "cond_gt_45", "a"),
        // 底鼓：50 Hz + sweep(kick_punch) * exp(-t / 0.032) 正弦 + 短瞬态带通噪声
        ("in", "kick_punch", "kick_sweep_hz", "value"),
        ("neg_time", "out", "kick_pitch_arg", "a"),
        ("kick_pitch_arg", "out", "kick_pitch_env", "x"),
        ("kick_pitch_env", "out", "kick_sweep_mod", "a"),
        ("kick_sweep_hz", "out", "kick_sweep_mod", "b"),
        ("kick_sweep_mod", "out", "kick_freq", "a"),
        ("kick_freq", "out", "kick_body", "freq"),
        ("noise", "out", "kick_click_bpf", "audio"),
        ("neg_time", "out", "kick_click_arg", "a"),
        ("kick_click_arg", "out", "kick_click_env", "x"),
        ("kick_click_bpf", "out", "kick_click_shaped", "a"),
        ("kick_click_env", "out", "kick_click_shaped", "b"),
        ("in", "kick_punch", "kick_click_gain", "a"),
        ("kick_click_shaped", "out", "kick_click", "a"),
        ("kick_click_gain", "out", "kick_click", "b"),
        ("kick_body", "out", "kick_sum", "a"),
        ("kick_click", "out", "kick_sum", "b"),
        // 军鼓：185 Hz 正弦鼓身 + 可调音色带通噪声爆发
        ("neg_time", "out", "snare_pitch_arg", "a"),
        ("snare_pitch_arg", "out", "snare_pitch_env", "x"),
        ("snare_pitch_env", "out", "snare_sweep", "a"),
        ("snare_sweep", "out", "snare_freq", "a"),
        ("snare_freq", "out", "snare_body_osc", "freq"),
        ("neg_time", "out", "snare_body_arg", "a"),
        ("snare_body_arg", "out", "snare_body_env", "x"),
        ("snare_body_osc", "out", "snare_body_decayed", "a"),
        ("snare_body_env", "out", "snare_body_decayed", "b"),
        ("in", "snare_tone", "snare_body_mix", "value"),
        ("snare_body_decayed", "out", "snare_body", "a"),
        ("snare_body_mix", "out", "snare_body", "b"),
        ("in", "snare_tone", "snare_cutoff", "value"),
        ("noise", "out", "snare_bpf", "audio"),
        ("snare_cutoff", "out", "snare_bpf", "cutoff"),
        ("in", "snare_tone", "snare_noise_mix", "value"),
        ("snare_bpf", "out", "snare_noise", "a"),
        ("snare_noise_mix", "out", "snare_noise", "b"),
        ("snare_body", "out", "snare_sum", "a"),
        ("snare_noise", "out", "snare_sum", "b"),
        // 闭/开踩镲：高频金属方波 + 白噪声 -> 6.8 kHz 高通滤波
        ("hat_metal_osc", "out", "hat_metal_scaled", "a"),
        ("noise", "out", "hat_raw", "a"),
        ("hat_metal_scaled", "out", "hat_raw", "b"),
        ("hat_raw", "out", "hat_hp", "audio"),
        // 按 GM 音高阈值选择声部与对应包络衰减时长
        ("cond_gt_41", "out", "sel_snare_hat", "condition"),
        ("hat_hp", "out", "sel_snare_hat", "when_true"),
        ("snare_sum", "out", "sel_snare_hat", "when_false"),
        ("cond_gt_37", "out", "voice_raw", "condition"),
        ("sel_snare_hat", "out", "voice_raw", "when_true"),
        ("kick_sum", "out", "voice_raw", "when_false"),
        ("cond_gt_45", "out", "sel_hat_decay", "condition"),
        ("in", "hat_decay", "sel_hat_decay", "when_true"),
        ("cond_gt_41", "out", "sel_snare_hat_decay", "condition"),
        ("sel_hat_decay", "out", "sel_snare_hat_decay", "when_true"),
        ("cond_gt_37", "out", "voice_decay", "condition"),
        ("sel_snare_hat_decay", "out", "voice_decay", "when_true"),
        // 驱动软削波 + 零持续衰减 ADSR + 力度与总电平 -> 立体声输出
        ("voice_raw", "out", "driven", "a"),
        ("in", "drive", "driven", "b"),
        ("driven", "out", "sat", "x"),
        ("sep", "gate", "adsr", "gate"),
        ("voice_decay", "out", "adsr", "decay"),
        ("voice_decay", "out", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("env_vel", "out", "env_level", "a"),
        ("in", "level", "env_level", "b"),
        ("sat", "out", "amp", "a"),
        ("env_level", "out", "amp", "b"),
        ("amp", "out", "to_stereo", "audio"),
        ("to_stereo", "out", "out", "audio"),
    ])
}
