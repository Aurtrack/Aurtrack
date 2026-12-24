use aurtrack_core::ParameterUnit as Unit;

use super::assert_control_socket;
use crate::tests::{TestResult, gid};
use crate::{
    Node, NodeCategory, PRESET_FX_BITCRUSHER, PRESET_FX_GATE, PRESET_FX_LIMITER, PRESET_FX_PHASER,
    PRESET_SYNTH_PLUCK, SocketType, builtin_groups, find_node_type, node_types, validate_group,
};

#[test]
fn m9_four_new_primitives_are_registered_with_expected_ports() {
    let cases: [(&str, &str, NodeCategory, &[&str], SocketType); 4] = [
        (
            node_types::FILTER_BIQUAD_ALLPASS,
            "全通滤波器",
            NodeCategory::Filter,
            &["audio", "cutoff", "q"],
            SocketType::AudioMono,
        ),
        (
            node_types::DYNAMICS_LIMITER,
            "立体声限制器",
            NodeCategory::Dynamics,
            &["audio", "drive_db", "ceiling_db", "release_ms"],
            SocketType::AudioStereo,
        ),
        (
            node_types::DYNAMICS_GATE,
            "立体声噪声门",
            NodeCategory::Dynamics,
            &[
                "audio",
                "sidechain",
                "threshold_db",
                "ratio",
                "attack_ms",
                "hold_ms",
                "release_ms",
                "range_db",
            ],
            SocketType::AudioStereo,
        ),
        (
            node_types::DYNAMICS_BITCRUSH,
            "立体声降采样破碎",
            NodeCategory::Dynamics,
            &["audio", "bits", "downsample", "mix"],
            SocketType::AudioStereo,
        ),
    ];

    for (type_id, name, category, expected_inputs, out_socket) in cases {
        let Some(spec) = find_node_type(type_id) else {
            panic!("缺少 M9 节点类型：{type_id}");
        };
        assert_eq!(spec.name, name);
        assert_eq!(spec.category, category);
        let input_ids: Vec<&str> = spec.inputs.iter().map(|p| p.id).collect();
        assert_eq!(input_ids.as_slice(), expected_inputs);
        assert_eq!(spec.outputs.len(), 1);
        assert_eq!(spec.outputs[0].id, "out");
        assert_eq!(spec.outputs[0].socket_type, out_socket);
    }

    let Some(gate) = find_node_type(node_types::DYNAMICS_GATE) else {
        panic!("缺少立体声噪声门原语");
    };
    let Some(sc) = gate.find_input("sidechain") else {
        panic!("dynamics.gate 缺少 sidechain 端口");
    };
    assert_eq!(sc.socket_type, SocketType::AudioStereo);
}

