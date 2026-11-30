use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{GroupId, NodeId};
use aurtrack_doc::Project;
use aurtrack_graph::{
    Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PortDirection,
    PortRef, PortSpec, is_socket_compatible, node_types, resolve_node_ports,
};
use serde_json::{Value, json};

use crate::args::GroupWrapSelectionArgs;
use crate::error::CommandError;

use super::group::{
    existing_zone_ids, is_group_boundary, next_unique_group_id, next_unique_node_id,
    repeat_zone_nodes,
};
use super::{ensure_non_empty_name, parse_args};

/// 处理 `group.wrap_selection`：将选中的内部子图封装为独立节点组并以 `node.group` 替换。
pub(crate) fn handle_group_wrap_selection(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupWrapSelectionArgs = parse_args(raw)?;
    if args.node_ids.is_empty() {
        return Err(CommandError::InvalidArgs("node_ids 不能为空".to_owned()));
    }
    let new_group_id = resolve_wrap_group_id(project, args.new_group_id)?;
    let name = match args.name {
        Some(custom) => {
            ensure_non_empty_name(&custom, "节点组名称")?;
            custom
        },
        None => "新建节点组".to_owned(),
    };

    let Some(parent_group) = project.groups.get(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };
    let selected = validate_wrap_selection(parent_group, &args.node_ids)?;
    let wrapper_node_id = next_unique_node_id(&parent_group.graph.nodes, &mut BTreeSet::new());

    let (new_group, parent_connections) = build_wrapped_group_and_parent_wires(
        project,
        parent_group,
        &selected,
        &new_group_id,
        &name,
        &wrapper_node_id,
    )?;

    let wrapped_node_count = selected.len();
    if let Some(parent_mut) = project.groups.get_mut(&args.group_id) {
        for id in &selected {
            parent_mut.graph.nodes.remove(id);
        }
        let wrapper = Node::new(wrapper_node_id.clone(), node_types::NODE_GROUP)
            .with_group_ref(new_group_id.clone());
        parent_mut.graph.nodes.insert(wrapper.id.clone(), wrapper);
        parent_mut.graph.connections = parent_connections;
    }
    project.groups.insert(new_group_id.clone(), new_group);

    Ok(json!({
        "group_id": args.group_id,
        "new_group_id": new_group_id,
        "wrapper_node_id": wrapper_node_id,
        "name": name,
        "wrapped_node_count": wrapped_node_count,
    }))
}

fn resolve_wrap_group_id(
    project: &Project,
    explicit: Option<GroupId>,
) -> Result<GroupId, CommandError> {
    match explicit {
        Some(raw_id) => {
            let id = GroupId::new(raw_id.as_str())?;
            if project.groups.contains_key(&id) {
                return Err(CommandError::ValidationFailed(format!(
                    "目标节点组标识 `{id}` 已存在"
                )));
            }
            Ok(id)
        },
        None => Ok(next_unique_group_id(&project.groups)),
    }
}

fn validate_wrap_selection(
    parent: &NodeGroup,
    node_ids: &[NodeId],
) -> Result<BTreeSet<NodeId>, CommandError> {
    let mut selected = BTreeSet::new();
    for id in node_ids {
        let Some(node) = parent.graph.nodes.get(id) else {
            return Err(CommandError::NotFound(format!(
                "节点组 `{}` 中不存在节点 `{id}`",
                parent.id
            )));
        };
        if is_group_boundary(&node.type_id) {
            return Err(CommandError::ValidationFailed(format!(
                "不允许将组边界节点 `{id}`（{}）封装进子节点组",
                node.type_id
            )));
        }
        selected.insert(id.clone());
    }

    for zone_id in existing_zone_ids(&parent.graph) {
        let mates = repeat_zone_nodes(&parent.graph, &zone_id);
        let in_sel = mates.iter().filter(|mate| selected.contains(*mate)).count();
        if in_sel > 0 && in_sel < mates.len() {
            return Err(CommandError::ValidationFailed(format!(
                "重复区 `{zone_id}` 的入口与出口必须同时选中或同时不选中"
            )));
        }
    }
    Ok(selected)
}

