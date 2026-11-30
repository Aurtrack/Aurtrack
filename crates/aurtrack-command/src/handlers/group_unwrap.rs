use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{GroupId, NodeId};
use aurtrack_doc::Project;
use aurtrack_graph::{
    Connection, Node, NodeGroup, PortDirection, PortRef, PortSpec, node_types, resolve_node_ports,
};
use serde_json::{Value, json};

use crate::args::GroupUnwrapNodeArgs;
use crate::error::CommandError;

use super::group::{
    existing_zone_ids, is_group_boundary, next_unique_node_id, next_unique_zone_id,
};
use super::parse_args;

type PortConnections = BTreeMap<String, Vec<Connection>>;

struct UnwrapContext<'a> {
    child: &'a NodeGroup,
    child_in_nodes: BTreeSet<NodeId>,
    child_out_nodes: BTreeSet<NodeId>,
    node_id_map: BTreeMap<NodeId, NodeId>,
    parent_in_by_port: PortConnections,
    parent_out_by_port: PortConnections,
    wrapper_params: &'a BTreeMap<String, f64>,
    child_input_specs: &'a BTreeMap<NodeId, Vec<PortSpec>>,
}

/// 处理 `group.unwrap_node`：将 `node.group` 实例内联展开回父节点组并桥接外部连线。
pub(crate) fn handle_group_unwrap_node(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupUnwrapNodeArgs = parse_args(raw)?;
    let (child_group_id, wrapper_params) = resolve_wrapper_target(project, &args)?;

    let Some(child_group) = project.groups.get(&child_group_id).cloned() else {
        return Err(CommandError::NotFound(format!(
            "引用的子节点组 `{child_group_id}` 不存在"
        )));
    };
    let child_input_specs = if wrapper_params.is_empty() {
        BTreeMap::new()
    } else {
        collect_child_input_port_specs(&child_group, &project.groups)?
    };

    let Some(parent_group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };
    let expanded_node_ids = inline_child_group_into_parent(
        parent_group,
        &args.node_id,
        &child_group,
        &wrapper_params,
        &child_input_specs,
    );

    Ok(json!({
        "group_id": args.group_id,
        "unwrapped_node_id": args.node_id,
        "expanded_node_ids": expanded_node_ids,
    }))
}

fn resolve_wrapper_target(
    project: &Project,
    args: &GroupUnwrapNodeArgs,
) -> Result<(GroupId, BTreeMap<String, f64>), CommandError> {
    let Some(parent) = project.groups.get(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };
    let Some(wrapper) = parent.graph.nodes.get(&args.node_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 中不存在节点 `{}`",
            args.group_id, args.node_id
        )));
    };
    if wrapper.type_id != node_types::NODE_GROUP {
        return Err(CommandError::ValidationFailed(format!(
            "仅 node.group 节点支持解包展开，节点 `{}` 类型为 `{}`",
            args.node_id, wrapper.type_id
        )));
    }
    let Some(child_id) = wrapper.group_ref.clone() else {
        return Err(CommandError::ValidationFailed(format!(
            "节点 `{}` 缺少 group_ref 引用",
            args.node_id
        )));
    };
    Ok((child_id, wrapper.params.clone()))
}

fn inline_child_group_into_parent(
    parent: &mut NodeGroup,
    wrapper_id: &NodeId,
    child: &NodeGroup,
    wrapper_params: &BTreeMap<String, f64>,
    child_input_specs: &BTreeMap<NodeId, Vec<PortSpec>>,
) -> Vec<NodeId> {
    let mut used_zones = existing_zone_ids(&parent.graph);
    let mut zone_id_map = BTreeMap::new();
    for old_zone in existing_zone_ids(&child.graph) {
        let fresh = next_unique_zone_id(&mut used_zones, &old_zone);
        zone_id_map.insert(old_zone, fresh);
    }

    let mut child_in_nodes = BTreeSet::new();
    let mut child_out_nodes = BTreeSet::new();
    let mut reserved = BTreeSet::new();
    let mut node_id_map: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    let mut expanded_nodes: BTreeMap<NodeId, Node> = BTreeMap::new();
    let mut expanded_node_ids = Vec::new();

    for (old_id, node) in &child.graph.nodes {
        if node.type_id == node_types::GROUP_INPUT {
            child_in_nodes.insert(old_id.clone());
            continue;
        }
        if node.type_id == node_types::GROUP_OUTPUT {
            child_out_nodes.insert(old_id.clone());
            continue;
        }
        let new_id = next_unique_node_id(&parent.graph.nodes, &mut reserved);
        let mut cloned = node.clone();
        cloned.id = new_id.clone();
        if let Some(ref mut spec) = cloned.repeat_zone
            && let Some(fresh_zone) = zone_id_map.get(&spec.zone_id)
        {
            spec.zone_id = fresh_zone.clone();
        }
        node_id_map.insert(old_id.clone(), new_id.clone());
        expanded_node_ids.push(new_id.clone());
        expanded_nodes.insert(new_id, cloned);
    }

    let (parent_in_by_port, parent_out_by_port, mut next_conns) =
        partition_parent_connections(parent, wrapper_id);

    let ctx = UnwrapContext {
        child,
        child_in_nodes,
        child_out_nodes,
        node_id_map,
        parent_in_by_port,
        parent_out_by_port,
        wrapper_params,
        child_input_specs,
    };
    bridge_child_connections(&ctx, &mut expanded_nodes, &mut next_conns);

    parent.graph.nodes.remove(wrapper_id);
    for (id, node) in expanded_nodes {
        parent.graph.nodes.insert(id, node);
    }
    parent.graph.connections = next_conns;
    expanded_node_ids
}

