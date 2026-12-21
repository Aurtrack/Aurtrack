use std::collections::BTreeSet;

use aurtrack_core::{AutomationLaneId, AutomationPointId, BusId, GroupId, NodeId, TrackId};
use aurtrack_doc::{AutomationLane, AutomationPoint, AutomationTarget, DeviceSlot, Project};
use aurtrack_graph::SocketType;
use serde_json::{Value, json};

use crate::args::{
    AutomationLaneCreateArgs, AutomationLaneDeleteArgs, AutomationLaneSetEnabledArgs,
    AutomationPointAddArgs, AutomationPointDeleteArgs, AutomationPointUpdateArgs,
};
use crate::error::CommandError;

use super::parse_args;

/// 处理 `automation.lane_create`：为指定参数目标创建自动化通道并可选写入初始控制点。
pub(crate) fn handle_automation_lane_create(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: AutomationLaneCreateArgs = parse_args(raw)?;
    let lane_id = match args.lane_id {
        Some(explicit) => AutomationLaneId::new(explicit.as_str())?,
        None => AutomationLaneId::generate(),
    };
    if project
        .automation
        .iter()
        .any(|lane| lane.target == args.target)
    {
        return Err(CommandError::ValidationFailed(format!(
            "参数目标 `{}` 已存在自动化通道",
            args.target
        )));
    }

    let mut points = Vec::with_capacity(args.points.len());
    for item in args.points {
        let point_id = resolve_point_id(item.id)?;
        points.push(AutomationPoint::new(point_id, item.tick, item.value).with_curve(item.curve));
    }

    let mut lane = AutomationLane::new(lane_id.clone(), args.target.clone())
        .with_enabled(args.enabled)
        .with_points(points);
    lane.sort_points();
    let point_count = lane.points.len();
    project.automation.push(lane);

    Ok(json!({
        "lane_id": lane_id,
        "target": args.target,
        "enabled": args.enabled,
        "point_count": point_count,
    }))
}

/// 处理 `automation.lane_delete`：按 ID 删除指定自动化通道及其全部控制点。
pub(crate) fn handle_automation_lane_delete(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: AutomationLaneDeleteArgs = parse_args(raw)?;
    let Some(pos) = project
        .automation
        .iter()
        .position(|lane| lane.id == args.lane_id)
    else {
        return Err(lane_not_found(&args.lane_id));
    };
    let removed = project.automation.remove(pos);

    Ok(json!({
        "lane_id": args.lane_id,
        "removed_point_count": removed.points.len(),
    }))
}

/// 处理 `automation.lane_set_enabled`：启用或禁用指定自动化通道。
pub(crate) fn handle_automation_lane_set_enabled(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: AutomationLaneSetEnabledArgs = parse_args(raw)?;
    let Some(lane) = project.find_automation_lane_mut(&args.lane_id) else {
        return Err(lane_not_found(&args.lane_id));
    };
    lane.enabled = args.enabled;

    Ok(json!({
        "lane_id": args.lane_id,
        "enabled": lane.enabled,
    }))
}

/// 处理 `automation.point_add`：向自动化通道插入控制点；开启 `replace_at_tick` 时就地更新同刻控制点。
pub(crate) fn handle_automation_point_add(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: AutomationPointAddArgs = parse_args(raw)?;
    let Some(lane) = project.find_automation_lane_mut(&args.lane_id) else {
        return Err(lane_not_found(&args.lane_id));
    };

    let point_id = if args.replace_at_tick
        && let Some(existing) = lane.points.iter_mut().find(|point| point.tick == args.tick)
    {
        if let Some(explicit) = args.point_id {
            existing.id = AutomationPointId::new(explicit.as_str())?;
        }
        existing.value = args.value;
        existing.curve = args.curve;
        existing.id.clone()
    } else {
        let id = resolve_point_id(args.point_id)?;
        lane.points
            .push(AutomationPoint::new(id.clone(), args.tick, args.value).with_curve(args.curve));
        id
    };
    lane.sort_points();

    Ok(json!({
        "lane_id": args.lane_id,
        "point_id": point_id,
        "tick": args.tick,
        "value": args.value,
        "curve": args.curve,
        "point_count": lane.points.len(),
    }))
}

