use aurtrack_core::{GroupId, ParameterUnit as Unit};

use super::{
    GraphBuilder, PRESET_DRUM_KICK, PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD, ctrl_socket as ctrl,
    instrument_interface,
};
use crate::error::GraphError;
use crate::graph::NodeGroup;
use crate::registry::node_types;
use crate::types::{RepeatCarrySlot, RepeatZoneSpec, SocketType};

/// 透明减法方波主音：LFO 脉宽调制方波 + 八度下三角副低音 -> 共振低通 -> ADSR -> 轻微 `tanh` 润色。
pub(super) fn build_synth_lead() -> Result<NodeGroup, GraphError> {
    let interface = instrument_interface(vec![
        ctrl("pwm_depth", "脉宽调制深度", 0.22, 0.0, 0.42, Unit::Generic),
        ctrl("sub_mix", "副低音比例", 0.35, 0.0, 1.0, Unit::Generic),
        ctrl(
            "cutoff",
            "滤波截止频率",
            2400.0,
            120.0,
            16_000.0,
            Unit::Hertz,
        ),
        ctrl("resonance", "滤波共振", 1.4, 0.3, 10.0, Unit::Generic),
        ctrl("attack", "起音时间", 0.006, 0.001, 5.0, Unit::Seconds),
        ctrl("decay", "衰减时间", 0.22, 0.001, 5.0, Unit::Seconds),
        ctrl("sustain", "持续电平", 0.65, 0.0, 1.0, Unit::Generic),
        ctrl("release", "释音时间", 0.22, 0.001, 5.0, Unit::Seconds),
    ]);

    let mut b = GraphBuilder::new();
    add_lead_nodes(&mut b)?;
    wire_lead_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_SYNTH_LEAD)?,
        "透明减法方波主音",
        true,
        interface,
        b.build(),
    ))
}

fn add_lead_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("pwm_mod", node_types::MATH_MUL),
        ("osc_sq", node_types::OSC_SQUARE),
        ("osc_sub", node_types::OSC_TRIANGLE),
        ("sub_scaled", node_types::MATH_MUL),
        ("osc_sum", node_types::MATH_ADD),
        ("lpf", node_types::FILTER_BIQUAD_LOWPASS),
        ("adsr", node_types::ENV_ADSR),
        ("env_vel", node_types::MATH_MUL),
        ("amp", node_types::MATH_MUL),
        ("glue", node_types::MATH_TANH),
        ("to_stereo", node_types::STEREO_FROM_MONO),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("pwm_lfo", node_types::OSC_SINE, &[("freq", 1.6)])?;
    b.node_with("pwm_pw", node_types::MATH_ADD, &[("b", 0.5)])?;
    b.node_with("sub_freq", node_types::MATH_MUL, &[("b", 0.5)])?;
    b.node_with("env_norm", node_types::MATH_MUL, &[("b", 0.45)])
}

fn wire_lead_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "note", "sep", "note"),
        // 1.6 Hz 正弦 LFO 驱动脉冲宽度：0.5 + lfo * pwm_depth
        ("pwm_lfo", "out", "pwm_mod", "a"),
        ("in", "pwm_depth", "pwm_mod", "b"),
        ("pwm_mod", "out", "pwm_pw", "a"),
        ("sep", "pitch_hz", "osc_sq", "freq"),
        ("pwm_pw", "out", "osc_sq", "pulse_width"),
        // 低八度三角副低音并与主方波求和
        ("sep", "pitch_hz", "sub_freq", "a"),
        ("sub_freq", "out", "osc_sub", "freq"),
        ("osc_sub", "out", "sub_scaled", "a"),
        ("in", "sub_mix", "sub_scaled", "b"),
        ("osc_sq", "out", "osc_sum", "a"),
        ("sub_scaled", "out", "osc_sum", "b"),
        // 低通滤波 -> ADSR * velocity * 0.45 -> tanh 模拟粘合 -> 立体声输出
        ("osc_sum", "out", "lpf", "audio"),
        ("in", "cutoff", "lpf", "cutoff"),
        ("in", "resonance", "lpf", "q"),
        ("sep", "gate", "adsr", "gate"),
        ("in", "attack", "adsr", "attack"),
        ("in", "decay", "adsr", "decay"),
        ("in", "sustain", "adsr", "sustain"),
        ("in", "release", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("env_vel", "out", "env_norm", "a"),
        ("lpf", "out", "amp", "a"),
        ("env_norm", "out", "amp", "b"),
        ("amp", "out", "glue", "x"),
        ("glue", "out", "to_stereo", "audio"),
        ("to_stereo", "out", "out", "audio"),
    ])
}

