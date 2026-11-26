use std::collections::BTreeMap;

use aurtrack_core::{AssetId, BusId, GroupId, NodeId, TrackId};
use aurtrack_graph::{NodeGraph, NodeGroupInterface};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `device.add_group` 参数：在轨道或总线设备链上挂载一个透明节点组设备槽。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceAddGroupArgs {
    /// 可选显式设备槽稳定 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<NodeId>,
    /// 目标轨道 ID（与 `bus_id` 必须二选一）。
    #[serde(default)]
    pub track_id: Option<TrackId>,
    /// 目标总线 ID（与 `track_id` 必须二选一）。
    #[serde(default)]
    pub bus_id: Option<BusId>,
    /// 引用的工程节点组 ID（例如 `"preset.synth.basic"`）。
    pub group_id: GroupId,
    /// 可选设备链插入位置；缺省追加到末尾。
    #[serde(default)]
    pub index: Option<usize>,
    /// 可选初始参数覆盖表（键须匹配节点组接口输入端口 ID）。
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
    /// 可选关联的音频素材 ID（供采样器类节点组使用）。
    #[serde(default)]
    pub asset_ref: Option<AssetId>,
    /// 可选复音数上限；缺省使用文档默认值 `16`。
    #[serde(default)]
    pub polyphony: Option<u16>,
    #[serde(default)]
    pub bypassed: bool,
}

/// `device.add_clap` 参数：在轨道或总线设备链上挂载第三方 CLAP 插件槽位。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceAddClapArgs {
    /// 可选显式设备槽稳定 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<NodeId>,
    /// 目标轨道 ID（与 `bus_id` 必须二选一）。
    #[serde(default)]
    pub track_id: Option<TrackId>,
    /// 目标总线 ID（与 `track_id` 必须二选一）。
    #[serde(default)]
    pub bus_id: Option<BusId>,
    pub plugin_id: String,
    pub plugin_path: String,
    pub name: String,
    /// 可选设备链插入位置；缺省追加到末尾。
    #[serde(default)]
    pub index: Option<usize>,
    /// 可选 CLAP 参数数值 ID 覆盖表。
    #[serde(default)]
    pub params: BTreeMap<u32, f64>,
    /// 可选不透明插件状态（Base64 编码）。
    #[serde(default)]
    pub state_base64: Option<String>,
    #[serde(default)]
    pub bypassed: bool,
}

/// `device.remove` 参数：按全局唯一设备槽 ID 从所属轨道或总线移除设备。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceRemoveArgs {
    pub device_id: NodeId,
}

/// `device.set_param` 参数：设置设备槽参数覆盖值（支持 `gesture_id` 连续拖拽合并撤销）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSetParamArgs {
    pub device_id: NodeId,
    /// 参数标识：节点组设备填接口端口名（如 `"cutoff"`），CLAP 插件设备填十进制参数 ID（如 `"0"`）。
    pub param: String,
    pub value: f64,
}

/// `device.set_bypass` 参数：切换设备槽的旁通状态。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSetBypassArgs {
    pub device_id: NodeId,
    pub bypassed: bool,
}

/// `device.set_polyphony` 参数：调整节点组设备槽的最大复音数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSetPolyphonyArgs {
    pub device_id: NodeId,
    pub polyphony: u16,
}

/// `group.duplicate` 参数：复制工程内已有节点组（如将内置预设克隆为可定制副本）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupDuplicateArgs {
    pub source_group_id: GroupId,
    /// 可选新节点组 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub new_group_id: Option<GroupId>,
    /// 可选新节点组名称；缺省为原名称加 `" (副本)"`。
    #[serde(default)]
    pub name: Option<String>,
}

/// `group.set_graph` 参数：替换或新建节点组的内部有向图与接口，并执行完整图校验。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupSetGraphArgs {
    pub group_id: GroupId,
    /// 可选同时更新节点组名称（新建时必填）。
    #[serde(default)]
    pub name: Option<String>,
    /// 可选同时更新是否为乐器节点组（新建时默认 `false`）。
    #[serde(default)]
    pub is_instrument: Option<bool>,
    /// 可选同时更新节点组对外接口（新建时必填）。
    #[serde(default)]
    pub interface: Option<NodeGroupInterface>,
    /// 新的内部纯数据节点图。
    pub graph: NodeGraph,
    /// 当 `group_id` 不存在时是否允许直接创建新节点组；默认 `false`。
    #[serde(default)]
    pub create_if_missing: bool,
}
