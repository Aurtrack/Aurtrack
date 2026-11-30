use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{AssetId, GroupId, NodeId};
use aurtrack_doc::Project;
use aurtrack_graph::{
    Connection, MAX_REPEAT_ITERATIONS, Node, PortRef, RepeatCarrySlot, RepeatZoneSpec, SocketType,
    find_node_type, node_types,
};
use serde_json::{Value, json};

use crate::args::{
    GroupAddNodeArgs, GroupAddRepeatZoneArgs, GroupDuplicateNodesArgs, GroupRemoveNodesArgs,
};
use crate::error::CommandError;

use super::group::{
    existing_zone_ids, is_group_boundary, is_repeat_node, next_unique_node_id, next_unique_zone_id,
    repeat_zone_nodes,
};
use super::parse_args;

const DEFAULT_REPEAT_ITERATIONS: u32 = 4;

/// 处理 `group.add_node`：向节点组内部添加单个节点并校验类型与引用约束。
pub(crate) fn handle_group_add_node(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupAddNodeArgs = parse_args(raw)?;
    if !project.groups.contains_key(&args.group_id) {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    }
    validate_addable_node_type(&args.type_id)?;

    let validated_group_ref = validate_node_group_ref(project, &args.type_id, args.group_ref)?;
    let validated_asset_ref = match args.asset_ref {
        Some(asset_id) => Some(AssetId::new(asset_id.as_str())?),
        None => None,
    };

    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };
    let node_id = match args.node_id {
        Some(explicit) => {
            let id = NodeId::new(explicit.as_str())?;
            if group.graph.nodes.contains_key(&id) {
                return Err(CommandError::ValidationFailed(format!(
                    "节点组 `{}` 中已存在节点 `{id}`",
                    args.group_id
                )));
            }
            id
        },
        None => next_unique_node_id(&group.graph.nodes, &mut BTreeSet::new()),
    };

    let mut node = Node::new(node_id.clone(), args.type_id.clone());
    if let Some(ref_id) = validated_group_ref {
        node = node.with_group_ref(ref_id);
    }
    if let Some(asset_id) = validated_asset_ref {
        node = node.with_asset_ref(asset_id);
    }
    for (key, value) in args.params {
        node = node.with_param(key, value);
    }
    group.graph.add_node(node)?;

    Ok(json!({
        "group_id": args.group_id,
        "node_id": node_id,
        "type_id": args.type_id,
    }))
}

/// 处理 `group.add_repeat_zone`：原子成对插入重复区入口与出口节点。
pub(crate) fn handle_group_add_repeat_zone(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupAddRepeatZoneArgs = parse_args(raw)?;
    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };

    let iterations = args.iterations.unwrap_or(DEFAULT_REPEAT_ITERATIONS);
    if !(1..=MAX_REPEAT_ITERATIONS).contains(&iterations) {
        return Err(CommandError::ValidationFailed(format!(
            "重复区迭代次数 {iterations} 超出允许范围 [1, {MAX_REPEAT_ITERATIONS}]"
        )));
    }

    let mut used_zones = existing_zone_ids(&group.graph);
    let zone_id = match args.zone_id {
        Some(explicit) => {
            if explicit.trim().is_empty() {
                return Err(CommandError::ValidationFailed(
                    "重复区 zone_id 不能为空白字符串".to_owned(),
                ));
            }
            if used_zones.contains(&explicit) {
                return Err(CommandError::ValidationFailed(format!(
                    "节点组 `{}` 中已存在重复区 `{explicit}`",
                    args.group_id
                )));
            }
            explicit
        },
        None => next_unique_zone_id(&mut used_zones, "zone"),
    };

    let carry_slots = args.carry_slots.unwrap_or_else(|| {
        vec![RepeatCarrySlot::new(
            "accum",
            "累加信号",
            SocketType::AudioStereo,
        )]
    });
    let spec = RepeatZoneSpec::new(zone_id.clone(), iterations, carry_slots);

    let mut reserved = BTreeSet::new();
    let input_node_id = next_unique_node_id(&group.graph.nodes, &mut reserved);
    let output_node_id = next_unique_node_id(&group.graph.nodes, &mut reserved);

    let in_node = Node::new(input_node_id.clone(), node_types::ZONE_REPEAT_INPUT)
        .with_repeat_zone(spec.clone());
    let out_node =
        Node::new(output_node_id.clone(), node_types::ZONE_REPEAT_OUTPUT).with_repeat_zone(spec);
    group.graph.add_node(in_node)?;
    group.graph.add_node(out_node)?;

    Ok(json!({
        "group_id": args.group_id,
        "zone_id": zone_id,
        "input_node_id": input_node_id,
        "output_node_id": output_node_id,
        "iterations": iterations,
    }))
}