/// 透明宽声场铺底：4 阶 `RepeatZone` 失谐齐奏声像展开 -> 双声道低通 -> 立体声展宽 -> ADSR 增益。
pub(super) fn build_synth_pad() -> Result<NodeGroup, GraphError> {
    let interface = instrument_interface(vec![
        ctrl("detune", "失谐步长", 0.008, 0.0, 0.04, Unit::Generic),
        ctrl("width", "立体声宽度", 1.35, 0.0, 2.0, Unit::Generic),
        ctrl(
            "cutoff",
            "滤波截止频率",
            1800.0,
            200.0,
            16_000.0,
            Unit::Hertz,
        ),
        ctrl("attack", "起音时间", 0.35, 0.005, 5.0, Unit::Seconds),
        ctrl("release", "释音时间", 0.9, 0.01, 8.0, Unit::Seconds),
    ]);

    let mut b = GraphBuilder::new();
    add_pad_nodes(&mut b)?;
    wire_pad_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_SYNTH_PAD)?,
        "透明宽声场铺底",
        true,
        interface,
        b.build(),
    ))
}

fn add_pad_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    let repeat_spec = RepeatZoneSpec::new(
        "pad_voices",
        4,
        vec![RepeatCarrySlot::new(
            "accum",
            "声部累加和",
            SocketType::AudioStereo,
        )],
    );
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("init_stereo", node_types::STEREO_FROM_MONO),
        ("detune_delta", node_types::MATH_MUL),
        ("voice_freq", node_types::MATH_MUL),
        ("osc_saw", node_types::OSC_SAW),
        ("osc_tri", node_types::OSC_TRIANGLE),
        ("voice_mono", node_types::MATH_ADD),
        ("voice_pan", node_types::STEREO_PAN),
        ("accum_next", node_types::STEREO_MIX),
        ("split", node_types::MONO_TO_STEREO_SPLIT),
        ("filt_stereo", node_types::STEREO_MIX),
        ("stereo_w", node_types::STEREO_WIDTH),
        ("env_vel", node_types::MATH_MUL),
        ("amp", node_types::STEREO_GAIN),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("init_zero", node_types::VALUE_FLOAT, &[("value", 0.0)])?;
    b.repeat_node("rep_in", node_types::ZONE_REPEAT_INPUT, repeat_spec.clone())?;
    b.repeat_node("rep_out", node_types::ZONE_REPEAT_OUTPUT, repeat_spec)?;
    b.node_with("offset", node_types::MATH_SUB, &[("b", 1.5)])?;
    b.node_with("detune_factor", node_types::MATH_ADD, &[("b", 1.0)])?;
    b.node_with("saw_scaled", node_types::MATH_MUL, &[("b", 0.65)])?;
    b.node_with("tri_scaled", node_types::MATH_MUL, &[("b", 0.35)])?;
    b.node_with("pan_pos", node_types::MATH_MUL, &[("b", 0.45)])?;
    b.node_with("lpf_l", node_types::FILTER_BIQUAD_LOWPASS, &[("q", 0.707)])?;
    b.node_with("lpf_r", node_types::FILTER_BIQUAD_LOWPASS, &[("q", 0.707)])?;
    b.node_with("pan_l", node_types::STEREO_PAN, &[("pan", -1.0)])?;
    b.node_with("pan_r", node_types::STEREO_PAN, &[("pan", 1.0)])?;
    b.node_with(
        "adsr",
        node_types::ENV_ADSR,
        &[("decay", 0.5), ("sustain", 0.85)],
    )?;
    b.node_with("env_gain", node_types::MATH_MUL, &[("b", 0.28)])
}