/// 处理 `automation.point_update`：更新单个自动化控制点的已提供字段并重新排序。
pub(crate) fn handle_automation_point_update(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: AutomationPointUpdateArgs = parse_args(raw)?;
    let Some(lane) = project.find_automation_lane_mut(&args.lane_id) else {
        return Err(lane_not_found(&args.lane_id));
    };
    let Some(point) = lane
        .points
        .iter_mut()
        .find(|point| point.id == args.point_id)
    else {
        return Err(point_not_found(&args.lane_id, &args.point_id));
    };

    if let Some(tick) = args.tick {
        point.tick = tick;
    }
    if let Some(value) = args.value {
        point.value = value;
    }
    if let Some(curve) = args.curve {
        point.curve = curve;
    }
    let (tick, value, curve) = (point.tick, point.value, point.curve);
    lane.sort_points();

    Ok(json!({
        "lane_id": args.lane_id,
        "point_id": args.point_id,
        "tick": tick,
        "value": value,
        "curve": curve,
    }))
}

/// 处理 `automation.point_delete`：从指定自动化通道中移除匹配 ID 的控制点。
pub(crate) fn handle_automation_point_delete(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: AutomationPointDeleteArgs = parse_args(raw)?;
    let Some(lane) = project.find_automation_lane_mut(&args.lane_id) else {
        return Err(lane_not_found(&args.lane_id));
    };
    let Some(pos) = lane
        .points
        .iter()
        .position(|point| point.id == args.point_id)
    else {
        return Err(point_not_found(&args.lane_id, &args.point_id));
    };
    lane.points.remove(pos);

    Ok(json!({
        "lane_id": args.lane_id,
        "point_id": args.point_id,
        "point_count": lane.points.len(),
    }))
}

/// 删除轨道后级联清理指向该轨道、其发送路由及其设备链上设备的全部自动化通道。
pub(super) fn prune_automation_for_track(
    automation: &mut Vec<AutomationLane>,
    removed_track_id: &TrackId,
    removed_devices: &[DeviceSlot],
) {
    let device_ids: BTreeSet<&NodeId> = removed_devices.iter().map(DeviceSlot::id).collect();
    automation.retain(|lane| {
        !matches!(
            &lane.target,
            AutomationTarget::TrackGain { track_id }
                | AutomationTarget::TrackPan { track_id }
                | AutomationTarget::TrackMute { track_id }
                | AutomationTarget::TrackSendGain { track_id, .. }
                if track_id == removed_track_id
        ) && !matches!(
            &lane.target,
            AutomationTarget::DeviceParam { device_id, .. } if device_ids.contains(device_id)
        )
    });
}

/// 移除轨道发送路由后级联清理对应的 `TrackSendGain` 自动化通道。
pub(super) fn prune_automation_for_track_send(
    automation: &mut Vec<AutomationLane>,
    removed_track_id: &TrackId,
    removed_bus_id: &BusId,
) {
    automation.retain(|lane| {
        !matches!(
            &lane.target,
            AutomationTarget::TrackSendGain {
                track_id,
                target_bus_id,
            } if track_id == removed_track_id && target_bus_id == removed_bus_id
        )
    });
}

/// 移除总线发送路由后级联清理对应的 `BusSendGain` 自动化通道。
pub(super) fn prune_automation_for_bus_send(
    automation: &mut Vec<AutomationLane>,
    source_bus_id: &BusId,
    removed_target_bus_id: &BusId,
) {
    automation.retain(|lane| {
        !matches!(
            &lane.target,
            AutomationTarget::BusSendGain {
                bus_id,
                target_bus_id,
            } if bus_id == source_bus_id && target_bus_id == removed_target_bus_id
        )
    });
}

