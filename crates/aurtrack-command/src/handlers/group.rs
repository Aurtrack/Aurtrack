use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{GroupId, NodeId};
use aurtrack_doc::Project;
use aurtrack_graph::{Node, NodeGraph, NodeGroup, builtin_groups, node_types};
use serde_json::{Value, json};

use crate::args::{GroupDuplicateArgs, GroupResetBuiltinArgs, GroupSetGraphArgs};
use crate::error::CommandError;

use super::{ensure_non_empty_name, parse_args};

/// 处理 `group.duplicate`：复制工程内已有节点组生成独立可编辑副本。
pub(crate) fn handle_group_duplicate(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupDuplicateArgs = parse_args(raw)?;
    let Some(source) = project.groups.get(&args.source_group_id).cloned() else {
        return Err(CommandError::NotFound(format!(
            "源节点组 `{}` 不存在",
            args.source_group_id
        )));
    };

    let new_id = match args.new_group_id {
        Some(explicit) => GroupId::new(explicit.as_str())?,
        None => GroupId::generate(),
    };
    if project.groups.contains_key(&new_id) {
        return Err(CommandError::ValidationFailed(format!(
            "目标节点组标识 `{new_id}` 已存在"
        )));
    }

    let new_name = match args.name {
        Some(custom) => {
            ensure_non_empty_name(&custom, "节点组名称")?;
            custom
        },
        None => format!("{} (副本)", source.name),
    };

    let duplicated = NodeGroup::new(
        new_id.clone(),
        new_name.clone(),
        source.is_instrument,
        source.interface,
        source.graph,
    );
    project.groups.insert(new_id.clone(), duplicated);

    Ok(json!({
        "source_group_id": args.source_group_id,
        "group_id": new_id,
        "name": new_name,
        "is_instrument": source.is_instrument,
    }))
}

/// 处理 `group.set_graph`：替换或新建节点组的内部节点图（由外层 `validate_project` 执行完整图校验）。
pub(crate) fn handle_group_set_graph(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupSetGraphArgs = parse_args(raw)?;
    let group_id = GroupId::new(args.group_id.as_str())?;

    let (created, name, node_count, conn_count) =
        if let Some(existing) = project.groups.get_mut(&group_id) {
            if let Some(name) = args.name {
                ensure_non_empty_name(&name, "节点组名称")?;
                existing.name = name;
            }
            if let Some(is_instrument) = args.is_instrument {
                existing.is_instrument = is_instrument;
            }
            if let Some(interface) = args.interface {
                existing.interface = interface;
            }
            existing.graph = args.graph;
            (
                false,
                existing.name.clone(),
                existing.graph.nodes.len(),
                existing.graph.connections.len(),
            )
        } else if args.create_if_missing {
            let Some(name) = args.name else {
                return Err(CommandError::InvalidArgs(
                    "新建节点组时必须提供 name 字段".to_owned(),
                ));
            };
            ensure_non_empty_name(&name, "节点组名称")?;
            let Some(interface) = args.interface else {
                return Err(CommandError::InvalidArgs(
                    "新建节点组时必须提供 interface 字段".to_owned(),
                ));
            };
            let group = NodeGroup::new(
                group_id.clone(),
                name.clone(),
                args.is_instrument.unwrap_or(false),
                interface,
                args.graph,
            );
            let nodes = group.graph.nodes.len();
            let conns = group.graph.connections.len();
            project.groups.insert(group_id.clone(), group);
            (true, name, nodes, conns)
        } else {
            return Err(CommandError::NotFound(format!(
                "节点组 `{group_id}` 不存在（如需新建请设置 create_if_missing = true）"
            )));
        };

    Ok(json!({
        "group_id": group_id,
        "name": name,
        "created": created,
        "node_count": node_count,
        "connection_count": conn_count,
    }))
}

/// 处理 `group.reset_builtin`：将内置预设节点组恢复为出厂默认定义。
pub(crate) fn handle_group_reset_builtin(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupResetBuiltinArgs = parse_args(raw)?;
    let mut builtins = builtin_groups();
    let Some(factory) = builtins.remove(&args.group_id) else {
        return Err(CommandError::ValidationFailed(format!(
            "仅内置预设节点组支持恢复默认，节点组 `{}` 不是内置预设",
            args.group_id
        )));
    };
    let name = factory.name.clone();
    let node_count = factory.graph.nodes.len();
    project.groups.insert(args.group_id.clone(), factory);

    Ok(json!({
        "group_id": args.group_id,
        "name": name,
        "node_count": node_count,
    }))
}

/// 判断节点类型是否为重复区端点节点（`zone.repeat.input` / `zone.repeat.output`）。
pub(super) fn is_repeat_node(type_id: &str) -> bool {
    matches!(
        type_id,
        node_types::ZONE_REPEAT_INPUT | node_types::ZONE_REPEAT_OUTPUT
    )
}

/// 判断节点类型是否为节点组边界节点（`group.input` / `group.output`）。
pub(super) fn is_group_boundary(type_id: &str) -> bool {
    matches!(type_id, node_types::GROUP_INPUT | node_types::GROUP_OUTPUT)
}

/// 生成在工程节点组库中全局唯一的新 `GroupId`。
pub(super) fn next_unique_group_id(groups: &BTreeMap<GroupId, NodeGroup>) -> GroupId {
    loop {
        let candidate = GroupId::generate();
        if !groups.contains_key(&candidate) {
            return candidate;
        }
    }
}

/// 生成不与当前节点图及临时保留集合冲突的新 `NodeId`。
pub(super) fn next_unique_node_id(
    nodes: &BTreeMap<NodeId, Node>,
    reserved: &mut BTreeSet<NodeId>,
) -> NodeId {
    loop {
        let candidate = NodeId::generate();
        if !nodes.contains_key(&candidate) && reserved.insert(candidate.clone()) {
            return candidate;
        }
    }
}

/// 收集节点图中全部已占用的重复区 `zone_id`。
pub(super) fn existing_zone_ids(graph: &NodeGraph) -> BTreeSet<String> {
    graph
        .nodes
        .values()
        .filter(|node| is_repeat_node(&node.type_id))
        .filter_map(|node| node.repeat_zone.as_ref().map(|spec| spec.zone_id.clone()))
        .collect()
}

/// 基于给定前缀生成一个不与 `used` 冲突的新重复区 `zone_id`（形如 `{prefix}_1`、`{prefix}_2`）。
pub(super) fn next_unique_zone_id(used: &mut BTreeSet<String>, prefix: &str) -> String {
    let base = if prefix.trim().is_empty() {
        "zone"
    } else {
        prefix
    };
    let mut seq = 1_u32;
    loop {
        let candidate = format!("{base}_{seq}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        seq = seq.saturating_add(1);
    }
}

/// 返回节点图中属于指定 `zone_id` 的全部重复区节点 ID。
pub(super) fn repeat_zone_nodes(graph: &NodeGraph, zone_id: &str) -> Vec<NodeId> {
    graph
        .nodes
        .iter()
        .filter(|(_, node)| {
            is_repeat_node(&node.type_id)
                && node
                    .repeat_zone
                    .as_ref()
                    .is_some_and(|spec| spec.zone_id == zone_id)
        })
        .map(|(id, _)| id.clone())
        .collect()
}
