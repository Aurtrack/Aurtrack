use aurtrack_core::GroupId;
use aurtrack_doc::Project;
use aurtrack_graph::NodeGroup;
use serde_json::{Value, json};

use crate::args::{GroupDuplicateArgs, GroupSetGraphArgs};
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
