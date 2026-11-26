use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{GroupId, NodeId};
use schemars::schema_for;

use crate::{
    Connection, GraphError, GroupSocket, MAX_REPEAT_ITERATIONS, Node, NodeGraph, NodeGroup,
    NodeGroupInterface, NodeTypeInfo, PRESET_FX_DELAY, PRESET_FX_GAIN, PRESET_FX_LOWPASS,
    PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC, PRESET_SYNTH_BASIC, PortRef, RepeatCarrySlot,
    RepeatZoneSpec, SocketType, all_node_type_infos, all_node_types, builtin_groups,
    find_node_type, is_socket_compatible, node_types, validate_graph, validate_group,
    validate_group_library,
};

type BoxError = Box<dyn std::error::Error>;
type TestResult = Result<(), BoxError>;

fn nid(value: &str) -> Result<NodeId, BoxError> {
    Ok(NodeId::new(value)?)
}

fn gid(value: &str) -> Result<GroupId, BoxError> {
    Ok(GroupId::new(value)?)
}

fn conn(
    from_node: &str,
    from_port: &str,
    to_node: &str,
    to_port: &str,
) -> Result<Connection, BoxError> {
    Ok(Connection::new(
        PortRef::new(nid(from_node)?, from_port),
        PortRef::new(nid(to_node)?, to_port),
    ))
}

#[test]
fn registry_catalog_is_unique_and_schema_exportable() -> TestResult {
    let specs = all_node_types();
    assert_eq!(specs.len(), 37);

    let mut seen = BTreeSet::new();
    for spec in specs {
        assert!(seen.insert(spec.id), "重复的节点类型标识：{}", spec.id);
        assert!(find_node_type(spec.id).is_some());
    }

    let infos = all_node_type_infos();
    let json = serde_json::to_string(&infos)?;
    let decoded: Vec<NodeTypeInfo> = serde_json::from_str(&json)?;
    assert_eq!(infos, decoded);

    // 验证公开模型均支持 JSON Schema 生成（供 AI 与前端协议使用）。
    let _graph_schema = serde_json::to_string(&schema_for!(NodeGraph))?;
    let _group_schema = serde_json::to_string(&schema_for!(NodeGroup))?;
    let _info_schema = serde_json::to_string(&schema_for!(NodeTypeInfo))?;
    Ok(())
}

#[test]
fn valid_graph_topological_order_and_reachability() -> TestResult {
    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    graph.add_node(Node::new(nid("gain")?, node_types::STEREO_GAIN).with_param("gain", 0.8))?;
    graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    graph.add_node(Node::new(nid("dead_osc")?, node_types::OSC_SINE))?;

    graph.connect(conn("in", "audio", "gain", "audio")?)?;
    graph.connect(conn("gain", "out", "out", "audio")?)?;

    let order = validate_graph(&graph, &BTreeMap::new())?;
    let (Some(pos_in), Some(pos_gain), Some(pos_out)) = (
        order.iter().position(|id| id.as_str() == "in"),
        order.iter().position(|id| id.as_str() == "gain"),
        order.iter().position(|id| id.as_str() == "out"),
    ) else {
        panic!("拓扑排序缺少预期节点");
    };
    assert!(pos_in < pos_gain && pos_gain < pos_out);

    let reachable = graph.reachable_from_output();
    assert!(reachable.contains(&nid("in")?));
    assert!(reachable.contains(&nid("gain")?));
    assert!(reachable.contains(&nid("out")?));
    assert!(!reachable.contains(&nid("dead_osc")?));

    // 断开连线与级联移除节点。
    assert!(graph.disconnect(
        &PortRef::new(nid("in")?, "audio"),
        &PortRef::new(nid("gain")?, "audio"),
    ));
    assert!(!graph.disconnect(
        &PortRef::new(nid("in")?, "audio"),
        &PortRef::new(nid("gain")?, "audio"),
    ));
    let removed = graph.remove_node(&nid("gain")?)?;
    assert_eq!(removed.id, nid("gain")?);
    assert_eq!(graph.connections.len(), 0);
    Ok(())
}

