#[path = "m9.rs"]
mod m9;

use aurtrack_core::ParameterUnit;

use super::{TestResult, gid};
use crate::{
    Node, NodeGroup, PRESET_DRUM_KICK, PRESET_DRUM_KIT, PRESET_FX_BITCRUSHER, PRESET_FX_CHORUS,
    PRESET_FX_COMPRESSOR, PRESET_FX_DELAY, PRESET_FX_EQ3, PRESET_FX_GAIN, PRESET_FX_GATE,
    PRESET_FX_LIMITER, PRESET_FX_LOWPASS, PRESET_FX_PHASER, PRESET_FX_REVERB, PRESET_FX_SATURATOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR, PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC,
    PRESET_SYNTH_BASIC, PRESET_SYNTH_FM, PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD, PRESET_SYNTH_PLUCK,
    SocketType, builtin_groups, find_node_type, node_types, validate_group, validate_group_library,
};

pub(super) fn assert_control_socket(
    group: &NodeGroup,
    id: &str,
    default: f64,
    min: f64,
    max: f64,
    unit: ParameterUnit,
) {
    let Some(sock) = group.interface.inputs.iter().find(|s| s.id == id) else {
        panic!("预设 `{}` 缺少输入端口 `{id}`", group.id);
    };
    assert_eq!(sock.socket_type, SocketType::Control);
    assert_eq!(sock.default_value, Some(default));
    assert_eq!(sock.min, Some(min));
    assert_eq!(sock.max, Some(max));
    assert_eq!(sock.unit, unit);
}

#[test]
fn all_builtin_groups_validate_and_json_round_trip() -> TestResult {
    let groups = builtin_groups();
    let expected_ids = [
        PRESET_SYNTH_BASIC,
        PRESET_SYNTH_FM,
        PRESET_SYNTH_LEAD,
        PRESET_SYNTH_PAD,
        PRESET_SYNTH_PLUCK,
        PRESET_DRUM_KICK,
        PRESET_DRUM_KIT,
        PRESET_PIANO_TRANSPARENT,
        PRESET_SAMPLER_BASIC,
        PRESET_FX_LOWPASS,
        PRESET_FX_DELAY,
        PRESET_FX_GAIN,
        PRESET_FX_REVERB,
        PRESET_FX_CHORUS,
        PRESET_FX_EQ3,
        PRESET_FX_COMPRESSOR,
        PRESET_FX_SIDECHAIN_COMPRESSOR,
        PRESET_FX_SATURATOR,
        PRESET_FX_LIMITER,
        PRESET_FX_GATE,
        PRESET_FX_PHASER,
        PRESET_FX_BITCRUSHER,
    ];
    assert_eq!(groups.len(), 22);
    assert_eq!(groups.len(), expected_ids.len());

    validate_group_library(&groups)?;

    for raw_id in expected_ids {
        let group_id = gid(raw_id)?;
        let Some(group) = groups.get(&group_id) else {
            panic!("缺少内置预设：{raw_id}");
        };

        // 全部节点都必须存在于公开原语目录中，确保无黑箱节点。
        for node in group.graph.nodes.values() {
            assert!(
                find_node_type(&node.type_id).is_some(),
                "预设 {raw_id} 使用了未注册节点类型：{}",
                node.type_id
            );
        }

        // 所有内置预设不应包含悬空死节点。
        let reachable = group.graph.reachable_from_output();
        assert_eq!(
            reachable.len(),
            group.graph.nodes.len(),
            "预设 {raw_id} 存在不可达节点"
        );

        // JSON 序列化与反序列化往返完全一致。
        let json = serde_json::to_string(group)?;
        let decoded: NodeGroup = serde_json::from_str(&json)?;
        assert_eq!(*group, decoded);
        validate_group(&decoded, &groups)?;
    }

    // 额外校验透明多泛音钢琴包含 8 阶泛音重复区。
    let Some(piano) = groups.get(&gid(PRESET_PIANO_TRANSPARENT)?) else {
        panic!("缺少透明钢琴预设");
    };
    assert!(piano.is_instrument);
    let repeat_nodes: Vec<&Node> = piano
        .graph
        .nodes
        .values()
        .filter(|node| node.type_id == node_types::ZONE_REPEAT_INPUT)
        .collect();
    assert_eq!(repeat_nodes.len(), 1);
    assert_eq!(
        repeat_nodes[0].repeat_zone.as_ref().map(|z| z.iterations),
        Some(8)
    );
    Ok(())
}

