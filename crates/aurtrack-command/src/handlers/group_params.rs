use std::collections::BTreeSet;

use aurtrack_core::{AssetId, GroupId, NodeId};
use aurtrack_doc::Project;
use aurtrack_graph::{NodeGroup, REPEAT_ITERATION_PORT, RepeatZoneSpec, node_types};
use serde_json::{Value, json};

use crate::args::{GroupSetNodeBypassArgs, GroupSetNodeParamArgs};
use crate::error::CommandError;

use super::group::{is_group_boundary, is_repeat_node, repeat_zone_nodes};
use super::parse_args;

/// 处理 `group.set_node_param`：更新节点参数、素材引用、重复区规格或子节点组引用。
pub(crate) fn handle_group_set_node_param(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupSetNodeParamArgs = parse_args(raw)?;
    validate_set_node_param_args(project, &args)?;

    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };
    let Some(node_type) = group
        .graph
        .nodes
        .get(&args.node_id)
        .map(|node| node.type_id.clone())
    else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 中不存在节点 `{}`",
            args.group_id, args.node_id
        )));
    };

    if let Some(ref_id) = args.group_ref {
        if node_type != node_types::NODE_GROUP {
            return Err(CommandError::ValidationFailed(format!(
                "仅 node.group 节点允许设置 group_ref，节点 `{}` 类型为 `{node_type}`",
                args.node_id
            )));
        }
        if let Some(node) = group.graph.nodes.get_mut(&args.node_id) {
            node.group_ref = Some(ref_id);
        }
    }

    if let Some(new_spec) = args.repeat_zone {
        apply_repeat_zone_update(group, &args.node_id, &new_spec)?;
    }

    if let Some(node) = group.graph.nodes.get_mut(&args.node_id) {
        if let Some(param_key) = args.param {
            match args.value {
                Some(val) => {
                    node.params.insert(param_key, val);
                },
                None => {
                    node.params.remove(&param_key);
                },
            }
        }
        if args.clear_asset_ref {
            node.asset_ref = None;
        } else if let Some(asset_id) = args.asset_ref {
            node.asset_ref = Some(AssetId::new(asset_id.as_str())?);
        }
    }

    Ok(json!({
        "group_id": args.group_id,
        "node_id": args.node_id,
    }))
}

/// 处理 `group.set_node_bypass`：切换节点组内非边界节点的旁通状态。
pub(crate) fn handle_group_set_node_bypass(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: GroupSetNodeBypassArgs = parse_args(raw)?;
    let Some(group) = project.groups.get_mut(&args.group_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 不存在",
            args.group_id
        )));
    };
    let Some(node) = group.graph.nodes.get_mut(&args.node_id) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 中不存在节点 `{}`",
            args.group_id, args.node_id
        )));
    };
    if is_group_boundary(&node.type_id) {
        return Err(CommandError::ValidationFailed(format!(
            "不允许旁通组边界节点 `{}`（{}）",
            args.node_id, node.type_id
        )));
    }
    node.bypassed = args.bypassed;

    Ok(json!({
        "group_id": args.group_id,
        "node_id": args.node_id,
        "bypassed": args.bypassed,
    }))
}

fn validate_set_node_param_args(
    project: &Project,
    args: &GroupSetNodeParamArgs,
) -> Result<(), CommandError> {
    if args.param.is_none() && args.value.is_some() {
        return Err(CommandError::InvalidArgs(
            "提供 value 时必须同时指定 param".to_owned(),
        ));
    }
    if args.clear_asset_ref && args.asset_ref.is_some() {
        return Err(CommandError::InvalidArgs(
            "不能同时指定 asset_ref 与 clear_asset_ref = true".to_owned(),
        ));
    }
    if args.param.is_none()
        && args.asset_ref.is_none()
        && !args.clear_asset_ref
        && args.repeat_zone.is_none()
        && args.group_ref.is_none()
    {
        return Err(CommandError::InvalidArgs(
            "至少需要指定一项更新内容（param、asset_ref、clear_asset_ref、repeat_zone 或 group_ref）"
                .to_owned(),
        ));
    }
    if let Some(val) = args.value
        && !val.is_finite()
    {
        return Err(CommandError::ValidationFailed(format!(
            "节点 `{}` 的参数数值不是有限数：{val}",
            args.node_id
        )));
    }
    if let Some(ref ref_id) = args.group_ref {
        let validated = GroupId::new(ref_id.as_str())?;
        if !project.groups.contains_key(&validated) {
            return Err(CommandError::NotFound(format!(
                "引用的子节点组 `{validated}` 不存在"
            )));
        }
    }
    Ok(())
}

fn apply_repeat_zone_update(
    group: &mut NodeGroup,
    target_node_id: &NodeId,
    new_spec: &RepeatZoneSpec,
) -> Result<(), CommandError> {
    let Some(target) = group.graph.nodes.get(target_node_id) else {
        return Err(CommandError::NotFound(format!(
            "节点 `{target_node_id}` 不存在"
        )));
    };
    if !is_repeat_node(&target.type_id) {
        return Err(CommandError::ValidationFailed(format!(
            "仅重复区节点允许更新 repeat_zone 配置，节点 `{target_node_id}` 类型为 `{}`",
            target.type_id
        )));
    }
    let old_zone_id = target
        .repeat_zone
        .as_ref()
        .map(|spec| spec.zone_id.clone())
        .unwrap_or_default();

    let pair_ids: BTreeSet<NodeId> = repeat_zone_nodes(&group.graph, &old_zone_id)
        .into_iter()
        .chain(std::iter::once(target_node_id.clone()))
        .collect();

    if new_spec.zone_id != old_zone_id {
        let collides = group.graph.nodes.iter().any(|(id, node)| {
            !pair_ids.contains(id)
                && is_repeat_node(&node.type_id)
                && node
                    .repeat_zone
                    .as_ref()
                    .is_some_and(|spec| spec.zone_id == new_spec.zone_id)
        });
        if collides {
            return Err(CommandError::ValidationFailed(format!(
                "重复区标识 `{}` 已被同一节点组内的其他重复区占用",
                new_spec.zone_id
            )));
        }
    }

    let valid_slots: BTreeSet<String> = new_spec
        .carry_slots
        .iter()
        .map(|slot| slot.id.clone())
        .collect();

    let mut repeat_input_ids = BTreeSet::new();
    for id in &pair_ids {
        if let Some(node) = group.graph.nodes.get_mut(id) {
            if node.type_id == node_types::ZONE_REPEAT_INPUT {
                repeat_input_ids.insert(id.clone());
            }
            node.repeat_zone = Some(new_spec.clone());
            node.params.retain(|key, _| valid_slots.contains(key));
        }
    }

    group.graph.connections.retain(|conn| {
        let from_ok = if pair_ids.contains(&conn.from.node) {
            valid_slots.contains(&conn.from.port)
                || (repeat_input_ids.contains(&conn.from.node)
                    && conn.from.port == REPEAT_ITERATION_PORT)
        } else {
            true
        };
        let to_ok = if pair_ids.contains(&conn.to.node) {
            valid_slots.contains(&conn.to.port)
        } else {
            true
        };
        from_ok && to_ok
    });
    Ok(())
}
