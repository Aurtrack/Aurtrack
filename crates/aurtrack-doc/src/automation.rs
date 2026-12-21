use std::fmt;

use aurtrack_core::{AutomationLaneId, AutomationPointId, BusId, Gain, NodeId, Tick, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::DocError;
use crate::model::Project;
use crate::validate_automation::{device_param_bounds, missing_ref};

const fn default_true() -> bool {
    true
}

/// 自动化通道绑定的工程参数目标。
///
/// 增益范围为 `0.0..=Gain::MAX_LINEAR`，声像为 `-1.0..=1.0`，静音为 `0.0..=1.0`；
/// `DeviceParam` 支持节点组控制/整数输入端口与 CLAP 插件 `u32` 参数 ID 字符串。
#[non_exhaustive]
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutomationTarget {
    TrackGain {
        track_id: TrackId,
    },
    TrackPan {
        track_id: TrackId,
    },
    TrackMute {
        track_id: TrackId,
    },
    TrackSendGain {
        track_id: TrackId,
        target_bus_id: BusId,
    },
    BusGain {
        bus_id: BusId,
    },
    BusPan {
        bus_id: BusId,
    },
    BusMute {
        bus_id: BusId,
    },
    BusSendGain {
        bus_id: BusId,
        target_bus_id: BusId,
    },
    MasterGain,
    MasterPan,
    DeviceParam {
        device_id: NodeId,
        param_key: String,
    },
}

impl fmt::Display for AutomationTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TrackGain { track_id } => write!(formatter, "track:{track_id}:gain"),
            Self::TrackPan { track_id } => write!(formatter, "track:{track_id}:pan"),
            Self::TrackMute { track_id } => write!(formatter, "track:{track_id}:mute"),
            Self::TrackSendGain {
                track_id,
                target_bus_id,
            } => write!(formatter, "track:{track_id}:send:{target_bus_id}"),
            Self::BusGain { bus_id } => write!(formatter, "bus:{bus_id}:gain"),
            Self::BusPan { bus_id } => write!(formatter, "bus:{bus_id}:pan"),
            Self::BusMute { bus_id } => write!(formatter, "bus:{bus_id}:mute"),
            Self::BusSendGain {
                bus_id,
                target_bus_id,
            } => write!(formatter, "bus:{bus_id}:send:{target_bus_id}"),
            Self::MasterGain => formatter.write_str("master:gain"),
            Self::MasterPan => formatter.write_str("master:pan"),
            Self::DeviceParam {
                device_id,
                param_key,
            } => write!(formatter, "device:{device_id}:{param_key}"),
        }
    }
}

/// 自动化控制点到下一个控制点之间的插值曲线形态。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationCurve {
    /// 线性插值。
    #[default]
    Linear,
    /// 阶跃保持：维持当前控制点数值，直至下一个控制点处瞬时跳变。
    Step,
    /// 平滑过渡曲线（S 型缓入缓出）。
    Smooth,
}

/// 自动化通道上的单个控制点（时间单位为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationPoint {
    pub id: AutomationPointId,
    pub tick: Tick,
    pub value: f64,
    #[serde(default)]
    pub curve: AutomationCurve,
}

impl AutomationPoint {
    /// 构造默认线性插值的自动化控制点。
    pub fn new(id: AutomationPointId, tick: Tick, value: f64) -> Self {
        Self {
            id,
            tick,
            value,
            curve: AutomationCurve::default(),
        }
    }

    #[must_use]
    pub fn with_curve(mut self, curve: AutomationCurve) -> Self {
        self.curve = curve;
        self
    }
}

/// 针对单一参数目标的时间线自动化通道。
///
/// 工程校验要求 `points` 中的每个控制点满足 `tick >= 0` 且按 `tick` 严格递增（不允许乱序或重复 `tick`）；
/// 需要瞬时跳变时应在前一点使用 [`AutomationCurve::Step`]，以保证任意时刻求值唯一无歧义。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationLane {
    pub id: AutomationLaneId,
    pub target: AutomationTarget,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub points: Vec<AutomationPoint>,
}

impl AutomationLane {
    /// 构造默认启用且无控制点的自动化通道。
    pub fn new(id: AutomationLaneId, target: AutomationTarget) -> Self {
        Self {
            id,
            target,
            enabled: true,
            points: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    #[must_use]
    pub fn with_points(mut self, points: Vec<AutomationPoint>) -> Self {
        self.points = points;
        self
    }

    /// 按 `(tick, id)` 对控制点执行稳定排序，便于命令层与导入流程归一化。
    pub fn sort_points(&mut self) {
        self.points.sort_by(|left, right| {
            left.tick
                .as_i64()
                .cmp(&right.tick.as_i64())
                .then_with(|| left.id.as_str().cmp(right.id.as_str()))
        });
    }
}

/// 校验自动化目标在工程中是否存在，并返回其合法数值闭区间 `(min, max)`。
///
/// 对于未声明静态上下界的节点组端口或仅在运行期查询范围的 CLAP 插件参数，
/// 对应端点返回 `f64::NEG_INFINITY` 或 `f64::INFINITY`，调用方仅需校验有限性。
pub fn automation_target_bounds(
    project: &Project,
    target: &AutomationTarget,
) -> Result<(f64, f64), DocError> {
    let gain = (0.0, f64::from(Gain::MAX_LINEAR));
    let (pan, mute) = ((-1.0, 1.0), (0.0, 1.0));
    let bus = |id: &BusId, bounds| {
        project
            .find_bus(id)
            .map(|_| bounds)
            .ok_or_else(|| missing_ref("bus", id.to_string()))
    };
    let track = |id: &TrackId| {
        project
            .find_track(id)
            .ok_or_else(|| missing_ref("track", id.to_string()))
    };
    match target {
        AutomationTarget::TrackGain { track_id } => track(track_id).map(|_| gain),
        AutomationTarget::TrackPan { track_id } => track(track_id).map(|_| pan),
        AutomationTarget::TrackMute { track_id } => track(track_id).map(|_| mute),
        AutomationTarget::TrackSendGain {
            track_id,
            target_bus_id,
        } => {
            if !track(track_id)?
                .sends
                .iter()
                .any(|send| send.target == *target_bus_id)
            {
                return Err(missing_ref("send", format!("{track_id}->{target_bus_id}")));
            }
            Ok(gain)
        },
        AutomationTarget::BusGain { bus_id } => bus(bus_id, gain),
        AutomationTarget::BusPan { bus_id } => bus(bus_id, pan),
        AutomationTarget::BusMute { bus_id } => bus(bus_id, mute),
        AutomationTarget::BusSendGain {
            bus_id,
            target_bus_id,
        } => {
            let found_bus = project
                .find_bus(bus_id)
                .ok_or_else(|| missing_ref("bus", bus_id.to_string()))?;
            if !found_bus
                .sends
                .iter()
                .any(|send| send.target == *target_bus_id)
            {
                return Err(missing_ref("send", format!("{bus_id}->{target_bus_id}")));
            }
            Ok(gain)
        },
        AutomationTarget::MasterGain => Ok(gain),
        AutomationTarget::MasterPan => Ok(pan),
        AutomationTarget::DeviceParam {
            device_id,
            param_key,
        } => device_param_bounds(project, device_id, param_key),
    }
}
