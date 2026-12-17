//! 节点图编辑器与节点类型目录专用的 Specta 强类型 DTO 契约。
//!
//! 所有数值字段均使用 `f64` / `u32`（绝不使用 `i64` / `u64` / `usize`），
//! 确保生成的 TypeScript 全部映射为原生 `number`，与 `ui/src/lib/nodes/types.ts` 严格对齐。

use serde::{Deserialize, Serialize};
use specta::Type;

/// 节点输入或输出端口的元数据描述符快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct PortSpecDto {
    pub id: String,
    pub name: String,
    /// 端口信号类型：`"audio_stereo"` | `"audio_mono"` | `"control"` | `"int"` | `"note"`。
    pub socket_type: String,
    pub default_value: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: String,
    pub multi_input: bool,
}

/// 统一节点类型目录中的单个节点原语条目快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct NodeTypeInfoDto {
    pub id: String,
    pub name: String,
    /// 节点分类：`"input"` | `"output"` | `"oscillator"` | `"math"` | `"envelope"` |
    /// `"filter"` | `"delay"` | `"sampler"` | `"routing"` | `"group"` | `"zone"`。
    pub category: String,
    pub inputs: Vec<PortSpecDto>,
    pub outputs: Vec<PortSpecDto>,
}

/// 节点组对外公开的单个接口端口快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct GroupSocketDto {
    pub id: String,
    pub name: String,
    /// 端口信号类型：`"audio_stereo"` | `"audio_mono"` | `"control"` | `"int"` | `"note"`。
    pub socket_type: String,
    pub default_value: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: String,
}

/// 重复区跨迭代携带槽快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct RepeatCarrySlotDto {
    pub id: String,
    pub name: String,
    /// 携带槽信号类型：`"audio_stereo"` | `"audio_mono"` | `"control"` | `"int"` | `"note"`。
    pub socket_type: String,
    pub default_value: Option<f64>,
}

/// 重复区（`zone.repeat.input` / `zone.repeat.output`）配对规范快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct RepeatZoneSpecDto {
    pub zone_id: String,
    pub iterations: u32,
    pub carry_slots: Vec<RepeatCarrySlotDto>,
}

/// 节点上单条静态参数覆盖键值条目。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct NodeParamEntryDto {
    pub key: String,
    pub value: f64,
}

/// 节点图中的单个节点快照（包含动态解析后的完整输入/输出端口列表）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct GraphNodeDto {
    pub id: String,
    pub type_id: String,
    pub label: String,
    /// 节点分类（snake_case，与前端 `NodeCategory` 对齐）。
    pub category: String,
    pub bypassed: bool,
    pub group_ref: Option<String>,
    pub asset_ref: Option<String>,
    pub repeat_zone: Option<RepeatZoneSpecDto>,
    pub params: Vec<NodeParamEntryDto>,
    pub inputs: Vec<PortSpecDto>,
    pub outputs: Vec<PortSpecDto>,
}

/// 节点图中单条有向信号连线快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct GraphConnectionDto {
    pub from_node: String,
    pub from_port: String,
    pub to_node: String,
    pub to_port: String,
    pub muted: bool,
}

/// 工程节点组库中单个节点组的完整内部图详情快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct NodeGroupDetailDto {
    pub id: String,
    pub name: String,
    pub is_instrument: bool,
    pub is_builtin: bool,
    /// 该节点组在当前工程中的总引用计数（全部轨道/总线设备槽引用 + 嵌套 `node.group` 实例引用）。
    pub usage_count: u32,
    pub inputs: Vec<GroupSocketDto>,
    pub outputs: Vec<GroupSocketDto>,
    pub nodes: Vec<GraphNodeDto>,
    pub connections: Vec<GraphConnectionDto>,
}

/// 默认用户预设目录中单个 `.aurpreset` 预设包的轻量摘要快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct UserPresetDto {
    pub path: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub tags: Vec<String>,
    pub is_instrument: bool,
    pub node_count: u32,
    pub group_count: u32,
    pub has_repeat_zone: bool,
    pub has_samples: bool,
}
