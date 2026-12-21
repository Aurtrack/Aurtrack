use std::collections::BTreeSet;

use aurtrack_core::GroupId;
use aurtrack_doc::{DeviceSlot, MASTER_BUS_ID, Project};
use aurtrack_graph::{NodeGroup, SocketType};
use serde_json::{Value, json};

use crate::args::{DeviceRebindGroupArgs, DeviceReorderArgs, DeviceSetSidechainArgs};
use crate::error::CommandError;

use super::automation::prune_automation_for_device_params;
use super::device::{ensure_device_track_not_frozen, find_device, find_device_mut};
use super::group::next_unique_group_id;
use super::{ensure_non_empty_name, ensure_track_not_frozen, parse_args};

/// 处理 `device.rebind_group`：重新绑定节点组设备槽，或克隆当前节点组生成独立单用户副本。
pub(crate) fn handle_device_rebind_group(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceRebindGroupArgs = parse_args(raw)?;
    ensure_device_track_not_frozen(project, &args.node_id)?;
    let old_group_id = resolve_node_group_slot_id(project, &args.node_id)?;

    let (target_group_id, duplicated) = if args.make_single_user {
        let new_id =
            duplicate_single_user_group(project, &old_group_id, args.group_id, args.new_name)?;
        (new_id, true)
    } else {
        let target_id = resolve_existing_rebind_group(project, args.group_id)?;
        (target_id, false)
    };

    let valid_param_keys = (!duplicated)
        .then(|| collect_scalar_input_keys(project, &target_group_id))
        .flatten();

    let Some(slot) = find_device_mut(project, &args.node_id) else {
        return Err(CommandError::NotFound(format!(
            "设备槽 `{}` 不存在",
            args.node_id
        )));
    };
    if let DeviceSlot::NodeGroup {
        group_id, params, ..
    } = slot
    {
        *group_id = target_group_id.clone();
        if let Some(valid_keys) = &valid_param_keys {
            params.retain(|key, _| valid_keys.contains(key));
        }
    }
    if let Some(valid_keys) = &valid_param_keys {
        prune_automation_for_device_params(&mut project.automation, &args.node_id, valid_keys);
    }

    Ok(json!({
        "node_id": args.node_id,
        "old_group_id": old_group_id,
        "group_id": target_group_id,
        "duplicated": duplicated,
    }))
}

/// 处理 `device.reorder`：调整轨道或总线设备链中指定设备槽的排列顺序。
pub(crate) fn handle_device_reorder(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceReorderArgs = parse_args(raw)?;
    let chain = find_device_chain_by_target_mut(project, &args.target_id)?;
    let Some(old_index) = chain.iter().position(|slot| *slot.id() == args.node_id) else {
        return Err(CommandError::NotFound(format!(
            "目标 `{}` 的设备链中不存在设备槽 `{}`",
            args.target_id, args.node_id
        )));
    };
    if args.new_index >= chain.len() {
        return Err(CommandError::InvalidArgs(format!(
            "目标下标 new_index={} 超出设备链范围（当前长度 {}）",
            args.new_index,
            chain.len()
        )));
    }
    if old_index != args.new_index {
        let slot = chain.remove(old_index);
        chain.insert(args.new_index, slot);
    }

    Ok(json!({
        "target_id": args.target_id,
        "node_id": args.node_id,
        "old_index": old_index,
        "new_index": args.new_index,
    }))
}

/// 处理 `device.set_sidechain`：为轨道、自定义总线或主总线上的设备槽绑定或清除侧链输入源。
pub(crate) fn handle_device_set_sidechain(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceSetSidechainArgs = parse_args(raw)?;
    ensure_device_track_not_frozen(project, &args.device_id)?;
    let Some(slot) = find_device_mut(project, &args.device_id) else {
        return Err(CommandError::NotFound(format!(
            "设备槽 `{}` 不存在",
            args.device_id
        )));
    };
    let assigned = match slot {
        DeviceSlot::NodeGroup {
            sidechain_source, ..
        }
        | DeviceSlot::ClapPlugin {
            sidechain_source, ..
        } => {
            *sidechain_source = args.source;
            sidechain_source.as_ref()
        },
        _ => {
            return Err(CommandError::InternalError(
                "遇到未支持的设备槽变体".to_owned(),
            ));
        },
    };

    Ok(json!({
        "device_id": args.device_id,
        "sidechain_source": assigned,
    }))
}

