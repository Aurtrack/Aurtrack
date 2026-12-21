use std::collections::BTreeMap;

use aurtrack_core::{AssetId, BusId, GroupId, NodeId, TrackId};
use aurtrack_doc::SidechainSource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use super::group::{GroupDuplicateArgs, GroupSetGraphArgs};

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
    /// 目标总线 ID（支持 `"bus-master"`；与 `track_id` 必须二选一）。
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
    /// 目标总线 ID（支持 `"bus-master"`；与 `track_id` 必须二选一）。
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

/// `device.rebind_group` 参数：将节点组设备槽重新绑定到其他节点组，或克隆当前组生成独立单用户副本。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceRebindGroupArgs {
    /// 目标节点组设备槽 ID。
    pub node_id: NodeId,
    /// 目标节点组 ID（`make_single_user = false` 时必填；为 `true` 时可选用作新副本显式 ID）。
    #[serde(default)]
    pub group_id: Option<GroupId>,
    /// 是否先将当前绑定的节点组克隆为独立单用户副本再绑定；默认 `false`。
    #[serde(default)]
    pub make_single_user: bool,
    /// 配合 `make_single_user = true` 使用的新副本名称；缺省为 `"{原名称} (独立副本)"`。
    #[serde(default)]
    pub new_name: Option<String>,
}

/// `device.reorder` 参数：调整指定轨道或总线设备链中某个设备槽的排列顺序。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceReorderArgs {
    /// 目标轨道 ID、自定义总线 ID 或主总线 `"bus-master"`。
    pub target_id: String,
    /// 待移动的设备槽 ID。
    pub node_id: NodeId,
    /// 移动后的目标下标（须满足 `new_index < devices.len()`）。
    pub new_index: usize,
}

/// `device.set_sidechain` 参数：为轨道、自定义总线或主总线上的设备槽绑定或清除侧链输入源。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSetSidechainArgs {
    /// 目标设备槽稳定 ID（可在任意轨道、自定义总线或主总线设备链中定位）。
    pub device_id: NodeId,
    /// 侧链输入源；缺省或传入 `null` 时清除当前侧链绑定。
    #[serde(default)]
    pub source: Option<SidechainSource>,
}