fn wire_pad_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "note", "sep", "note"),
        ("init_zero", "value", "init_stereo", "audio"),
        ("init_stereo", "out", "rep_in", "accum"),
        // 4 路声部齐奏：offset = iteration - 1.5，freq = pitch_hz * (1 + offset * detune)
        ("rep_in", "iteration", "offset", "a"),
        ("offset", "out", "detune_delta", "a"),
        ("in", "detune", "detune_delta", "b"),
        ("detune_delta", "out", "detune_factor", "a"),
        ("sep", "pitch_hz", "voice_freq", "a"),
        ("detune_factor", "out", "voice_freq", "b"),
        ("voice_freq", "out", "osc_saw", "freq"),
        ("voice_freq", "out", "osc_tri", "freq"),
        ("osc_saw", "out", "saw_scaled", "a"),
        ("osc_tri", "out", "tri_scaled", "a"),
        ("saw_scaled", "out", "voice_mono", "a"),
        ("tri_scaled", "out", "voice_mono", "b"),
        ("offset", "out", "pan_pos", "a"),
        ("voice_mono", "out", "voice_pan", "audio"),
        ("pan_pos", "out", "voice_pan", "pan"),
        ("rep_in", "accum", "accum_next", "audio"),
        ("voice_pan", "out", "accum_next", "audio"),
        ("accum_next", "out", "rep_out", "accum"),
        // 重复区后置：左右低通 -> 立体声重建 -> 展宽 -> ADSR 增益
        ("rep_out", "accum", "split", "audio"),
        ("split", "left", "lpf_l", "audio"),
        ("in", "cutoff", "lpf_l", "cutoff"),
        ("split", "right", "lpf_r", "audio"),
        ("in", "cutoff", "lpf_r", "cutoff"),
        ("lpf_l", "out", "pan_l", "audio"),
        ("lpf_r", "out", "pan_r", "audio"),
        ("pan_l", "out", "filt_stereo", "audio"),
        ("pan_r", "out", "filt_stereo", "audio"),
        ("filt_stereo", "out", "stereo_w", "audio"),
        ("in", "width", "stereo_w", "width"),
        ("sep", "gate", "adsr", "gate"),
        ("in", "attack", "adsr", "attack"),
        ("in", "release", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("env_vel", "out", "env_gain", "a"),
        ("stereo_w", "out", "amp", "audio"),
        ("env_gain", "out", "amp", "gain"),
        ("amp", "out", "out", "audio"),
    ])
}

/// 透明合成底鼓：指数俯冲扫频正弦主体 + 带通噪声瞬态敲击 -> `tanh` 饱和 -> 零持续衰减 ADSR。
pub(super) fn build_drum_kick() -> Result<NodeGroup, GraphError> {
    let interface = instrument_interface(vec![
        ctrl("pitch_hz", "基频", 52.0, 30.0, 120.0, Unit::Hertz),
        ctrl("sweep_hz", "扫频幅度", 160.0, 0.0, 500.0, Unit::Hertz),
        ctrl("punch", "扫频衰减", 0.035, 0.005, 0.15, Unit::Seconds),
        ctrl("decay", "主体衰减", 0.32, 0.05, 1.5, Unit::Seconds),
        ctrl("drive", "饱和驱动", 1.6, 0.5, 6.0, Unit::Generic),
        ctrl("click", "敲击瞬态", 0.18, 0.0, 1.0, Unit::Generic),
    ]);

    let mut b = GraphBuilder::new();
    add_kick_nodes(&mut b)?;
    wire_kick_graph(&mut b)?;

    Ok(NodeGroup::new(
        GroupId::new(PRESET_DRUM_KICK)?,
        "透明合成底鼓",
        true,
        interface,
        b.build(),
    ))
}