#[test]
fn new_m2_presets_have_expected_interfaces_and_transparent_topology() -> TestResult {
    let groups = builtin_groups();

    // 1. 透明多抽头立体声混响：6 阶 RepeatZone + AudioStereo 携带槽 `accum`。
    let Some(reverb) = groups.get(&gid(PRESET_FX_REVERB)?) else {
        panic!("缺少混响预设");
    };
    assert!(!reverb.is_instrument);
    assert_eq!(reverb.interface.inputs.len(), 5);
    assert_eq!(reverb.interface.outputs.len(), 1);
    assert_control_socket(
        reverb,
        "room_ms",
        42.0,
        15.0,
        120.0,
        ParameterUnit::Milliseconds,
    );
    assert_control_socket(reverb, "decay", 0.58, 0.1, 0.88, ParameterUnit::Generic);
    assert_control_socket(
        reverb,
        "damping",
        4500.0,
        600.0,
        16_000.0,
        ParameterUnit::Hertz,
    );
    assert_control_socket(reverb, "mix", 0.35, 0.0, 1.0, ParameterUnit::Generic);

    let rep_inputs: Vec<&Node> = reverb
        .graph
        .nodes
        .values()
        .filter(|node| node.type_id == node_types::ZONE_REPEAT_INPUT)
        .collect();
    assert_eq!(rep_inputs.len(), 1);
    let Some(spec) = &rep_inputs[0].repeat_zone else {
        panic!("混响重复区入口缺少 repeat_zone 配置");
    };
    assert_eq!(spec.iterations, 6);
    assert_eq!(spec.carry_slots.len(), 1);
    assert_eq!(spec.carry_slots[0].id, "accum");
    assert_eq!(spec.carry_slots[0].socket_type, SocketType::AudioStereo);

    // 2. 透明立体声合唱：反相双正弦 LFO + 双立体声延迟抽头。
    let Some(chorus) = groups.get(&gid(PRESET_FX_CHORUS)?) else {
        panic!("缺少合唱预设");
    };
    assert!(!chorus.is_instrument);
    assert_eq!(chorus.interface.inputs.len(), 4);
    assert_control_socket(chorus, "rate", 0.8, 0.1, 6.0, ParameterUnit::Hertz);
    assert_control_socket(
        chorus,
        "depth_ms",
        3.5,
        0.5,
        8.0,
        ParameterUnit::Milliseconds,
    );
    assert_control_socket(chorus, "mix", 0.45, 0.0, 1.0, ParameterUnit::Generic);
    let lfo_count = chorus
        .graph
        .nodes
        .values()
        .filter(|n| n.type_id == node_types::OSC_SINE)
        .count();
    let delay_count = chorus
        .graph
        .nodes
        .values()
        .filter(|n| n.type_id == node_types::DELAY_STEREO)
        .count();
    assert_eq!(lfo_count, 2);
    assert_eq!(delay_count, 2);

    // 3. 透明双算子 FM 合成器：乐器标记 + 调制比/调制深度/ADSR 接口 + 双正弦算子。
    let Some(fm) = groups.get(&gid(PRESET_SYNTH_FM)?) else {
        panic!("缺少 FM 合成器预设");
    };
    assert!(fm.is_instrument);
    assert_eq!(fm.interface.inputs.len(), 7);
    assert_eq!(fm.interface.inputs[0].id, "note");
    assert_eq!(fm.interface.inputs[0].socket_type, SocketType::Note);
    assert_control_socket(fm, "mod_ratio", 2.0, 0.5, 8.0, ParameterUnit::Generic);
    assert_control_socket(fm, "mod_index", 180.0, 0.0, 800.0, ParameterUnit::Hertz);
    assert_control_socket(fm, "attack", 0.008, 0.001, 5.0, ParameterUnit::Seconds);
    assert_control_socket(fm, "decay", 0.28, 0.001, 5.0, ParameterUnit::Seconds);
    assert_control_socket(fm, "sustain", 0.45, 0.0, 1.0, ParameterUnit::Generic);
    assert_control_socket(fm, "release", 0.3, 0.001, 5.0, ParameterUnit::Seconds);
    let osc_count = fm
        .graph
        .nodes
        .values()
        .filter(|n| n.type_id == node_types::OSC_SINE)
        .count();
    assert_eq!(osc_count, 2);
    Ok(())
}

