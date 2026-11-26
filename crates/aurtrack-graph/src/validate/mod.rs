mod groups;
mod repeat_zone;

use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{GroupId, NodeId};

use crate::error::GraphError;
use crate::graph::{GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface};
use crate::registry::{find_node_type, node_types};
use crate::types::{PortDirection, PortSpec, PortSpecRef, RepeatCarrySlot, SocketType};

use self::groups::{GroupLookup, check_group_recursion_from_graph, validate_group_interface};
use self::repeat_zone::{validate_repeat_zone_causality, validate_repeat_zones};

/// 检查上游输出类型 `from` 是否允许连接到下游输入类型 `to`。
///
/// 显式兼容规则（零静默立体声混叠、零隐式浮点截断）：
/// 1. 相同类型始终兼容；
/// 2. `Int` 可无损提升为 `Control` 或 `AudioMono`（便于循环索引直接参与数学/DSP 计算）；
/// 3. `Control` 与 `AudioMono` 互为单通道标量流，允许互连（例如包络、数学原语与单声道信号互连）；
/// 4. `AudioStereo` 仅能与 `AudioStereo` 互连（单声道升立体声须显式经 `stereo.pan` 或 `stereo.from_mono`）；
/// 5. `Note` 仅能与 `Note` 互连；
/// 6. 禁止 `Control` / `AudioMono` 隐式截断为 `Int`。
pub const fn is_socket_compatible(from: SocketType, to: SocketType) -> bool {
    matches!(
        (from, to),
        (SocketType::AudioStereo, SocketType::AudioStereo)
            | (SocketType::Note, SocketType::Note)
            | (
                SocketType::Int,
                SocketType::Int | SocketType::Control | SocketType::AudioMono,
            )
            | (
                SocketType::Control | SocketType::AudioMono,
                SocketType::Control | SocketType::AudioMono,
            )
    )
}