fn add_kick_nodes(b: &mut GraphBuilder) -> Result<(), GraphError> {
    for (id, kind) in [
        ("in", node_types::GROUP_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("pitch_decay_arg", node_types::MATH_DIV),
        ("pitch_env", node_types::MATH_EXP),
        ("sweep_mod", node_types::MATH_MUL),
        ("body_freq", node_types::MATH_ADD),
        ("body_osc", node_types::OSC_SINE),
        ("click_noise", node_types::OSC_NOISE),
        ("click_env", node_types::MATH_EXP),
        ("click_shaped", node_types::MATH_MUL),
        ("click_sig", node_types::MATH_MUL),
        ("raw_sum", node_types::MATH_ADD),
        ("driven", node_types::MATH_MUL),
        ("sat", node_types::MATH_TANH),
        ("env_vel", node_types::MATH_MUL),
        ("amp", node_types::MATH_MUL),
        ("to_stereo", node_types::STEREO_FROM_MONO),
        ("out", node_types::GROUP_OUTPUT),
    ] {
        b.node(id, kind)?;
    }
    b.node_with("neg_time", node_types::MATH_MUL, &[("b", -1.0)])?;
    b.node_with(
        "click_bpf",
        node_types::FILTER_BIQUAD_BANDPASS,
        &[("cutoff", 2400.0), ("q", 1.5)],
    )?;
    b.node_with("click_decay_arg", node_types::MATH_DIV, &[("b", 0.006)])?;
    b.node_with(
        "adsr",
        node_types::ENV_ADSR,
        &[("attack", 0.001), ("sustain", 0.0)],
    )?;
    b.node_with("env_norm", node_types::MATH_MUL, &[("b", 0.85)])
}

fn wire_kick_graph(b: &mut GraphBuilder) -> Result<(), GraphError> {
    b.wires(&[
        ("in", "note", "sep", "note"),
        ("sep", "time", "neg_time", "a"),
        // 鼓身扫频正弦：freq = pitch_hz + sweep_hz * exp(-time / punch)
        ("neg_time", "out", "pitch_decay_arg", "a"),
        ("in", "punch", "pitch_decay_arg", "b"),
        ("pitch_decay_arg", "out", "pitch_env", "x"),
        ("pitch_env", "out", "sweep_mod", "a"),
        ("in", "sweep_hz", "sweep_mod", "b"),
        ("sweep_mod", "out", "body_freq", "a"),
        ("in", "pitch_hz", "body_freq", "b"),
        ("body_freq", "out", "body_osc", "freq"),
        // 瞬态敲击：bandpass(noise, 2400Hz, Q=1.5) * exp(-time / 0.006) * click
        ("sep", "note_index", "click_noise", "seed"),
        ("click_noise", "out", "click_bpf", "audio"),
        ("neg_time", "out", "click_decay_arg", "a"),
        ("click_decay_arg", "out", "click_env", "x"),
        ("click_bpf", "out", "click_shaped", "a"),
        ("click_env", "out", "click_shaped", "b"),
        ("click_shaped", "out", "click_sig", "a"),
        ("in", "click", "click_sig", "b"),
        // 鼓身 + 敲击 -> 驱动饱和 -> 零持续衰减 ADSR -> 立体声输出
        ("body_osc", "out", "raw_sum", "a"),
        ("click_sig", "out", "raw_sum", "b"),
        ("raw_sum", "out", "driven", "a"),
        ("in", "drive", "driven", "b"),
        ("driven", "out", "sat", "x"),
        ("sep", "gate", "adsr", "gate"),
        ("in", "decay", "adsr", "decay"),
        ("in", "decay", "adsr", "release"),
        ("adsr", "out", "env_vel", "a"),
        ("sep", "velocity", "env_vel", "b"),
        ("env_vel", "out", "env_norm", "a"),
        ("sat", "out", "amp", "a"),
        ("env_norm", "out", "amp", "b"),
        ("amp", "out", "to_stereo", "audio"),
        ("to_stereo", "out", "out", "audio"),
    ])
}