#[test]
fn m4_mixing_fx_presets_have_expected_interfaces_and_topology() -> TestResult {
    let groups = builtin_groups();

    // 1. 透明三段参数均衡器：左右双声道 lowshelf -> peaking -> highshelf。
    let Some(eq3) = groups.get(&gid(PRESET_FX_EQ3)?) else {
        panic!("缺少三段均衡器预设");
    };
    assert!(!eq3.is_instrument);
    assert_eq!(eq3.interface.inputs.len(), 8);
    assert_eq!(eq3.interface.inputs[0].socket_type, SocketType::AudioStereo);
    assert_control_socket(eq3, "low_freq", 120.0, 20.0, 800.0, ParameterUnit::Hertz);
    assert_control_socket(
        eq3,
        "low_gain_db",
        0.0,
        -18.0,
        18.0,
        ParameterUnit::Decibels,
    );
    assert_control_socket(eq3, "mid_freq", 1000.0, 120.0, 8000.0, ParameterUnit::Hertz);
    assert_control_socket(eq3, "mid_q", 1.0, 0.2, 12.0, ParameterUnit::Generic);
    assert_control_socket(
        eq3,
        "mid_gain_db",
        0.0,
        -18.0,
        18.0,
        ParameterUnit::Decibels,
    );
    assert_control_socket(
        eq3,
        "high_freq",
        6000.0,
        1500.0,
        18_000.0,
        ParameterUnit::Hertz,
    );
    assert_control_socket(
        eq3,
        "high_gain_db",
        0.0,
        -18.0,
        18.0,
        ParameterUnit::Decibels,
    );
    assert_eq!(
        eq3.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::FILTER_BIQUAD_PEAKING)
            .count(),
        2
    );

    // 2. 透明立体声压缩器：dynamics.compressor + 平行干湿混合。
    let Some(comp) = groups.get(&gid(PRESET_FX_COMPRESSOR)?) else {
        panic!("缺少压缩器预设");
    };
    assert!(!comp.is_instrument);
    assert_eq!(comp.interface.inputs.len(), 8);
    assert_control_socket(
        comp,
        "threshold_db",
        -18.0,
        -60.0,
        0.0,
        ParameterUnit::Decibels,
    );
    assert_control_socket(comp, "ratio", 4.0, 1.0, 20.0, ParameterUnit::Generic);
    assert_control_socket(
        comp,
        "attack_ms",
        10.0,
        0.1,
        200.0,
        ParameterUnit::Milliseconds,
    );
    assert_control_socket(
        comp,
        "release_ms",
        120.0,
        5.0,
        2000.0,
        ParameterUnit::Milliseconds,
    );
    assert_control_socket(comp, "knee_db", 6.0, 0.0, 24.0, ParameterUnit::Decibels);
    assert_control_socket(comp, "makeup_db", 0.0, -12.0, 24.0, ParameterUnit::Decibels);
    assert_control_socket(comp, "mix", 1.0, 0.0, 1.0, ParameterUnit::Generic);
    assert_eq!(
        comp.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::DYNAMICS_COMPRESSOR)
            .count(),
        1
    );

    // 3. 透明温暖饱和器：左右 math.mul 驱动 + math.tanh + 音色低通。
    let Some(sat) = groups.get(&gid(PRESET_FX_SATURATOR)?) else {
        panic!("缺少饱和器预设");
    };
    assert!(!sat.is_instrument);
    assert_eq!(sat.interface.inputs.len(), 5);
    assert_control_socket(sat, "drive", 2.5, 0.5, 12.0, ParameterUnit::Generic);
    assert_control_socket(sat, "tone", 8000.0, 800.0, 20_000.0, ParameterUnit::Hertz);
    assert_control_socket(sat, "mix", 0.65, 0.0, 1.0, ParameterUnit::Generic);
    assert_control_socket(sat, "output", 0.8, 0.0, 2.0, ParameterUnit::Generic);
    assert_eq!(
        sat.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::MATH_TANH)
            .count(),
        2
    );
    Ok(())
}

