use std::collections::BTreeSet;

use aurtrack_core::{AutomationLaneId, AutomationPointId, NodeId, Tick};
use aurtrack_graph::SocketType;

use crate::automation::{AutomationLane, automation_target_bounds};
use crate::error::DocError;
use crate::model::Project;
use crate::track::DeviceSlot;

pub(crate) fn missing_ref(kind: &'static str, id: impl Into<String>) -> DocError {
    DocError::MissingReference {
        kind,
        id: id.into(),
    }
}

/// 在轨道、总线与主总线设备链中查找设备槽，校验目标参数键与端口类型并返回 `(min, max)` 数值边界。
pub(crate) fn device_param_bounds(
    project: &Project,
    device_id: &NodeId,
    param_key: &str,
) -> Result<(f64, f64), DocError> {
    let device = project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .find(|slot| slot.id() == device_id)
        .ok_or_else(|| missing_ref("device", device_id.to_string()))?;

    match device {
        DeviceSlot::NodeGroup { group_id, .. } => {
            let group = project
                .groups
                .get(group_id)
                .ok_or_else(|| missing_ref("group", group_id.to_string()))?;
            let socket = group
                .interface
                .find_input(param_key)
                .ok_or_else(|| missing_ref("param", format!("{device_id}.{param_key}")))?;
            if !matches!(socket.socket_type, SocketType::Control | SocketType::Int) {
                return Err(DocError::Validation(format!(
                    "设备 `{device_id}` 的输入端口 `{param_key}` 类型为 {}，仅支持对控制信号或整数端口建立自动化",
                    socket.socket_type
                )));
            }
            Ok((
                socket.min.unwrap_or(f64::NEG_INFINITY),
                socket.max.unwrap_or(f64::INFINITY),
            ))
        },
        DeviceSlot::ClapPlugin { .. } => {
            if param_key.parse::<u32>().is_err() {
                return Err(DocError::Validation(format!(
                    "CLAP 插件设备 `{device_id}` 的自动化参数键必须是非负 u32 整数字符串：{param_key}"
                )));
            }
            Ok((f64::NEG_INFINITY, f64::INFINITY))
        },
    }
}

/// 校验工程中的全部自动化通道：标识与目标唯一性、目标引用完整性以及控制点顺序与数值合法性。
pub(crate) fn validate_automation(project: &Project) -> Result<(), DocError> {
    let mut lane_ids = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut point_ids = BTreeSet::new();

    for lane in &project.automation {
        AutomationLaneId::new(lane.id.as_str())?;
        if !lane_ids.insert(lane.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "automation_lane",
                id: lane.id.to_string(),
            });
        }
        if !targets.insert(&lane.target) {
            return Err(DocError::Validation(format!(
                "自动化通道 `{}` 重复绑定了参数目标 `{}`",
                lane.id, lane.target
            )));
        }

        let (min, max) = automation_target_bounds(project, &lane.target)?;
        validate_lane_points(lane, min, max, &mut point_ids)?;
    }

    Ok(())
}

/// 校验单条通道内的控制点：全局 ID 唯一、非负刻、严格递增、有限数且落在目标声明的有限上下界内。
fn validate_lane_points(
    lane: &AutomationLane,
    min: f64,
    max: f64,
    point_ids: &mut BTreeSet<AutomationPointId>,
) -> Result<(), DocError> {
    let mut previous_tick: Option<Tick> = None;

    for point in &lane.points {
        AutomationPointId::new(point.id.as_str())?;
        if !point_ids.insert(point.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "automation_point",
                id: point.id.to_string(),
            });
        }
        if point.tick < Tick::ZERO {
            return Err(DocError::Validation(format!(
                "自动化通道 `{}` 的控制点 `{}` 时间刻不能为负数：{}",
                lane.id,
                point.id,
                point.tick.as_i64()
            )));
        }
        if let Some(prev) = previous_tick
            && point.tick <= prev
        {
            return Err(DocError::Validation(format!(
                "自动化通道 `{}` 的控制点 `{}` 时间刻（{}）必须严格大于前一点（{}）；瞬时跳变请使用 step 曲线",
                lane.id,
                point.id,
                point.tick.as_i64(),
                prev.as_i64()
            )));
        }
        previous_tick = Some(point.tick);

        if !point.value.is_finite() {
            return Err(DocError::Validation(format!(
                "自动化通道 `{}` 的控制点 `{}` 数值不是有限数：{}",
                lane.id, point.id, point.value
            )));
        }
        let below = min.is_finite() && point.value < min;
        let above = max.is_finite() && point.value > max;
        if below || above {
            return Err(DocError::Validation(format!(
                "自动化通道 `{}` 的控制点 `{}` 数值 {} 超出目标 `{}` 允许范围 [{min}, {max}]",
                lane.id, point.id, point.value, lane.target
            )));
        }
    }

    Ok(())
}