/// 处理 `group.remove_nodes`：移除一个或多个节点，重复区自动成对级联移除。
pub(crate) fn handle_group_remove_nodes(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupRemoveNodesArgs = parse_args(raw)?;
    if args.node_ids.is_empty() {
        return Err(CommandError::InvalidArgs("node_ids 不能为空".to_owned()));
    }
    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };

    let mut to_remove = BTreeSet::new();
    let mut cascade_zones = BTreeSet::new();
    for id in &args.node_ids {
        let Some(node) = group.graph.nodes.get(id) else {
            return Err(CommandError::NotFound(format!(
                "节点组 `{}` 中不存在节点 `{id}`",
                args.group_id
            )));
        };
        to_remove.insert(id.clone());
        if is_repeat_node(&node.type_id)
            && let Some(spec) = &node.repeat_zone
        {
            cascade_zones.insert(spec.zone_id.clone());
        }
    }

    for zone_id in &cascade_zones {
        for mate_id in repeat_zone_nodes(&group.graph, zone_id) {
            to_remove.insert(mate_id);
        }
    }

    let remaining_outputs = group
        .graph
        .nodes
        .iter()
        .filter(|(id, node)| node.type_id == node_types::GROUP_OUTPUT && !to_remove.contains(*id))
        .count();
    if remaining_outputs == 0 {
        return Err(CommandError::ValidationFailed(
            "不能删除节点组内最后一个 group.output 输出节点".to_owned(),
        ));
    }

    for id in &to_remove {
        group.graph.nodes.remove(id);
    }
    let before = group.graph.connections.len();
    group
        .graph
        .connections
        .retain(|conn| !to_remove.contains(&conn.from.node) && !to_remove.contains(&conn.to.node));
    let removed_connection_count = before - group.graph.connections.len();

    Ok(json!({
        "group_id": args.group_id,
        "removed_node_ids": to_remove.into_iter().collect::<Vec<_>>(),
        "removed_connection_count": removed_connection_count,
    }))
}

/// 处理 `group.duplicate_nodes`：克隆选中的非边界节点及其内部连线。
pub(crate) fn handle_group_duplicate_nodes(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupDuplicateNodesArgs = parse_args(raw)?;
    if args.node_ids.is_empty() {
        return Err(CommandError::InvalidArgs("node_ids 不能为空".to_owned()));
    }
    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };

    let mut cloneable = BTreeSet::new();
    for id in &args.node_ids {
        let Some(node) = group.graph.nodes.get(id) else {
            return Err(CommandError::NotFound(format!(
                "节点组 `{}` 中不存在节点 `{id}`",
                args.group_id
            )));
        };
        if !is_group_boundary(&node.type_id) {
            cloneable.insert(id.clone());
        }
    }
    if cloneable.is_empty() {
        return Err(CommandError::ValidationFailed(
            "所选节点均为组边界节点（group.input / group.output），没有可复制的内部节点".to_owned(),
        ));
    }

    let zone_id_map = validate_and_remap_cloned_zones(&group.graph, &cloneable)?;

    let mut reserved = BTreeSet::new();
    let mut node_id_map = BTreeMap::new();
    let mut new_node_ids = Vec::with_capacity(cloneable.len());
    let mut cloned_nodes = Vec::with_capacity(cloneable.len());

    for old_id in &cloneable {
        let Some(orig) = group.graph.nodes.get(old_id) else {
            continue;
        };
        let new_id = next_unique_node_id(&group.graph.nodes, &mut reserved);
        let mut cloned = orig.clone();
        cloned.id = new_id.clone();
        if let Some(ref mut spec) = cloned.repeat_zone
            && let Some(fresh_zone) = zone_id_map.get(&spec.zone_id)
        {
            spec.zone_id = fresh_zone.clone();
        }
        node_id_map.insert(old_id.clone(), new_id.clone());
        new_node_ids.push(new_id);
        cloned_nodes.push(cloned);
    }

    for node in cloned_nodes {
        group.graph.nodes.insert(node.id.clone(), node);
    }

    let mut new_conns = Vec::new();
    for conn in &group.graph.connections {
        if let (Some(new_from), Some(new_to)) = (
            node_id_map.get(&conn.from.node),
            node_id_map.get(&conn.to.node),
        ) {
            let cloned_conn = Connection::new(
                PortRef::new(new_from.clone(), conn.from.port.clone()),
                PortRef::new(new_to.clone(), conn.to.port.clone()),
            )
            .with_muted(conn.muted);
            new_conns.push(cloned_conn);
        }
    }
    let duplicated_connection_count = new_conns.len();
    group.graph.connections.extend(new_conns);

    Ok(json!({
        "group_id": args.group_id,
        "node_id_map": node_id_map,
        "new_node_ids": new_node_ids,
        "duplicated_connection_count": duplicated_connection_count,
    }))
}