fn partition_parent_connections(
    parent: &mut NodeGroup,
    wrapper_id: &NodeId,
) -> (PortConnections, PortConnections, Vec<Connection>) {
    let mut parent_in_by_port: BTreeMap<String, Vec<Connection>> = BTreeMap::new();
    let mut parent_out_by_port: BTreeMap<String, Vec<Connection>> = BTreeMap::new();
    let mut other_conns = Vec::new();
    for conn in parent.graph.connections.drain(..) {
        if conn.to.node == *wrapper_id && conn.from.node != *wrapper_id {
            parent_in_by_port
                .entry(conn.to.port.clone())
                .or_default()
                .push(conn);
        } else if conn.from.node == *wrapper_id && conn.to.node != *wrapper_id {
            parent_out_by_port
                .entry(conn.from.port.clone())
                .or_default()
                .push(conn);
        } else if conn.from.node != *wrapper_id && conn.to.node != *wrapper_id {
            other_conns.push(conn);
        }
    }
    (parent_in_by_port, parent_out_by_port, other_conns)
}

fn bridge_child_connections(
    ctx: &UnwrapContext<'_>,
    expanded_nodes: &mut BTreeMap<NodeId, Node>,
    next_conns: &mut Vec<Connection>,
) {
    for conn in &ctx.child.graph.connections {
        let from_is_in = ctx.child_in_nodes.contains(&conn.from.node);
        let to_is_out = ctx.child_out_nodes.contains(&conn.to.node);
        match (from_is_in, to_is_out) {
            (false, false) => bridge_internal_edge(ctx, conn, next_conns),
            (true, false) => bridge_input_edge(ctx, conn, expanded_nodes, next_conns),
            (false, true) => bridge_output_edge(ctx, conn, next_conns),
            (true, true) => bridge_passthrough_edge(ctx, conn, next_conns),
        }
    }
}

fn bridge_internal_edge(
    ctx: &UnwrapContext<'_>,
    conn: &Connection,
    next_conns: &mut Vec<Connection>,
) {
    if let (Some(new_from), Some(new_to)) = (
        ctx.node_id_map.get(&conn.from.node),
        ctx.node_id_map.get(&conn.to.node),
    ) {
        next_conns.push(
            Connection::new(
                PortRef::new(new_from.clone(), conn.from.port.clone()),
                PortRef::new(new_to.clone(), conn.to.port.clone()),
            )
            .with_muted(conn.muted),
        );
    }
}

fn bridge_input_edge(
    ctx: &UnwrapContext<'_>,
    conn: &Connection,
    expanded_nodes: &mut BTreeMap<NodeId, Node>,
    next_conns: &mut Vec<Connection>,
) {
    let Some(new_to) = ctx.node_id_map.get(&conn.to.node) else {
        return;
    };
    let incoming = ctx.parent_in_by_port.get(&conn.from.port);
    let has_active_parent = incoming.is_some_and(|list| list.iter().any(|c| !c.muted));
    if let Some(list) = incoming {
        for p_in in list {
            next_conns.push(
                Connection::new(
                    p_in.from.clone(),
                    PortRef::new(new_to.clone(), conn.to.port.clone()),
                )
                .with_muted(p_in.muted || conn.muted),
            );
        }
    }
    if !has_active_parent
        && !conn.muted
        && let Some(&val) = ctx.wrapper_params.get(&conn.from.port)
        && port_accepts_value(ctx.child_input_specs, &conn.to.node, &conn.to.port, val)
        && let Some(dst_node) = expanded_nodes.get_mut(new_to)
    {
        dst_node.params.insert(conn.to.port.clone(), val);
    }
}

fn bridge_output_edge(
    ctx: &UnwrapContext<'_>,
    conn: &Connection,
    next_conns: &mut Vec<Connection>,
) {
    let Some(new_from) = ctx.node_id_map.get(&conn.from.node) else {
        return;
    };
    if let Some(list) = ctx.parent_out_by_port.get(&conn.to.port) {
        for p_out in list {
            next_conns.push(
                Connection::new(
                    PortRef::new(new_from.clone(), conn.from.port.clone()),
                    p_out.to.clone(),
                )
                .with_muted(conn.muted || p_out.muted),
            );
        }
    }
}

fn bridge_passthrough_edge(
    ctx: &UnwrapContext<'_>,
    conn: &Connection,
    next_conns: &mut Vec<Connection>,
) {
    if let (Some(in_list), Some(out_list)) = (
        ctx.parent_in_by_port.get(&conn.from.port),
        ctx.parent_out_by_port.get(&conn.to.port),
    ) {
        for p_in in in_list {
            for p_out in out_list {
                next_conns.push(
                    Connection::new(p_in.from.clone(), p_out.to.clone())
                        .with_muted(p_in.muted || conn.muted || p_out.muted),
                );
            }
        }
    }
}

fn collect_child_input_port_specs(
    child: &NodeGroup,
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<BTreeMap<NodeId, Vec<PortSpec>>, CommandError> {
    let mut specs = BTreeMap::new();
    for (id, node) in &child.graph.nodes {
        if !is_group_boundary(&node.type_id) {
            let inputs =
                resolve_node_ports(node, PortDirection::Input, Some(&child.interface), groups)?;
            specs.insert(id.clone(), inputs);
        }
    }
    Ok(specs)
}

fn port_accepts_value(
    specs: &BTreeMap<NodeId, Vec<PortSpec>>,
    node_id: &NodeId,
    port_name: &str,
    value: f64,
) -> bool {
    let Some(ports) = specs.get(node_id) else {
        return false;
    };
    let Some(port) = ports.iter().find(|p| p.id == port_name) else {
        return false;
    };
    value.is_finite()
        && port.min.is_none_or(|lo| value >= lo)
        && port.max.is_none_or(|hi| value <= hi)
}