#[test]
fn cycle_detection_rejects_active_cycle_and_allows_muted_edge() -> TestResult {
    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(nid("a")?, node_types::MATH_ADD))?;
    graph.add_node(Node::new(nid("b")?, node_types::MATH_MUL))?;
    graph.add_node(Node::new(nid("pan")?, node_types::STEREO_PAN))?;
    graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;

    graph.connect(conn("a", "out", "b", "a")?)?;
    graph.connect(conn("b", "out", "a", "a")?)?;
    graph.connect(conn("b", "out", "pan", "audio")?)?;
    graph.connect(conn("pan", "out", "out", "audio")?)?;

    let err = validate_graph(&graph, &BTreeMap::new());
    assert!(matches!(err, Err(GraphError::CycleDetected { .. })));

    // 将回边静音后不再构成活跃拓扑环，应允许通过校验。
    graph.connections[1].muted = true;
    let order = validate_graph(&graph, &BTreeMap::new())?;
    let (Some(pos_a), Some(pos_b)) = (
        order.iter().position(|id| id.as_str() == "a"),
        order.iter().position(|id| id.as_str() == "b"),
    ) else {
        panic!("拓扑排序缺少预期节点");
    };
    assert!(pos_a < pos_b);

    // 自环也必须被拒绝。
    let mut self_loop = NodeGraph::new();
    self_loop.add_node(Node::new(nid("x")?, node_types::MATH_ADD))?;
    self_loop.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    self_loop.connect(conn("x", "out", "x", "a")?)?;
    assert!(matches!(
        self_loop.topological_order(),
        Err(GraphError::CycleDetected { .. })
    ));
    Ok(())
}

#[test]
fn socket_type_mismatch_is_rejected() -> TestResult {
    assert!(is_socket_compatible(SocketType::Int, SocketType::Control));
    assert!(is_socket_compatible(SocketType::Int, SocketType::AudioMono));
    assert!(is_socket_compatible(
        SocketType::Control,
        SocketType::AudioMono
    ));
    assert!(is_socket_compatible(
        SocketType::AudioMono,
        SocketType::Control
    ));
    assert!(!is_socket_compatible(SocketType::Control, SocketType::Int));
    assert!(!is_socket_compatible(
        SocketType::AudioMono,
        SocketType::AudioStereo
    ));
    assert!(!is_socket_compatible(
        SocketType::Note,
        SocketType::AudioStereo
    ));

    // 单声道振荡器直接接入立体声输出必须被拒绝（需经 `stereo.pan` 或 `stereo.from_mono`）。
    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(nid("osc")?, node_types::OSC_SINE))?;
    graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    graph.connect(conn("osc", "out", "out", "audio")?)?;

    assert!(matches!(
        validate_graph(&graph, &BTreeMap::new()),
        Err(GraphError::SocketTypeMismatch {
            from_type: SocketType::AudioMono,
            to_type: SocketType::AudioStereo,
            ..
        })
    ));

    // 浮点控制信号不能隐式截断为 `osc.noise.seed: Int`。
    let mut trunc_graph = NodeGraph::new();
    trunc_graph.add_node(Node::new(nid("val")?, node_types::VALUE_FLOAT))?;
    trunc_graph.add_node(Node::new(nid("noise")?, node_types::OSC_NOISE))?;
    trunc_graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    trunc_graph.connect(conn("val", "value", "noise", "seed")?)?;

    assert!(matches!(
        validate_graph(&trunc_graph, &BTreeMap::new()),
        Err(GraphError::SocketTypeMismatch {
            from_type: SocketType::Control,
            to_type: SocketType::Int,
            ..
        })
    ));
    Ok(())
}

#[test]
fn duplicate_input_connection_and_multi_input_behavior() -> TestResult {
    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(nid("in1")?, node_types::AUDIO_INPUT))?;
    graph.add_node(Node::new(nid("in2")?, node_types::AUDIO_INPUT))?;
    graph.add_node(Node::new(nid("gain")?, node_types::STEREO_GAIN))?;
    graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    graph.connect(conn("in1", "audio", "gain", "audio")?)?;
    graph.connect(conn("in2", "audio", "gain", "audio")?)?;
    graph.connect(conn("gain", "out", "out", "audio")?)?;

    assert!(matches!(
        validate_graph(&graph, &BTreeMap::new()),
        Err(GraphError::DuplicateInputConnection { .. })
    ));

    // 将重复输入之一静音后应通过校验。
    graph.connections[1].muted = true;
    assert!(validate_graph(&graph, &BTreeMap::new()).is_ok());

    // `stereo.mix` 的 `audio` 端口支持 `multi_input`，允许两条活跃连线同时接入。
    let mut mix_graph = NodeGraph::new();
    mix_graph.add_node(Node::new(nid("in1")?, node_types::AUDIO_INPUT))?;
    mix_graph.add_node(Node::new(nid("in2")?, node_types::AUDIO_INPUT))?;
    mix_graph.add_node(Node::new(nid("mix")?, node_types::STEREO_MIX))?;
    mix_graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    mix_graph.connect(conn("in1", "audio", "mix", "audio")?)?;
    mix_graph.connect(conn("in2", "audio", "mix", "audio")?)?;
    mix_graph.connect(conn("mix", "out", "out", "audio")?)?;
    assert!(validate_graph(&mix_graph, &BTreeMap::new()).is_ok());
    Ok(())
}