/// 删除总线后级联清理指向该总线、与其相关的发送增益及其设备链上设备的全部自动化通道。
pub(super) fn prune_automation_for_bus(
    automation: &mut Vec<AutomationLane>,
    removed_bus_id: &BusId,
    removed_devices: &[DeviceSlot],
) {
    let device_ids: BTreeSet<&NodeId> = removed_devices.iter().map(DeviceSlot::id).collect();
    automation.retain(|lane| {
        !matches!(
            &lane.target,
            AutomationTarget::BusGain { bus_id }
                | AutomationTarget::BusPan { bus_id }
                | AutomationTarget::BusMute { bus_id }
                if bus_id == removed_bus_id
        ) && !matches!(
            &lane.target,
            AutomationTarget::TrackSendGain { target_bus_id, .. }
                if target_bus_id == removed_bus_id
        ) && !matches!(
            &lane.target,
            AutomationTarget::BusSendGain {
                bus_id,
                target_bus_id,
            } if bus_id == removed_bus_id || target_bus_id == removed_bus_id
        ) && !matches!(
            &lane.target,
            AutomationTarget::DeviceParam { device_id, .. } if device_ids.contains(device_id)
        )
    });
}

/// 移除设备槽后级联清理指向该设备的全部 `DeviceParam` 自动化通道。
pub(super) fn prune_automation_for_device(
    automation: &mut Vec<AutomationLane>,
    removed_device_id: &NodeId,
) {
    automation.retain(|lane| {
        !matches!(
            &lane.target,
            AutomationTarget::DeviceParam { device_id, .. } if device_id == removed_device_id
        )
    });
}

/// 设备槽重绑定到新节点组后，清理新组中不再存在的 `DeviceParam` 自动化通道。
pub(super) fn prune_automation_for_device_params(
    automation: &mut Vec<AutomationLane>,
    target_device_id: &NodeId,
    valid_keys: &BTreeSet<String>,
) {
    automation.retain(|lane| {
        !matches!(
            &lane.target,
            AutomationTarget::DeviceParam {
                device_id,
                param_key,
            } if device_id == target_device_id && !valid_keys.contains(param_key)
        )
    });
}

/// 节点组输入接口变更后，清理所有引用该组的设备上已移除或不再为 `Control`/`Int` 类型的自动化通道。
pub(super) fn prune_automation_for_group_interface(project: &mut Project, group_id: &GroupId) {
    let Some(group) = project.groups.get(group_id) else {
        return;
    };
    let valid_keys: BTreeSet<&str> = group
        .interface
        .inputs
        .iter()
        .filter(|socket| matches!(socket.socket_type, SocketType::Control | SocketType::Int))
        .map(|socket| socket.id.as_str())
        .collect();
    let affected_devices: BTreeSet<&NodeId> = project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .filter_map(|slot| match slot {
            DeviceSlot::NodeGroup {
                id,
                group_id: slot_group_id,
                ..
            } if slot_group_id == group_id => Some(id),
            _ => None,
        })
        .collect();
    if affected_devices.is_empty() {
        return;
    }
    project.automation.retain(|lane| {
        !matches!(
            &lane.target,
            AutomationTarget::DeviceParam {
                device_id,
                param_key,
            } if affected_devices.contains(device_id) && !valid_keys.contains(param_key.as_str())
        )
    });
}

fn resolve_point_id(
    explicit: Option<AutomationPointId>,
) -> Result<AutomationPointId, CommandError> {
    match explicit {
        Some(id) => Ok(AutomationPointId::new(id.as_str())?),
        None => Ok(AutomationPointId::generate()),
    }
}

fn lane_not_found(lane_id: &AutomationLaneId) -> CommandError {
    CommandError::NotFound(format!("自动化通道 `{lane_id}` 不存在"))
}

fn point_not_found(lane_id: &AutomationLaneId, point_id: &AutomationPointId) -> CommandError {
    CommandError::NotFound(format!(
        "自动化通道 `{lane_id}` 中不存在控制点 `{point_id}`"
    ))
}