#[test]
fn m9_effect_presets_validate_and_expose_expected_controls() -> TestResult {
    let groups = builtin_groups();

    // 1. 透明母带限制器
    let Some(lim) = groups.get(&gid(PRESET_FX_LIMITER)?) else {
        panic!("缺少透明母带限制器预设");
    };
    assert!(!lim.is_instrument);
    assert_eq!(lim.name, "透明母带限制器");
    assert_eq!(lim.interface.inputs.len(), 5);
    assert_control_socket(lim, "drive_db", 0.0, 0.0, 24.0, Unit::Decibels);
    assert_control_socket(lim, "ceiling_db", -1.0, -24.0, 0.0, Unit::Decibels);
    assert_control_socket(lim, "release_ms", 80.0, 5.0, 1000.0, Unit::Milliseconds);
    assert_control_socket(lim, "mix", 1.0, 0.0, 1.0, Unit::Generic);
    assert_eq!(
        lim.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::DYNAMICS_LIMITER)
            .count(),
        1
    );
    validate_group(lim, &groups)?;

    // 2. 透明噪声门（显式接入 io.sidechain_in -> dynamics.gate.sidechain）
    let Some(gate) = groups.get(&gid(PRESET_FX_GATE)?) else {
        panic!("缺少透明噪声门预设");
    };
    assert!(!gate.is_instrument);
    assert_eq!(gate.name, "透明噪声门");
    assert_eq!(gate.interface.inputs.len(), 8);
    assert_control_socket(gate, "threshold_db", -40.0, -80.0, 0.0, Unit::Decibels);
    assert_control_socket(gate, "ratio", 10.0, 1.0, 20.0, Unit::Generic);
    assert_control_socket(gate, "attack_ms", 2.0, 0.1, 200.0, Unit::Milliseconds);
    assert_control_socket(gate, "hold_ms", 40.0, 0.0, 500.0, Unit::Milliseconds);
    assert_control_socket(gate, "release_ms", 120.0, 5.0, 2000.0, Unit::Milliseconds);
    assert_control_socket(gate, "range_db", -60.0, -80.0, 0.0, Unit::Decibels);
    assert_control_socket(gate, "mix", 1.0, 0.0, 1.0, Unit::Generic);
    assert!(gate.graph.connections.iter().any(|c| {
        gate.graph
            .nodes
            .get(&c.from.node)
            .is_some_and(|n| n.type_id == node_types::IO_SIDECHAIN_IN)
            && gate
                .graph
                .nodes
                .get(&c.to.node)
                .is_some_and(|n| n.type_id == node_types::DYNAMICS_GATE)
            && c.to.port == "sidechain"
    }));
    validate_group(gate, &groups)?;

    // 3. 透明四级移相器（4 阶 RepeatZone + 左右全通滤波 + 反相双正弦 LFO）
    let Some(phaser) = groups.get(&gid(PRESET_FX_PHASER)?) else {
        panic!("缺少透明四级移相器预设");
    };
    assert!(!phaser.is_instrument);
    assert_eq!(phaser.name, "透明四级移相器");
    assert_eq!(phaser.interface.inputs.len(), 6);
    assert_control_socket(phaser, "rate", 0.5, 0.05, 8.0, Unit::Hertz);
    assert_control_socket(phaser, "depth", 0.7, 0.0, 1.0, Unit::Generic);
    assert_control_socket(phaser, "center_hz", 900.0, 200.0, 4000.0, Unit::Hertz);
    assert_control_socket(phaser, "q", 1.2, 0.3, 6.0, Unit::Generic);
    assert_control_socket(phaser, "mix", 0.5, 0.0, 1.0, Unit::Generic);
    let rep_in: Vec<&Node> = phaser
        .graph
        .nodes
        .values()
        .filter(|n| n.type_id == node_types::ZONE_REPEAT_INPUT)
        .collect();
    assert_eq!(rep_in.len(), 1);
    assert_eq!(
        rep_in[0].repeat_zone.as_ref().map(|z| z.iterations),
        Some(4)
    );
    assert_eq!(
        phaser
            .graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::FILTER_BIQUAD_ALLPASS)
            .count(),
        2
    );
    assert_eq!(
        phaser
            .graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::OSC_SINE)
            .count(),
        2
    );
    validate_group(phaser, &groups)?;

    // 4. 透明降采样破碎器
    let Some(bc) = groups.get(&gid(PRESET_FX_BITCRUSHER)?) else {
        panic!("缺少透明降采样破碎器预设");
    };
    assert!(!bc.is_instrument);
    assert_eq!(bc.name, "透明降采样破碎器");
    assert_eq!(bc.interface.inputs.len(), 5);
    assert_control_socket(bc, "bits", 12.0, 1.0, 24.0, Unit::Generic);
    assert_control_socket(bc, "downsample", 4.0, 1.0, 64.0, Unit::Generic);
    assert_control_socket(bc, "tone", 8500.0, 500.0, 20_000.0, Unit::Hertz);
    assert_control_socket(bc, "mix", 0.85, 0.0, 1.0, Unit::Generic);
    assert_eq!(
        bc.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::DYNAMICS_BITCRUSH)
            .count(),
        1
    );
    assert_eq!(
        bc.graph
            .nodes
            .values()
            .filter(|n| n.type_id == node_types::FILTER_BIQUAD_LOWPASS)
            .count(),
        2
    );
    validate_group(bc, &groups)?;
    Ok(())
}

#[test]
fn m9_pluck_instrument_preset_validates_with_repeat_zone_and_noise_burst() -> TestResult {
    let groups = builtin_groups();
    let Some(pluck) = groups.get(&gid(PRESET_SYNTH_PLUCK)?) else {
        panic!("缺少透明拨弦合成器预设");
    };
    assert!(pluck.is_instrument);
    assert_eq!(pluck.name, "透明拨弦合成器");
    assert_eq!(pluck.interface.inputs.len(), 6);
    assert_eq!(pluck.interface.inputs[0].id, "note");
    assert_eq!(pluck.interface.inputs[0].socket_type, SocketType::Note);
    assert_control_socket(pluck, "brightness", 0.65, 0.0, 1.0, Unit::Generic);
    assert_control_socket(pluck, "decay", 0.85, 0.08, 4.0, Unit::Seconds);
    assert_control_socket(pluck, "pluck_click", 0.35, 0.0, 1.0, Unit::Generic);
    assert_control_socket(pluck, "release", 0.25, 0.01, 4.0, Unit::Seconds);
    assert_control_socket(pluck, "level", 0.85, 0.0, 2.0, Unit::Generic);

    let rep_in: Vec<&Node> = pluck
        .graph
        .nodes
        .values()
        .filter(|n| n.type_id == node_types::ZONE_REPEAT_INPUT)
        .collect();
    assert_eq!(rep_in.len(), 1);
    assert_eq!(
        rep_in[0].repeat_zone.as_ref().map(|z| z.iterations),
        Some(5)
    );
    assert!(
        pluck
            .graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::OSC_NOISE)
    );
    assert!(
        pluck
            .graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::OSC_SINE)
    );
    assert!(
        pluck
            .graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::FILTER_BIQUAD_LOWPASS)
    );
    assert!(
        pluck
            .graph
            .nodes
            .values()
            .any(|n| n.type_id == node_types::ENV_ADSR)
    );
    validate_group(pluck, &groups)?;
    Ok(())
}