#[test]
fn parameter_and_context_validation_errors() -> TestResult {
    // 缺少输出节点。
    let mut no_out = NodeGraph::new();
    no_out.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    assert!(matches!(
        validate_graph(&no_out, &BTreeMap::new()),
        Err(GraphError::MissingOutputNode)
    ));

    // 参数超界。
    let mut out_of_range = NodeGraph::new();
    let gain_node = Node::new(nid("gain")?, node_types::STEREO_GAIN).with_param("gain", 9.0);
    out_of_range.add_node(gain_node)?;
    out_of_range.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    assert!(matches!(
        validate_graph(&out_of_range, &BTreeMap::new()),
        Err(GraphError::ParameterOutOfRange { .. })
    ));

    // 非有限数参数。
    let mut non_finite = NodeGraph::new();
    non_finite
        .add_node(Node::new(nid("gain")?, node_types::STEREO_GAIN).with_param("gain", f64::NAN))?;
    non_finite.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    assert!(matches!(
        validate_graph(&non_finite, &BTreeMap::new()),
        Err(GraphError::NonFiniteParameter { .. })
    ));

    // 未知参数。
    let mut unknown_param = NodeGraph::new();
    unknown_param
        .add_node(Node::new(nid("gain")?, node_types::STEREO_GAIN).with_param("ghost", 1.0))?;
    unknown_param.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    assert!(matches!(
        validate_graph(&unknown_param, &BTreeMap::new()),
        Err(GraphError::UnknownParameter { .. })
    ));

    // 端口方向反转。
    let mut bad_dir = NodeGraph::new();
    bad_dir.add_node(Node::new(nid("gain")?, node_types::STEREO_GAIN))?;
    bad_dir.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    bad_dir.connect(conn("gain", "audio", "out", "audio")?)?;
    assert!(matches!(
        validate_graph(&bad_dir, &BTreeMap::new()),
        Err(GraphError::InvalidPortDirection { .. })
    ));
    Ok(())
}

#[test]
fn group_instance_and_recursion_cycle_rejection() -> TestResult {
    let builtins = builtin_groups();

    // 顶层图合法调用内置 `preset.fx.gain` 节点组。
    let mut top = NodeGraph::new();
    top.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    top.add_node(
        Node::new(nid("fx")?, node_types::NODE_GROUP)
            .with_group_ref(gid(PRESET_FX_GAIN)?)
            .with_param("gain", 0.5),
    )?;
    top.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    top.connect(conn("in", "audio", "fx", "audio")?)?;
    top.connect(conn("fx", "audio", "out", "audio")?)?;
    assert!(validate_graph(&top, &builtins).is_ok());

    // 未知组引用被拒绝。
    let mut unknown_ref = NodeGraph::new();
    unknown_ref.add_node(
        Node::new(nid("fx")?, node_types::NODE_GROUP).with_group_ref(gid("group.missing")?),
    )?;
    unknown_ref.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    assert!(matches!(
        validate_graph(&unknown_ref, &builtins),
        Err(GraphError::UnknownGroupRef { .. })
    ));

    // 构造 A -> B -> A 互递归组库，验证被 `GroupRecursionCycle` 拒绝。
    let make_wrapper = |self_id: &str, target_id: &str| -> Result<NodeGroup, BoxError> {
        let iface = NodeGroupInterface::new(
            vec![GroupSocket::new("audio", "输入", SocketType::AudioStereo)],
            vec![GroupSocket::new("audio", "输出", SocketType::AudioStereo)],
        );
        let mut g = NodeGraph::new();
        g.add_node(Node::new(nid("in")?, node_types::GROUP_INPUT))?;
        let call = Node::new(nid("call")?, node_types::NODE_GROUP).with_group_ref(gid(target_id)?);
        g.add_node(call)?;
        g.add_node(Node::new(nid("out")?, node_types::GROUP_OUTPUT))?;
        g.connect(conn("in", "audio", "call", "audio")?)?;
        g.connect(conn("call", "audio", "out", "audio")?)?;
        Ok(NodeGroup::new(gid(self_id)?, self_id, false, iface, g))
    };

    let group_a = make_wrapper("group.a", "group.b")?;
    let group_b = make_wrapper("group.b", "group.a")?;
    let mut cyclic_lib = BTreeMap::new();
    cyclic_lib.insert(group_a.id.clone(), group_a);
    cyclic_lib.insert(group_b.id.clone(), group_b);

    assert!(matches!(
        validate_group_library(&cyclic_lib),
        Err(GraphError::GroupRecursionCycle { .. })
    ));

    // 自递归组 C -> C 也必须被拒绝。
    let group_c = make_wrapper("group.c", "group.c")?;
    assert!(matches!(
        validate_group(&group_c, &BTreeMap::new()),
        Err(GraphError::GroupRecursionCycle { .. })
    ));
    Ok(())
}

