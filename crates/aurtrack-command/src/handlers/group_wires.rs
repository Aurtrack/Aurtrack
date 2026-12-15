use std::collections::BTreeSet;

use aurtrack_core::{GroupId, NodeId};
use aurtrack_doc::Project;
use aurtrack_graph::{
    Connection, PortDirection, PortRef, is_socket_compatible, node_types, resolve_node_ports,
};
use serde_json::{Value, json};

use crate::args::{
    GroupConnectArgs, GroupDisconnectArgs, GroupSetConnectionMutedArgs, GroupSetInterfaceArgs,
};
use crate::error::CommandError;

use super::automation::prune_automation_for_group_interface;
use super::{ensure_non_empty_name, parse_args};

/// 处理 `group.connect`：建立端口连线并校验类型兼容，单输入端口支持自动替换已有活跃连线。
pub(crate) fn handle_group_connect(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupConnectArgs = parse_args(raw)?;
    let to_multi_input = validate_connection_ports(
        project,
        &args.group_id,
        &args.from_node,
        &args.from_port,
        &args.to_node,
        &args.to_port,
    )?;

    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };

    let from_ref = PortRef::new(args.from_node.clone(), args.from_port.clone());
    let to_ref = PortRef::new(args.to_node.clone(), args.to_port.clone());

    let has_exact_active = group
        .graph
        .connections
        .iter()
        .any(|conn| !conn.muted && conn.from == from_ref && conn.to == to_ref);
    let has_exact_muted = group
        .graph
        .connections
        .iter()
        .any(|conn| conn.muted && conn.from == from_ref && conn.to == to_ref);

    let mut replaced_count = 0usize;
    if !has_exact_active {
        if !to_multi_input && args.replace_existing {
            let before = group.graph.connections.len();
            group
                .graph
                .connections
                .retain(|conn| conn.muted || conn.to != to_ref);
            replaced_count = before - group.graph.connections.len();
        }
        if has_exact_muted {
            let mut unmuted_one = false;
            group.graph.connections.retain_mut(|conn| {
                if conn.from == from_ref && conn.to == to_ref {
                    if unmuted_one {
                        false
                    } else {
                        conn.muted = false;
                        unmuted_one = true;
                        true
                    }
                } else {
                    true
                }
            });
        } else {
            group
                .graph
                .connections
                .push(Connection::new(from_ref, to_ref));
        }
    }

    Ok(json!({
        "group_id": args.group_id,
        "from_node": args.from_node,
        "from_port": args.from_port,
        "to_node": args.to_node,
        "to_port": args.to_port,
        "replaced_count": replaced_count,
    }))
}

/// 处理 `group.disconnect`：移除匹配起止端口的连线。
pub(crate) fn handle_group_disconnect(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupDisconnectArgs = parse_args(raw)?;
    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };

    let from_ref = PortRef::new(args.from_node, args.from_port);
    let to_ref = PortRef::new(args.to_node, args.to_port);
    let before = group.graph.connections.len();
    group
        .graph
        .connections
        .retain(|conn| conn.from != from_ref || conn.to != to_ref);
    let removed_count = before - group.graph.connections.len();

    if removed_count == 0 {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 中未找到从 {}.{} 到 {}.{} 的连线",
            args.group_id, from_ref.node, from_ref.port, to_ref.node, to_ref.port
        )));
    }

    Ok(json!({
        "group_id": args.group_id,
        "removed_count": removed_count,
    }))
}

/// 处理 `group.set_connection_muted`：切换指定连线的静音状态。
pub(crate) fn handle_group_set_connection_muted(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupSetConnectionMutedArgs = parse_args(raw)?;
    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };

    let from_ref = PortRef::new(args.from_node, args.from_port);
    let to_ref = PortRef::new(args.to_node, args.to_port);
    let mut matched = 0usize;
    for conn in &mut group.graph.connections {
        if conn.from == from_ref && conn.to == to_ref {
            conn.muted = args.muted;
            matched += 1;
        }
    }
    if matched == 0 {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 中未找到从 {}.{} 到 {}.{} 的连线",
            args.group_id, from_ref.node, from_ref.port, to_ref.node, to_ref.port
        )));
    }

    Ok(json!({
        "group_id": args.group_id,
        "muted": args.muted,
    }))
}

