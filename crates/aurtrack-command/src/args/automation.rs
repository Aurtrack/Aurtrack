use aurtrack_core::{AutomationLaneId, AutomationPointId, Tick};
use aurtrack_doc::{AutomationCurve, AutomationTarget};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::default_true;

/// 写入单个自动化控制点的输入结构（`tick` 为 960 PPQ 非负音乐刻）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationPointInput {
    /// 可选显式控制点 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<AutomationPointId>,
    pub tick: Tick,
    pub value: f64,
    /// 到下一个控制点之间的插值曲线形态；缺省为 `linear`。
    #[serde(default)]
    pub curve: AutomationCurve,
}

/// `automation.lane_create` 参数：为指定工程参数目标创建自动化通道。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationLaneCreateArgs {
    /// 绑定的工程参数目标（同一工程内每个目标仅允许存在一条通道）。
    pub target: AutomationTarget,
    /// 可选显式通道 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub lane_id: Option<AutomationLaneId>,
    /// 是否默认启用该通道的回放求值；缺省为 `true`。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 可选初始控制点列表（写入前自动按 `tick` 排序，不可存在重复 `tick`）。
    #[serde(default)]
    pub points: Vec<AutomationPointInput>,
}

/// `automation.lane_delete` 参数：删除指定自动化通道及其全部控制点。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationLaneDeleteArgs {
    pub lane_id: AutomationLaneId,
}

/// `automation.lane_set_enabled` 参数：切换指定自动化通道的启用状态。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationLaneSetEnabledArgs {
    pub lane_id: AutomationLaneId,
    pub enabled: bool,
}

/// `automation.point_add` 参数：向指定自动化通道添加控制点（可选替换同刻已有控制点）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationPointAddArgs {
    pub lane_id: AutomationLaneId,
    pub tick: Tick,
    pub value: f64,
    /// 到下一个控制点之间的插值曲线形态；缺省为 `linear`。
    #[serde(default)]
    pub curve: AutomationCurve,
    /// 可选显式控制点 ID；缺省时自动生成 ULID（替换同刻点时保留原 ID）。
    #[serde(default)]
    pub point_id: Option<AutomationPointId>,
    /// 为 `true` 且 `tick` 处已存在控制点时就地更新该点，避免触发重复 `tick` 校验失败。
    #[serde(default)]
    pub replace_at_tick: bool,
}

/// `automation.point_update` 参数：更新指定自动化控制点的时间刻、数值或曲线形态（支持手势合并撤销）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationPointUpdateArgs {
    pub lane_id: AutomationLaneId,
    pub point_id: AutomationPointId,
    #[serde(default)]
    pub tick: Option<Tick>,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub curve: Option<AutomationCurve>,
}

/// `automation.point_delete` 参数：从指定自动化通道删除单个控制点。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationPointDeleteArgs {
    pub lane_id: AutomationLaneId,
    pub point_id: AutomationPointId,
}