#[test]
fn repeat_zone_validation_enforces_pairing_bounds_and_causality() -> TestResult {
    let slot = vec![RepeatCarrySlot::new("acc", "累加", SocketType::Control).with_default(0.0)];

    // 迭代次数超过上限 64 被拒绝。
    let over_spec = RepeatZoneSpec::new("z1", MAX_REPEAT_ITERATIONS + 1, slot.clone());
    let mut over_graph = NodeGraph::new();
    let rin =
        Node::new(nid("rin")?, node_types::ZONE_REPEAT_INPUT).with_repeat_zone(over_spec.clone());
    let rout = Node::new(nid("rout")?, node_types::ZONE_REPEAT_OUTPUT).with_repeat_zone(over_spec);
    over_graph.add_node(rin)?;
    over_graph.add_node(rout)?;
    over_graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    assert!(matches!(
        validate_graph(&over_graph, &BTreeMap::new()),
        Err(GraphError::InvalidRepeatZone { .. })
    ));

    // 缺少配对出口节点被拒绝。
    let valid_spec = RepeatZoneSpec::new("z2", 4, slot.clone());
    let mut unpaired = NodeGraph::new();
    unpaired.add_node(
        Node::new(nid("rin")?, node_types::ZONE_REPEAT_INPUT).with_repeat_zone(valid_spec.clone()),
    )?;
    unpaired.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    assert!(matches!(
        validate_graph(&unpaired, &BTreeMap::new()),
        Err(GraphError::InvalidRepeatZone { .. })
    ));

    // 出口反向喂给入口违反因果顺序被拒绝。
    let mut reversed = NodeGraph::new();
    reversed.add_node(
        Node::new(nid("rin")?, node_types::ZONE_REPEAT_INPUT).with_repeat_zone(valid_spec.clone()),
    )?;
    reversed.add_node(
        Node::new(nid("rout")?, node_types::ZONE_REPEAT_OUTPUT).with_repeat_zone(valid_spec),
    )?;
    reversed.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    reversed.connect(conn("rout", "acc", "rin", "acc")?)?;
    assert!(matches!(
        validate_graph(&reversed, &BTreeMap::new()),
        Err(GraphError::InvalidRepeatZone { .. })
    ));

    // 携带槽不可占用保留端口名 `iteration`。
    let reserved = RepeatZoneSpec::new(
        "z3",
        2,
        vec![RepeatCarrySlot::new("iteration", "冲突", SocketType::Int)],
    );
    let mut bad_slot = NodeGraph::new();
    bad_slot.add_node(
        Node::new(nid("rin")?, node_types::ZONE_REPEAT_INPUT).with_repeat_zone(reserved.clone()),
    )?;
    bad_slot.add_node(
        Node::new(nid("rout")?, node_types::ZONE_REPEAT_OUTPUT).with_repeat_zone(reserved),
    )?;
    bad_slot.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    assert!(matches!(
        validate_graph(&bad_slot, &BTreeMap::new()),
        Err(GraphError::InvalidRepeatZone { .. })
    ));
    Ok(())
}

#[test]
fn all_builtin_groups_validate_and_json_round_trip() -> TestResult {
    let groups = builtin_groups();
    let expected_ids = [
        PRESET_SYNTH_BASIC,
        PRESET_PIANO_TRANSPARENT,
        PRESET_SAMPLER_BASIC,
        PRESET_FX_LOWPASS,
        PRESET_FX_DELAY,
        PRESET_FX_GAIN,
    ];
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