fn validate_addable_node_type(type_id: &str) -> Result<(), CommandError> {
    if find_node_type(type_id).is_none() {
        return Err(CommandError::ValidationFailed(format!(
            "未知节点类型 `{type_id}`"
        )));
    }
    if is_repeat_node(type_id) {
        return Err(CommandError::ValidationFailed(format!(
            "禁止单独添加重复区节点 `{type_id}`，请使用 group.add_repeat_zone 成对创建"
        )));
    }
    if matches!(type_id, node_types::AUDIO_INPUT | node_types::AUDIO_OUTPUT) {
        return Err(CommandError::ValidationFailed(format!(
            "节点组内部不允许添加顶层音频端点节点 `{type_id}`"
        )));
    }
    Ok(())
}

fn validate_node_group_ref(
    project: &Project,
    type_id: &str,
    group_ref: Option<GroupId>,
) -> Result<Option<GroupId>, CommandError> {
    if type_id == node_types::NODE_GROUP {
        let Some(explicit) = group_ref else {
            return Err(CommandError::InvalidArgs(
                "添加 node.group 节点时必须提供 group_ref".to_owned(),
            ));
        };
        let ref_id = GroupId::new(explicit.as_str())?;
        if !project.groups.contains_key(&ref_id) {
            return Err(CommandError::NotFound(format!(
                "引用的子节点组 `{ref_id}` 不存在"
            )));
        }
        return Ok(Some(ref_id));
    }
    if group_ref.is_some() {
        return Err(CommandError::ValidationFailed(format!(
            "仅 node.group 节点允许设置 group_ref，节点类型 `{type_id}` 不支持"
        )));
    }
    Ok(None)
}

fn validate_and_remap_cloned_zones(
    graph: &aurtrack_graph::NodeGraph,
    cloneable: &BTreeSet<NodeId>,
) -> Result<BTreeMap<String, String>, CommandError> {
    let mut selected_zones = BTreeSet::new();
    for id in cloneable {
        if let Some(node) = graph.nodes.get(id)
            && is_repeat_node(&node.type_id)
            && let Some(spec) = &node.repeat_zone
        {
            selected_zones.insert(spec.zone_id.clone());
        }
    }

    let mut used_zones = existing_zone_ids(graph);
    let mut zone_id_map = BTreeMap::new();
    for zone_id in selected_zones {
        let pair_nodes = repeat_zone_nodes(graph, &zone_id);
        let all_selected = pair_nodes.iter().all(|mate| cloneable.contains(mate));
        if !all_selected || pair_nodes.len() < 2 {
            return Err(CommandError::ValidationFailed(format!(
                "重复区 `{zone_id}` 必须同时选中入口与出口节点才能复制"
            )));
        }
        let fresh_id = next_unique_zone_id(&mut used_zones, &zone_id);
        zone_id_map.insert(zone_id, fresh_id);
    }
    Ok(zone_id_map)
}