#[test]
fn m4_instrument_presets_have_expected_interfaces_and_repeat_zone() -> TestResult {
    let groups = builtin_groups();

    // 4. 透明减法方波主音：PWM 方波 + 三角副低音 + tanh 润色。
    let Some(lead) = groups.get(&gid(PRESET_SYNTH_LEAD)?) else {
        panic!("缺少方波主音预设");
    };
    assert!(lead.is_instrument);
    assert_eq!(lead.interface.inputs.len(), 9);
    assert_eq!(lead.interface.inputs[0].socket_type, SocketType::Note);
    assert_control_socket(lead, "pwm_depth", 0.22, 0.0, 0.42, ParameterUnit::Generic);
    assert_control_socket(lead, "sub_mix", 0.35, 0.0, 1.0, ParameterUnit::Generic);
    assert_control_socket(
        lead,
        "cutoff",
        2400.0,
        120.0,
        16_000.0,
        ParameterUnit::Hertz,
    );
    assert_control_socket(lead, "resonance", 1.4, 0.3, 10.0, ParameterUnit::Generic);
    assert_control_socket(lead, "attack", 0.006, 0.001, 5.0, ParameterUnit::Seconds);
    assert_control_socket(lead, "decay", 0.22, 0.001, 5.0, ParameterUnit::Seconds);
    assert_control_socket(lead, "sustain", 0.65, 0.0, 1.0, ParameterUnit::Generic);
    assert_control_socket(lead, "release", 0.22, 0.001, 5.0, ParameterUnit::Seconds);
    assert!(
        lead.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::OSC_SQUARE)
    );
    assert!(
        lead.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::OSC_TRIANGLE)
    );

    // 5. 透明宽声场铺底：4 阶 RepeatZone + AudioStereo 携带槽 `accum` + stereo.width。
    let Some(pad) = groups.get(&gid(PRESET_SYNTH_PAD)?) else {
        panic!("缺少铺底合成器预设");
    };
    assert!(pad.is_instrument);
    assert_eq!(pad.interface.inputs.len(), 6);
    assert_control_socket(pad, "detune", 0.008, 0.0, 0.04, ParameterUnit::Generic);
    assert_control_socket(pad, "width", 1.35, 0.0, 2.0, ParameterUnit::Generic);
    assert_control_socket(pad, "cutoff", 1800.0, 200.0, 16_000.0, ParameterUnit::Hertz);
    assert_control_socket(pad, "attack", 0.35, 0.005, 5.0, ParameterUnit::Seconds);
    assert_control_socket(pad, "release", 0.9, 0.01, 8.0, ParameterUnit::Seconds);
    let pad_repeats: Vec<&Node> = pad
        .graph
        .nodes
        .values()
        .filter(|n| n.type_id == node_types::ZONE_REPEAT_INPUT)
        .collect();
    assert_eq!(pad_repeats.len(), 1);
    let Some(spec) = &pad_repeats[0].repeat_zone else {
        panic!("铺底重复区入口缺少 repeat_zone 配置");
    };
    assert_eq!(spec.zone_id, "pad_voices");
    assert_eq!(spec.iterations, 4);
    assert_eq!(spec.carry_slots.len(), 1);
    assert_eq!(spec.carry_slots[0].id, "accum");
    assert_eq!(spec.carry_slots[0].socket_type, SocketType::AudioStereo);
    assert!(
        pad.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::STEREO_WIDTH)
    );

    // 6. 透明合成底鼓：扫频正弦 + 带通噪声瞬态 + tanh 饱和。
    let Some(kick) = groups.get(&gid(PRESET_DRUM_KICK)?) else {
        panic!("缺少合成底鼓预设");
    };
    assert!(kick.is_instrument);
    assert_eq!(kick.interface.inputs.len(), 7);
    assert_control_socket(kick, "pitch_hz", 52.0, 30.0, 120.0, ParameterUnit::Hertz);
    assert_control_socket(kick, "sweep_hz", 160.0, 0.0, 500.0, ParameterUnit::Hertz);
    assert_control_socket(kick, "punch", 0.035, 0.005, 0.15, ParameterUnit::Seconds);
    assert_control_socket(kick, "decay", 0.32, 0.05, 1.5, ParameterUnit::Seconds);
    assert_control_socket(kick, "drive", 1.6, 0.5, 6.0, ParameterUnit::Generic);
    assert_control_socket(kick, "click", 0.18, 0.0, 1.0, ParameterUnit::Generic);
    assert!(
        kick.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::FILTER_BIQUAD_BANDPASS)
    );
    Ok(())
}