/// 处理 `group.set_interface`：更新节点组元数据及接口，并清理本组与其他引用组内的失效连线。
pub(crate) fn handle_group_set_interface(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupSetInterfaceArgs = parse_args(raw)?;
    let inputs_changed = args.inputs.is_some();
    let (name, is_instrument, valid_inputs, valid_outputs, input_count, output_count) = {
        let Some(group) = project.groups.get_mut(&args.group_id) else {
            return Err(CommandError::NotFound(format!(
                "节点组 `{}` 不存在",
                args.group_id
            )));
        };
        if let Some(new_name) = args.name {
            ensure_non_empty_name(&new_name, "节点组名称")?;
            group.name = new_name;
        }
        if let Some(inst) = args.is_instrument {
            group.is_instrument = inst;
        }
        if let Some(inputs) = args.inputs {
            group.interface.inputs = inputs;
        }
        if let Some(outputs) = args.outputs {
            group.interface.outputs = outputs;
        }

        let valid_inputs: BTreeSet<String> = group
            .interface
            .inputs
            .iter()
            .map(|socket| socket.id.clone())
            .collect();
        let valid_outputs: BTreeSet<String> = group
            .interface
            .outputs
            .iter()
            .map(|socket| socket.id.clone())
            .collect();
        prune_self_boundary_wires(group, &valid_inputs, &valid_outputs);

        (
            group.name.clone(),
            group.is_instrument,
            valid_inputs,
            valid_outputs,
            group.interface.inputs.len(),
            group.interface.outputs.len(),
        )
    };

    prune_external_group_ref_wires(project, &args.group_id, &valid_inputs, &valid_outputs);
    if inputs_changed {
        prune_automation_for_group_interface(project, &args.group_id);
    }

    Ok(json!({
        "group_id": args.group_id,
        "name": name,
        "is_instrument": is_instrument,
        "input_count": input_count,
        "output_count": output_count,
    }))
}

fn validate_connection_ports(
    project: &Project,
    group_id: &GroupId,
    from_node_id: &NodeId,
    from_port_name: &str,
    to_node_id: &NodeId,
    to_port_name: &str,
) -> Result<bool, CommandError> {
    let Some(group) = project.groups.get(group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{group_id}` 不存在"
        )));
    };
    let Some(from_node) = group.graph.nodes.get(from_node_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{group_id}` 中不存在源节点 `{from_node_id}`"
        )));
    };
    let Some(to_node) = group.graph.nodes.get(to_node_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{group_id}` 中不存在目标节点 `{to_node_id}`"
        )));
    };

    let from_outputs = resolve_node_ports(
        from_node,
        PortDirection::Output,
        Some(&group.interface),
        &project.groups,
    )?;
    let to_inputs = resolve_node_ports(
        to_node,
        PortDirection::Input,
        Some(&group.interface),
        &project.groups,
    )?;

    let Some(from_spec) = from_outputs.iter().find(|port| port.id == from_port_name) else {
        return Err(CommandError::ValidationFailed(format!(
            "源节点 `{from_node_id}` 不存在输出端口 `{from_port_name}`"
        )));
    };
    let Some(to_spec) = to_inputs.iter().find(|port| port.id == to_port_name) else {
        return Err(CommandError::ValidationFailed(format!(
            "目标节点 `{to_node_id}` 不存在输入端口 `{to_port_name}`"
        )));
    };

    if !is_socket_compatible(from_spec.socket_type, to_spec.socket_type) {
        return Err(CommandError::ValidationFailed(format!(
            "端口类型不兼容：{from_node_id}.{from_port_name}（{}）无法连接到 {to_node_id}.{to_port_name}（{}）",
            from_spec.socket_type, to_spec.socket_type
        )));
    }
    Ok(to_spec.multi_input)
}

fn prune_self_boundary_wires(
    group: &mut aurtrack_graph::NodeGroup,
    valid_inputs: &BTreeSet<String>,
    valid_outputs: &BTreeSet<String>,
) {
    let input_nodes: BTreeSet<NodeId> = group
        .graph
        .nodes
        .iter()
        .filter(|(_, node)| node.type_id == node_types::GROUP_INPUT)
        .map(|(id, _)| id.clone())
        .collect();
    let output_nodes: BTreeSet<NodeId> = group
        .graph
        .nodes
        .iter()
        .filter(|(_, node)| node.type_id == node_types::GROUP_OUTPUT)
        .map(|(id, _)| id.clone())
        .collect();

    for id in &output_nodes {
        if let Some(node) = group.graph.nodes.get_mut(id) {
            node.params.retain(|key, _| valid_outputs.contains(key));
        }
    }

    group.graph.connections.retain(|conn| {
        let from_ok =
            !input_nodes.contains(&conn.from.node) || valid_inputs.contains(&conn.from.port);
        let to_ok = !output_nodes.contains(&conn.to.node) || valid_outputs.contains(&conn.to.port);
        from_ok && to_ok
    });
}

fn prune_external_group_ref_wires(
    project: &mut Project,
    target_group_id: &GroupId,
    valid_inputs: &BTreeSet<String>,
    valid_outputs: &BTreeSet<String>,
) {
    for other_group in project.groups.values_mut() {
        let ref_nodes: BTreeSet<NodeId> = other_group
            .graph
            .nodes
            .iter()
            .filter(|(_, node)| {
                node.type_id == node_types::NODE_GROUP
                    && node.group_ref.as_ref() == Some(target_group_id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        if ref_nodes.is_empty() {
            continue;
        }
        for id in &ref_nodes {
            if let Some(node) = other_group.graph.nodes.get_mut(id) {
                node.params.retain(|key, _| valid_inputs.contains(key));
            }
        }
        other_group.graph.connections.retain(|conn| {
            let to_ok = !ref_nodes.contains(&conn.to.node) || valid_inputs.contains(&conn.to.port);
            let from_ok =
                !ref_nodes.contains(&conn.from.node) || valid_outputs.contains(&conn.from.port);
            to_ok && from_ok
        });
    }
}