fn resolve_node_group_slot_id(
    project: &Project,
    node_id: &aurtrack_core::NodeId,
) -> Result<GroupId, CommandError> {
    match find_device(project, node_id) {
        Some(DeviceSlot::NodeGroup { group_id, .. }) => Ok(group_id.clone()),
        Some(DeviceSlot::ClapPlugin { .. }) => Err(CommandError::ValidationFailed(format!(
            "设备 `{node_id}` 为 CLAP 插件，不支持重新绑定节点组"
        ))),
        Some(_) => Err(CommandError::InternalError(
            "遇到未支持的设备槽变体".to_owned(),
        )),
        None => Err(CommandError::NotFound(format!("设备槽 `{node_id}` 不存在"))),
    }
}

fn duplicate_single_user_group(
    project: &mut Project,
    old_group_id: &GroupId,
    explicit_id: Option<GroupId>,
    new_name: Option<String>,
) -> Result<GroupId, CommandError> {
    let Some(source) = project.groups.get(old_group_id).cloned() else {
        return Err(CommandError::NotFound(format!(
            "原节点组 `{old_group_id}` 不存在"
        )));
    };
    let new_id = match explicit_id {
        Some(explicit) => {
            let id = GroupId::new(explicit.as_str())?;
            if project.groups.contains_key(&id) {
                return Err(CommandError::ValidationFailed(format!(
                    "目标节点组标识 `{id}` 已存在"
                )));
            }
            id
        },
        None => next_unique_group_id(&project.groups),
    };
    let resolved_name = match new_name {
        Some(custom) => {
            ensure_non_empty_name(&custom, "节点组名称")?;
            custom
        },
        None => format!("{} (独立副本)", source.name),
    };
    let copy = NodeGroup::new(
        new_id.clone(),
        resolved_name,
        source.is_instrument,
        source.interface,
        source.graph,
    );
    project.groups.insert(new_id.clone(), copy);
    Ok(new_id)
}

fn resolve_existing_rebind_group(
    project: &Project,
    explicit_id: Option<GroupId>,
) -> Result<GroupId, CommandError> {
    let Some(explicit) = explicit_id else {
        return Err(CommandError::InvalidArgs(
            "make_single_user 为 false 时必须提供目标 group_id".to_owned(),
        ));
    };
    let target_id = GroupId::new(explicit.as_str())?;
    if !project.groups.contains_key(&target_id) {
        return Err(CommandError::NotFound(format!(
            "目标节点组 `{target_id}` 不存在"
        )));
    }
    Ok(target_id)
}

fn collect_scalar_input_keys(project: &Project, group_id: &GroupId) -> Option<BTreeSet<String>> {
    project.groups.get(group_id).map(|group| {
        group
            .interface
            .inputs
            .iter()
            .filter(|socket| matches!(socket.socket_type, SocketType::Control | SocketType::Int))
            .map(|socket| socket.id.clone())
            .collect()
    })
}

fn find_device_chain_by_target_mut<'a>(
    project: &'a mut Project,
    target_id: &str,
) -> Result<&'a mut Vec<DeviceSlot>, CommandError> {
    if target_id == MASTER_BUS_ID {
        return Ok(&mut project.master_devices);
    }
    if let Some(track) = project
        .tracks
        .iter_mut()
        .find(|track| track.id.as_str() == target_id)
    {
        ensure_track_not_frozen(track)?;
        return Ok(&mut track.devices);
    }
    if let Some(bus) = project
        .buses
        .iter_mut()
        .find(|bus| bus.id.as_str() == target_id)
    {
        return Ok(&mut bus.devices);
    }
    Err(CommandError::NotFound(format!(
        "轨道或混音总线 `{target_id}` 不存在"
    )))
}