/// 解析节点在指定方向上的完整有效端口列表（支持静态原语、组边界、组实例与重复区）。
pub fn resolve_node_ports(
    node: &Node,
    direction: PortDirection,
    group_interface: Option<&NodeGroupInterface>,
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<Vec<PortSpec>, GraphError> {
    let lookup = GroupLookup {
        groups,
        current: None,
    };
    resolve_node_ports_with_lookup(node, direction, group_interface, lookup)
}

fn resolve_node_ports_with_lookup(
    node: &Node,
    direction: PortDirection,
    group_interface: Option<&NodeGroupInterface>,
    lookup: GroupLookup<'_>,
) -> Result<Vec<PortSpec>, GraphError> {
    let Some(spec) = find_node_type(&node.type_id) else {
        return Err(GraphError::UnknownNodeType {
            node: node.id.clone(),
            node_type: node.type_id.clone(),
        });
    };

    match node.type_id.as_str() {
        node_types::GROUP_INPUT => {
            let Some(iface) = group_interface else {
                return Err(GraphError::InvalidNodeContext {
                    node: node.id.clone(),
                    reason: "`group.input` 只能位于节点组内部".to_owned(),
                });
            };
            Ok(match direction {
                PortDirection::Input => Vec::new(),
                PortDirection::Output => {
                    iface.inputs.iter().map(GroupSocket::to_port_spec).collect()
                },
            })
        },
        node_types::GROUP_OUTPUT => {
            let Some(iface) = group_interface else {
                return Err(GraphError::InvalidNodeContext {
                    node: node.id.clone(),
                    reason: "`group.output` 只能位于节点组内部".to_owned(),
                });
            };
            Ok(match direction {
                PortDirection::Input => iface
                    .outputs
                    .iter()
                    .map(GroupSocket::to_port_spec)
                    .collect(),
                PortDirection::Output => Vec::new(),
            })
        },
        node_types::NODE_GROUP => {
            let Some(group_id) = &node.group_ref else {
                return Err(GraphError::MissingGroupRef {
                    node: node.id.clone(),
                });
            };
            let Some(target) = lookup.get(group_id) else {
                return Err(GraphError::UnknownGroupRef {
                    node: node.id.clone(),
                    group: group_id.clone(),
                });
            };
            let sockets = match direction {
                PortDirection::Input => &target.interface.inputs,
                PortDirection::Output => &target.interface.outputs,
            };
            Ok(sockets.iter().map(GroupSocket::to_port_spec).collect())
        },
        node_types::ZONE_REPEAT_INPUT | node_types::ZONE_REPEAT_OUTPUT => {
            let mut ports: Vec<PortSpec> = match direction {
                PortDirection::Input => spec
                    .inputs
                    .iter()
                    .copied()
                    .map(PortSpecRef::to_owned_spec)
                    .collect(),
                PortDirection::Output => spec
                    .outputs
                    .iter()
                    .copied()
                    .map(PortSpecRef::to_owned_spec)
                    .collect(),
            };
            if let Some(zone) = &node.repeat_zone {
                ports.extend(zone.carry_slots.iter().map(RepeatCarrySlot::to_port_spec));
            }
            Ok(ports)
        },
        _ => Ok(match direction {
            PortDirection::Input => spec
                .inputs
                .iter()
                .copied()
                .map(PortSpecRef::to_owned_spec)
                .collect(),
            PortDirection::Output => spec
                .outputs
                .iter()
                .copied()
                .map(PortSpecRef::to_owned_spec)
                .collect(),
        }),
    }
}

/// 校验顶层节点图（要求包含 `audio.output`），通过时返回确定性拓扑排序。
pub fn validate_graph(
    graph: &NodeGraph,
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<Vec<NodeId>, GraphError> {
    let lookup = GroupLookup {
        groups,
        current: None,
    };
    let order = validate_graph_internal(graph, lookup)?;
    check_group_recursion_from_graph(graph, lookup, &mut Vec::new(), &mut BTreeSet::new())?;
    Ok(order)
}

/// 校验单个节点组（接口声明、内部图与组递归环），通过时返回组内拓扑排序。
pub fn validate_group(
    group: &NodeGroup,
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<Vec<NodeId>, GraphError> {
    validate_group_interface(&group.id, &group.interface)?;
    let lookup = GroupLookup {
        groups,
        current: Some(group),
    };
    let order = validate_graph_internal(&group.graph, lookup)?;
    let mut stack = vec![group.id.clone()];
    let mut visited = BTreeSet::new();
    check_group_recursion_from_graph(&group.graph, lookup, &mut stack, &mut visited)?;
    Ok(order)
}

/// 校验完整节点组库中的所有节点组，确保键值一致、无非法图且全局无组递归环。
pub fn validate_group_library(groups: &BTreeMap<GroupId, NodeGroup>) -> Result<(), GraphError> {
    for (key, group) in groups {
        if key != &group.id {
            return Err(GraphError::InvalidGroupInterface {
                group: group.id.clone(),
                reason: format!("组库键 `{key}` 与节点组自身标识 `{}` 不一致", group.id),
            });
        }
        validate_group(group, groups)?;
    }
    Ok(())
}

fn validate_graph_internal(
    graph: &NodeGraph,
    lookup: GroupLookup<'_>,
) -> Result<Vec<NodeId>, GraphError> {
    let required_output = if lookup.interface().is_some() {
        node_types::GROUP_OUTPUT
    } else {
        node_types::AUDIO_OUTPUT
    };
    let has_output = graph
        .nodes
        .values()
        .any(|node| node.type_id == required_output);
    if !has_output {
        return Err(GraphError::MissingOutputNode);
    }

    let mut input_ports_map: BTreeMap<NodeId, Vec<PortSpec>> = BTreeMap::new();
    let mut output_ports_map: BTreeMap<NodeId, Vec<PortSpec>> = BTreeMap::new();

    for (key, node) in &graph.nodes {
        if key != &node.id {
            return Err(GraphError::InvalidNodeContext {
                node: node.id.clone(),
                reason: format!("节点表键 `{key}` 与节点自身标识 `{}` 不一致", node.id),
            });
        }
        let is_repeat_node = matches!(
            node.type_id.as_str(),
            node_types::ZONE_REPEAT_INPUT | node_types::ZONE_REPEAT_OUTPUT
        );
        if !is_repeat_node && let Some(zone) = &node.repeat_zone {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: zone.zone_id.clone(),
                reason: format!("非重复区节点 `{}` 不允许携带 repeat_zone 配置", node.id),
            });
        }

        let inputs =
            resolve_node_ports_with_lookup(node, PortDirection::Input, lookup.interface(), lookup)?;
        let outputs = resolve_node_ports_with_lookup(
            node,
            PortDirection::Output,
            lookup.interface(),
            lookup,
        )?;
        validate_node_params(node, &inputs)?;
        input_ports_map.insert(node.id.clone(), inputs);
        output_ports_map.insert(node.id.clone(), outputs);
    }

    let repeat_pairs = validate_repeat_zones(graph)?;
    validate_connections(graph, &input_ports_map, &output_ports_map)?;
    let order = graph.topological_order()?;
    validate_repeat_zone_causality(graph, &repeat_pairs)?;
    Ok(order)
}

fn validate_node_params(node: &Node, inputs: &[PortSpec]) -> Result<(), GraphError> {
    for (param, &value) in &node.params {
        let Some(port) = inputs.iter().find(|spec| spec.id == *param) else {
            return Err(GraphError::UnknownParameter {
                node: node.id.clone(),
                param: param.clone(),
            });
        };
        if !value.is_finite() {
            return Err(GraphError::NonFiniteParameter {
                node: node.id.clone(),
                param: param.clone(),
                value,
            });
        }
        let below_min = port.min.is_some_and(|lo| value < lo);
        let above_max = port.max.is_some_and(|hi| value > hi);
        if below_min || above_max {
            return Err(GraphError::ParameterOutOfRange {
                node: node.id.clone(),
                param: param.clone(),
                value,
                min: port.min.unwrap_or(f64::NEG_INFINITY),
                max: port.max.unwrap_or(f64::INFINITY),
            });
        }
    }
    Ok(())
}

fn find_connection_port<'a>(
    node: &NodeId,
    port_name: &str,
    expected_ports: &'a [PortSpec],
    opposite_ports: &[PortSpec],
    expected_label: &'static str,
) -> Result<&'a PortSpec, GraphError> {
    if let Some(port) = expected_ports.iter().find(|p| p.id == port_name) {
        return Ok(port);
    }
    if opposite_ports.iter().any(|p| p.id == port_name) {
        return Err(GraphError::InvalidPortDirection {
            node: node.clone(),
            port: port_name.to_owned(),
            expected: expected_label,
        });
    }
    Err(GraphError::UnknownPort {
        node: node.clone(),
        port: port_name.to_owned(),
    })
}

