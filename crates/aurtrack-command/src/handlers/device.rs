use aurtrack_core::{BusId, GroupId, NodeId, TrackId};
use aurtrack_doc::{DeviceSlot, MASTER_BUS_ID, Project};
use aurtrack_graph::{NodeGroup, SocketType, builtin_groups};
use serde_json::{Value, json};

use crate::args::{
    DeviceAddClapArgs, DeviceAddGroupArgs, DeviceRemoveArgs, DeviceSetBypassArgs,
    DeviceSetParamArgs, DeviceSetPolyphonyArgs,
};
use crate::error::CommandError;

use super::automation::prune_automation_for_device;
use super::{ensure_non_empty_name, ensure_track_not_frozen, parse_args};

/// 处理 `device.add_group`：在指定轨道或总线挂载透明节点组设备槽。
pub(crate) fn handle_device_add_group(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceAddGroupArgs = parse_args(raw)?;
    let group_id = GroupId::new(args.group_id.as_str())?;
    // 若加载的是旧版本工程且缺少新增内置透明预设，先校验目标轨/总线再按需补齐内置定义。
    let builtin_fallback = if project.groups.contains_key(&group_id) {
        None
    } else {
        builtin_groups().remove(&group_id)
    };
    let Some(group_ref) = project.groups.get(&group_id).or(builtin_fallback.as_ref()) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{group_id}` 不存在"
        )));
    };
    for key in args.params.keys() {
        validate_group_param_key(group_ref, key)?;
    }

    let device_id = match args.id {
        Some(explicit) => NodeId::new(explicit.as_str())?,
        None => NodeId::generate(),
    };

    let mut slot =
        DeviceSlot::node_group(device_id.clone(), group_id.clone()).with_bypassed(args.bypassed);
    if let Some(polyphony) = args.polyphony {
        slot = slot.with_polyphony(polyphony);
    }
    if let Some(asset_id) = args.asset_ref {
        slot = slot.with_asset_ref(asset_id);
    }
    for (key, value) in args.params {
        slot = slot.with_node_param(key, value);
    }

    let chain = resolve_device_chain_mut(project, args.track_id.as_ref(), args.bus_id.as_ref())?;
    let inserted_index = insert_device(chain, slot, args.index)?;
    if let Some(builtin) = builtin_fallback {
        project.groups.insert(group_id.clone(), builtin);
    }

    Ok(json!({
        "device_id": device_id,
        "group_id": group_id,
        "index": inserted_index,
    }))
}

/// 处理 `device.add_clap`：在指定轨道或总线挂载第三方 CLAP 插件设备槽。
pub(crate) fn handle_device_add_clap(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceAddClapArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.name, "插件名称")?;

    let device_id = match args.id {
        Some(explicit) => NodeId::new(explicit.as_str())?,
        None => NodeId::generate(),
    };

    let mut slot = DeviceSlot::clap_plugin(
        device_id.clone(),
        args.plugin_id,
        args.plugin_path,
        args.name,
    )
    .with_bypassed(args.bypassed);
    if let Some(state) = args.state_base64 {
        slot = slot.with_state_base64(state);
    }
    for (param_id, value) in args.params {
        slot = slot.with_clap_param(param_id, value);
    }

    let chain = resolve_device_chain_mut(project, args.track_id.as_ref(), args.bus_id.as_ref())?;
    let inserted_index = insert_device(chain, slot, args.index)?;

    Ok(json!({
        "device_id": device_id,
        "index": inserted_index,
    }))
}

/// 处理 `device.remove`：按全局唯一设备 ID 移除设备槽。
pub(crate) fn handle_device_remove(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceRemoveArgs = parse_args(raw)?;
    for track in &mut project.tracks {
        if let Some(pos) = track
            .devices
            .iter()
            .position(|slot| *slot.id() == args.device_id)
        {
            ensure_track_not_frozen(track)?;
            track.devices.remove(pos);
            prune_automation_for_device(&mut project.automation, &args.device_id);
            return Ok(json!({
                "device_id": args.device_id,
                "owner_kind": "track",
                "owner_id": track.id,
                "deleted": true,
            }));
        }
    }
    for bus in &mut project.buses {
        if let Some(pos) = bus
            .devices
            .iter()
            .position(|slot| *slot.id() == args.device_id)
        {
            bus.devices.remove(pos);
            prune_automation_for_device(&mut project.automation, &args.device_id);
            return Ok(json!({
                "device_id": args.device_id,
                "owner_kind": "bus",
                "owner_id": bus.id,
                "deleted": true,
            }));
        }
    }
    if let Some(pos) = project
        .master_devices
        .iter()
        .position(|slot| *slot.id() == args.device_id)
    {
        project.master_devices.remove(pos);
        prune_automation_for_device(&mut project.automation, &args.device_id);
        return Ok(json!({
            "device_id": args.device_id,
            "owner_kind": "master",
            "owner_id": MASTER_BUS_ID,
            "deleted": true,
        }));
    }
    Err(CommandError::NotFound(format!(
        "设备槽 `{}` 不存在",
        args.device_id
    )))
}

/// 处理 `device.set_param`：更新透明节点组或 CLAP 插件设备槽的参数覆盖值。
pub(crate) fn handle_device_set_param(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceSetParamArgs = parse_args(raw)?;
    if !args.value.is_finite() {
        return Err(CommandError::ValidationFailed(format!(
            "设备 `{}` 的参数 `{}` 数值不是有限数：{}",
            args.device_id, args.param, args.value
        )));
    }

    ensure_device_track_not_frozen(project, &args.device_id)?;
    // 先以只读方式识别目标设备所属节点组并校验参数键，避免与后续可变借用冲突。
    let group_id_for_check = match find_device(project, &args.device_id) {
        Some(DeviceSlot::NodeGroup { group_id, .. }) => Some(group_id.clone()),
        Some(DeviceSlot::ClapPlugin { .. }) => None,
        Some(_) => {
            return Err(CommandError::InternalError(
                "遇到未支持的设备槽变体".to_owned(),
            ));
        },
        None => {
            return Err(CommandError::NotFound(format!(
                "设备槽 `{}` 不存在",
                args.device_id
            )));
        },
    };

    if let Some(group_id) = group_id_for_check {
        let Some(group) = project.groups.get(&group_id) else {
            return Err(CommandError::NotFound(format!(
                "节点组 `{group_id}` 不存在"
            )));
        };
        validate_group_param_key(group, &args.param)?;
    }

    let Some(slot) = find_device_mut(project, &args.device_id) else {
        return Err(CommandError::NotFound(format!(
            "设备槽 `{}` 不存在",
            args.device_id
        )));
    };

    match slot {
        DeviceSlot::NodeGroup { params, .. } => {
            params.insert(args.param.clone(), args.value);
        },
        DeviceSlot::ClapPlugin { params, .. } => {
            let param_id: u32 = args.param.parse().map_err(|_| {
                CommandError::InvalidArgs(format!(
                    "CLAP 插件设备的 param 须为非负整数 ID 字符串，实际收到 `{}`",
                    args.param
                ))
            })?;
            params.insert(param_id, args.value);
        },
        _ => {
            return Err(CommandError::InternalError(
                "遇到未支持的设备槽变体".to_owned(),
            ));
        },
    }

    Ok(json!({
        "device_id": args.device_id,
        "param": args.param,
        "value": args.value,
    }))
}

/// 处理 `device.set_bypass`：切换设备槽旁通状态。
pub(crate) fn handle_device_set_bypass(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceSetBypassArgs = parse_args(raw)?;
    ensure_device_track_not_frozen(project, &args.device_id)?;
    let Some(slot) = find_device_mut(project, &args.device_id) else {
        return Err(CommandError::NotFound(format!(
            "设备槽 `{}` 不存在",
            args.device_id
        )));
    };
    match slot {
        DeviceSlot::NodeGroup { bypassed, .. } | DeviceSlot::ClapPlugin { bypassed, .. } => {
            *bypassed = args.bypassed;
        },
        _ => {
            return Err(CommandError::InternalError(
                "遇到未支持的设备槽变体".to_owned(),
            ));
        },
    }

    Ok(json!({
        "device_id": args.device_id,
        "bypassed": args.bypassed,
    }))
}

/// 处理 `device.set_polyphony`：调整透明节点组设备槽的最大复音数。
pub(crate) fn handle_device_set_polyphony(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: DeviceSetPolyphonyArgs = parse_args(raw)?;
    ensure_device_track_not_frozen(project, &args.device_id)?;
    let Some(slot) = find_device_mut(project, &args.device_id) else {
        return Err(CommandError::NotFound(format!(
            "设备槽 `{}` 不存在",
            args.device_id
        )));
    };
    match slot {
        DeviceSlot::NodeGroup { polyphony, .. } => {
            *polyphony = args.polyphony;
        },
        DeviceSlot::ClapPlugin { .. } => {
            return Err(CommandError::ValidationFailed(format!(
                "设备 `{}` 为 CLAP 插件，不支持通过文档命令设置节点组复音数",
                args.device_id
            )));
        },
        _ => {
            return Err(CommandError::InternalError(
                "遇到未支持的设备槽变体".to_owned(),
            ));
        },
    }

    Ok(json!({
        "device_id": args.device_id,
        "polyphony": args.polyphony,
    }))
}

fn resolve_device_chain_mut<'a>(
    project: &'a mut Project,
    track_id: Option<&TrackId>,
    bus_id: Option<&BusId>,
) -> Result<&'a mut Vec<DeviceSlot>, CommandError> {
    match (track_id, bus_id) {
        (Some(tid), None) => {
            let Some(track) = project.find_track_mut(tid) else {
                return Err(CommandError::NotFound(format!("轨道 `{tid}` 不存在")));
            };
            ensure_track_not_frozen(track)?;
            Ok(&mut track.devices)
        },
        (None, Some(bid)) if bid.as_str() == MASTER_BUS_ID => Ok(&mut project.master_devices),
        (None, Some(bid)) => project
            .find_bus_mut(bid)
            .map(|bus| &mut bus.devices)
            .ok_or_else(|| CommandError::NotFound(format!("总线 `{bid}` 不存在"))),
        (Some(_), Some(_)) => Err(CommandError::InvalidArgs(
            "不能同时指定 track_id 与 bus_id，请二选一".to_owned(),
        )),
        (None, None) => Err(CommandError::InvalidArgs(
            "必须指定 track_id 或 bus_id 作为设备挂载目标".to_owned(),
        )),
    }
}

fn insert_device(
    chain: &mut Vec<DeviceSlot>,
    slot: DeviceSlot,
    index: Option<usize>,
) -> Result<usize, CommandError> {
    match index {
        Some(pos) if pos > chain.len() => Err(CommandError::InvalidArgs(format!(
            "设备插入位置 index={pos} 超出当前设备链长度 {}",
            chain.len()
        ))),
        Some(pos) => {
            chain.insert(pos, slot);
            Ok(pos)
        },
        None => {
            let pos = chain.len();
            chain.push(slot);
            Ok(pos)
        },
    }
}

/// 若设备槽归属于某条轨道，校验该轨道未处于冻结状态。
pub(super) fn ensure_device_track_not_frozen(
    project: &Project,
    device_id: &NodeId,
) -> Result<(), CommandError> {
    if let Some(track) = project
        .tracks
        .iter()
        .find(|track| track.devices.iter().any(|slot| slot.id() == device_id))
    {
        ensure_track_not_frozen(track)?;
    }
    Ok(())
}

pub(super) fn find_device<'a>(project: &'a Project, device_id: &NodeId) -> Option<&'a DeviceSlot> {
    for track in &project.tracks {
        if let Some(slot) = track.devices.iter().find(|slot| slot.id() == device_id) {
            return Some(slot);
        }
    }
    for bus in &project.buses {
        if let Some(slot) = bus.devices.iter().find(|slot| slot.id() == device_id) {
            return Some(slot);
        }
    }
    project
        .master_devices
        .iter()
        .find(|slot| slot.id() == device_id)
}

pub(super) fn find_device_mut<'a>(
    project: &'a mut Project,
    device_id: &NodeId,
) -> Option<&'a mut DeviceSlot> {
    for track in &mut project.tracks {
        if let Some(slot) = track.devices.iter_mut().find(|slot| slot.id() == device_id) {
            return Some(slot);
        }
    }
    for bus in &mut project.buses {
        if let Some(slot) = bus.devices.iter_mut().find(|slot| slot.id() == device_id) {
            return Some(slot);
        }
    }
    project
        .master_devices
        .iter_mut()
        .find(|slot| slot.id() == device_id)
}

fn validate_group_param_key(group: &NodeGroup, param: &str) -> Result<(), CommandError> {
    let Some(socket) = group.interface.find_input(param) else {
        return Err(CommandError::NotFound(format!(
            "节点组 `{}` 未声明名为 `{param}` 的输入端口",
            group.id
        )));
    };
    if !matches!(socket.socket_type, SocketType::Control | SocketType::Int) {
        return Err(CommandError::ValidationFailed(format!(
            "节点组 `{}` 的端口 `{param}` 类型为 {}，不可作为标量参数设置",
            group.id, socket.socket_type
        )));
    }
    Ok(())
}