#[test]
fn m7_sidechain_compressor_preset_validates_and_uses_sidechain_in() -> TestResult {
    let groups = builtin_groups();
    let Some(sc) = groups.get(&gid(PRESET_FX_SIDECHAIN_COMPRESSOR)?) else {
        panic!("缺少透明侧链压缩器预设");
    };
    assert!(!sc.is_instrument);
    assert_eq!(sc.name, "透明侧链压缩器");
    assert_eq!(sc.interface.inputs.len(), 8);
    assert_eq!(sc.interface.inputs[0].id, "audio");
    assert_eq!(sc.interface.inputs[0].socket_type, SocketType::AudioStereo);
    assert_eq!(sc.interface.outputs.len(), 1);
    assert_control_socket(
        sc,
        "threshold_db",
        -24.0,
        -60.0,
        0.0,
        ParameterUnit::Decibels,
    );
    assert_control_socket(sc, "ratio", 6.0, 1.0, 20.0, ParameterUnit::Generic);
    assert_control_socket(
        sc,
        "attack_ms",
        5.0,
        0.1,
        200.0,
        ParameterUnit::Milliseconds,
    );
    assert_control_socket(
        sc,
        "release_ms",
        120.0,
        5.0,
        2000.0,
        ParameterUnit::Milliseconds,
    );
    assert_control_socket(sc, "knee_db", 6.0, 0.0, 24.0, ParameterUnit::Decibels);
    assert_control_socket(sc, "makeup_db", 0.0, -12.0, 24.0, ParameterUnit::Decibels);
    assert_control_socket(sc, "mix", 1.0, 0.0, 1.0, ParameterUnit::Generic);

    // 确认内部显式包含 io.sidechain_in 并连接到 dynamics.compressor 的 sidechain 端口。
    assert_eq!(
        sc.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::IO_SIDECHAIN_IN)
            .count(),
        1
    );
    assert_eq!(
        sc.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::DYNAMICS_COMPRESSOR)
            .count(),
        1
    );
    assert!(sc.graph.connections.iter().any(|c| {
        sc.graph
            .nodes
            .get(&c.from.node)
            .is_some_and(|n| n.type_id == node_types::IO_SIDECHAIN_IN)
            && c.from.port == "out"
            && sc
                .graph
                .nodes
                .get(&c.to.node)
                .is_some_and(|n| n.type_id == node_types::DYNAMICS_COMPRESSOR)
            && c.to.port == "sidechain"
    }));
    validate_group(sc, &groups)?;
    Ok(())
}

#[test]
fn m8_drum_kit_preset_validates_with_expected_controls_and_transparent_nodes() -> TestResult {
    let groups = builtin_groups();
    let Some(kit) = groups.get(&gid(PRESET_DRUM_KIT)?) else {
        panic!("缺少透明合成鼓组预设");
    };
    assert!(kit.is_instrument);
    assert_eq!(kit.name, "透明合成鼓组");
    assert_eq!(kit.interface.inputs.len(), 6);
    assert_eq!(kit.interface.inputs[0].id, "note");
    assert_eq!(kit.interface.inputs[0].socket_type, SocketType::Note);
    assert_eq!(kit.interface.outputs.len(), 1);
    assert_control_socket(kit, "level", 0.85, 0.0, 2.0, ParameterUnit::Generic);
    assert_control_socket(kit, "kick_punch", 0.65, 0.0, 1.0, ParameterUnit::Generic);
    assert_control_socket(kit, "snare_tone", 0.5, 0.0, 1.0, ParameterUnit::Generic);
    assert_control_socket(kit, "hat_decay", 0.28, 0.05, 0.8, ParameterUnit::Seconds);
    assert_control_socket(kit, "drive", 1.3, 1.0, 4.0, ParameterUnit::Generic);

    // 确认四分区鼓组全部由公开原语构成（无黑箱节点）。
    assert!(
        kit.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::MATH_SELECT)
    );
    assert!(
        kit.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::MATH_TANH)
    );
    assert!(
        kit.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::FILTER_BIQUAD_BANDPASS)
    );
    assert!(
        kit.graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::FILTER_BIQUAD_HIGHPASS)
    );
    validate_group(kit, &groups)?;
    Ok(())
}