fn validate_connections(
    graph: &NodeGraph,
    input_ports_map: &BTreeMap<NodeId, Vec<PortSpec>>,
    output_ports_map: &BTreeMap<NodeId, Vec<PortSpec>>,
) -> Result<(), GraphError> {
    let mut active_inputs: BTreeSet<(NodeId, String)> = BTreeSet::new();

    for conn in &graph.connections {
        let (Some(from_outputs), Some(from_inputs)) = (
            output_ports_map.get(&conn.from.node),
            input_ports_map.get(&conn.from.node),
        ) else {
            return Err(GraphError::UnknownNode(conn.from.node.clone()));
        };
        let (Some(to_inputs), Some(to_outputs)) = (
            input_ports_map.get(&conn.to.node),
            output_ports_map.get(&conn.to.node),
        ) else {
            return Err(GraphError::UnknownNode(conn.to.node.clone()));
        };

        let from_port = find_connection_port(
            &conn.from.node,
            &conn.from.port,
            from_outputs,
            from_inputs,
            "输出端口",
        )?;
        let to_port = find_connection_port(
            &conn.to.node,
            &conn.to.port,
            to_inputs,
            to_outputs,
            "输入端口",
        )?;

        if !is_socket_compatible(from_port.socket_type, to_port.socket_type) {
            return Err(GraphError::SocketTypeMismatch {
                from_node: conn.from.node.clone(),
                from_port: conn.from.port.clone(),
                from_type: from_port.socket_type,
                to_node: conn.to.node.clone(),
                to_port: conn.to.port.clone(),
                to_type: to_port.socket_type,
            });
        }

        if !conn.muted
            && !to_port.multi_input
            && !active_inputs.insert((conn.to.node.clone(), conn.to.port.clone()))
        {
            return Err(GraphError::DuplicateInputConnection {
                node: conn.to.node.clone(),
                port: conn.to.port.clone(),
            });
        }
    }
    Ok(())
}