fn build_wrapped_group_and_parent_wires(
    project: &Project,
    parent: &NodeGroup,
    selected: &BTreeSet<NodeId>,
    new_group_id: &GroupId,
    name: &str,
    wrapper_node_id: &NodeId,
) -> Result<(NodeGroup, Vec<Connection>), CommandError> {
    let grp_in_id = pick_boundary_node_id(selected, "grp_in")?;
    let grp_out_id = pick_boundary_node_id(selected, "grp_out")?;

    let mut new_graph = NodeGraph::new();
    new_graph.add_node(Node::new(grp_in_id.clone(), node_types::GROUP_INPUT))?;
    new_graph.add_node(Node::new(grp_out_id.clone(), node_types::GROUP_OUTPUT))?;
    for id in selected {
        if let Some(node) = parent.graph.nodes.get(id) {
            new_graph.add_node(node.clone())?;
        }
    }

    let mut parent_conns = Vec::new();
    let mut incoming = Vec::new();
    let mut outgoing = Vec::new();
    for conn in &parent.graph.connections {
        let from_in = selected.contains(&conn.from.node);
        let to_in = selected.contains(&conn.to.node);
        match (from_in, to_in) {
            (true, true) => new_graph.connections.push(conn.clone()),
            (false, true) => incoming.push(conn),
            (true, false) => outgoing.push(conn),
            (false, false) => parent_conns.push(conn.clone()),
        }
    }

    let new_inputs = wire_wrapped_inputs(
        project,
        parent,
        &incoming,
        &grp_in_id,
        wrapper_node_id,
        &mut new_graph.connections,
        &mut parent_conns,
    )?;
    let new_outputs = wire_wrapped_outputs(
        project,
        parent,
        &outgoing,
        &grp_out_id,
        wrapper_node_id,
        &mut new_graph.connections,
        &mut parent_conns,
    )?;

    let interface = NodeGroupInterface::new(new_inputs, new_outputs);
    let new_group = NodeGroup::new(new_group_id.clone(), name, false, interface, new_graph);
    Ok((new_group, parent_conns))
}

fn wire_wrapped_inputs(
    project: &Project,
    parent: &NodeGroup,
    incoming: &[&Connection],
    grp_in_id: &NodeId,
    wrapper_node_id: &NodeId,
    child_conns: &mut Vec<Connection>,
    parent_conns: &mut Vec<Connection>,
) -> Result<Vec<GroupSocket>, CommandError> {
    let mut sockets: Vec<GroupSocket> = Vec::new();
    let mut src_to_idx: BTreeMap<PortRef, usize> = BTreeMap::new();
    let mut src_order: Vec<PortRef> = Vec::new();
    let mut active_flags: Vec<bool> = Vec::new();
    let mut used_ids: BTreeSet<String> = BTreeSet::new();

    for conn in incoming {
        let src_spec = resolve_single_port(project, parent, &conn.from, PortDirection::Output)?;
        let dst_spec = resolve_single_port(project, parent, &conn.to, PortDirection::Input)?;

        let sock_id = if let Some(&idx) = src_to_idx.get(&conn.from) {
            if !is_socket_compatible(sockets[idx].socket_type, dst_spec.socket_type) {
                sockets[idx].socket_type = src_spec.socket_type;
            }
            active_flags[idx] |= !conn.muted;
            sockets[idx].id.clone()
        } else {
            let sock_id = next_unique_socket_id(&mut used_ids, &dst_spec.id);
            let sock = socket_from_port_spec(&sock_id, &dst_spec);
            let idx = sockets.len();
            sockets.push(sock);
            src_to_idx.insert(conn.from.clone(), idx);
            src_order.push(conn.from.clone());
            active_flags.push(!conn.muted);
            sock_id
        };

        child_conns.push(
            Connection::new(PortRef::new(grp_in_id.clone(), sock_id), conn.to.clone())
                .with_muted(conn.muted),
        );
    }

    for (idx, src_ref) in src_order.into_iter().enumerate() {
        parent_conns.push(
            Connection::new(
                src_ref,
                PortRef::new(wrapper_node_id.clone(), sockets[idx].id.clone()),
            )
            .with_muted(!active_flags[idx]),
        );
    }
    Ok(sockets)
}

fn wire_wrapped_outputs(
    project: &Project,
    parent: &NodeGroup,
    outgoing: &[&Connection],
    grp_out_id: &NodeId,
    wrapper_node_id: &NodeId,
    child_conns: &mut Vec<Connection>,
    parent_conns: &mut Vec<Connection>,
) -> Result<Vec<GroupSocket>, CommandError> {
    let mut sockets: Vec<GroupSocket> = Vec::new();
    let mut src_to_idx: BTreeMap<PortRef, usize> = BTreeMap::new();
    let mut src_order: Vec<PortRef> = Vec::new();
    let mut active_flags: Vec<bool> = Vec::new();
    let mut used_ids: BTreeSet<String> = BTreeSet::new();

    for conn in outgoing {
        let src_spec = resolve_single_port(project, parent, &conn.from, PortDirection::Output)?;
        let sock_id = if let Some(&idx) = src_to_idx.get(&conn.from) {
            active_flags[idx] |= !conn.muted;
            sockets[idx].id.clone()
        } else {
            let sock_id = next_unique_socket_id(&mut used_ids, &src_spec.id);
            let sock = socket_from_port_spec(&sock_id, &src_spec);
            let idx = sockets.len();
            sockets.push(sock);
            src_to_idx.insert(conn.from.clone(), idx);
            src_order.push(conn.from.clone());
            active_flags.push(!conn.muted);
            sock_id
        };

        parent_conns.push(
            Connection::new(
                PortRef::new(wrapper_node_id.clone(), sock_id),
                conn.to.clone(),
            )
            .with_muted(conn.muted),
        );
    }

    for (idx, src_ref) in src_order.into_iter().enumerate() {
        child_conns.push(
            Connection::new(
                src_ref,
                PortRef::new(grp_out_id.clone(), sockets[idx].id.clone()),
            )
            .with_muted(!active_flags[idx]),
        );
    }
    Ok(sockets)
}

fn resolve_single_port(
    project: &Project,
    group: &NodeGroup,
    port_ref: &PortRef,
    direction: PortDirection,
) -> Result<PortSpec, CommandError> {
    let Some(node) = group.graph.nodes.get(&port_ref.node) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 中不存在节点 `{}`",
            group.id, port_ref.node
        )));
    };
    let ports = resolve_node_ports(node, direction, Some(&group.interface), &project.groups)?;
    ports
        .into_iter()
        .find(|spec| spec.id == port_ref.port)
        .ok_or_else(|| {
            CommandError::ValidationFailed(format!(
                "节点 `{}` 缺少端口 `{}`",
                port_ref.node, port_ref.port
            ))
        })
}

fn socket_from_port_spec(id: &str, spec: &PortSpec) -> GroupSocket {
    let mut sock = GroupSocket::new(id, spec.name.clone(), spec.socket_type);
    sock.default_value = spec.default_value;
    sock.min = spec.min;
    sock.max = spec.max;
    sock.unit = spec.unit;
    sock
}

fn next_unique_socket_id(used: &mut BTreeSet<String>, base: &str) -> String {
    let candidate = if base.trim().is_empty() { "port" } else { base };
    if used.insert(candidate.to_owned()) {
        return candidate.to_owned();
    }
    let mut seq = 2_u32;
    loop {
        let next = format!("{candidate}_{seq}");
        if used.insert(next.clone()) {
            return next;
        }
        seq = seq.saturating_add(1);
    }
}

fn pick_boundary_node_id(
    selected: &BTreeSet<NodeId>,
    preferred: &str,
) -> Result<NodeId, CommandError> {
    let direct = NodeId::new(preferred)?;
    if !selected.contains(&direct) {
        return Ok(direct);
    }
    let mut seq = 1_u32;
    loop {
        let candidate = NodeId::new(format!("{preferred}_{seq}"))?;
        if !selected.contains(&candidate) {
            return Ok(candidate);
        }
        seq = seq.saturating_add(1);
    }
}
