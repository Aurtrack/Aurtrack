use std::collections::BTreeMap;

use aurtrack_core::{AssetId, GroupId, NodeId};
use aurtrack_graph::{GroupSocket, NodeGraph, NodeGroupInterface, RepeatCarrySlot, RepeatZoneSpec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::default_true;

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

/// `group.add_node` 参数：向节点组内部添加单个节点。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupAddNodeArgs {
    pub group_id: GroupId,
    /// 节点类型标识（须存在于统一节点原语目录中；重复区须改用 `group.add_repeat_zone`）。
    pub type_id: String,
    /// 可选显式节点 ID；缺省时自动生成组内唯一 ULID。
    #[serde(default)]
    pub node_id: Option<NodeId>,
    /// 当 `type_id == "node.group"` 时必填的目标子节点组 ID。
    #[serde(default)]
    pub group_ref: Option<GroupId>,
    /// 可选关联的音频媒体素材 ID（供采样器类节点使用）。
    #[serde(default)]
    pub asset_ref: Option<AssetId>,
    /// 可选初始标量参数覆盖表。
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
}

/// `group.add_repeat_zone` 参数：原子成对插入 `zone.repeat.input` 与 `zone.repeat.output`。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupAddRepeatZoneArgs {
    pub group_id: GroupId,
    /// 可选重复区标识；缺省时自动生成组内唯一 `zone_N`。
    #[serde(default)]
    pub zone_id: Option<String>,
    /// 静态展开迭代次数（允许范围 `1..=64`，默认 `4`）。
    #[serde(default)]
    pub iterations: Option<u32>,
    /// 跨迭代携带槽列表；缺省为单路立体声累加槽 `accum`。
    #[serde(default)]
    pub carry_slots: Option<Vec<RepeatCarrySlot>>,
}

/// `group.remove_nodes` 参数：从节点组移除一个或多个节点（重复区自动成对级联删除）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupRemoveNodesArgs {
    pub group_id: GroupId,
    /// 待删除节点 ID 列表（不能为空）。
    pub node_ids: Vec<NodeId>,
}

/// `group.duplicate_nodes` 参数：克隆选中的内部节点及其内部连线（自动跳过组边界节点）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupDuplicateNodesArgs {
    pub group_id: GroupId,
    /// 待克隆节点 ID 列表（不能为空；重复区须成对选中）。
    pub node_ids: Vec<NodeId>,
}

/// `group.set_node_param` 参数：修改节点参数覆盖、素材引用、重复区配置或子节点组引用（支持手势合并撤销）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupSetNodeParamArgs {
    pub group_id: GroupId,
    pub node_id: NodeId,
    /// 待修改的参数端口名；提供 `param` 而省略 `value` 时清除该参数覆盖并恢复默认值。
    #[serde(default)]
    pub param: Option<String>,
    /// 参数覆盖数值（须配合 `param` 一起提供）。
    #[serde(default)]
    pub value: Option<f64>,
    /// 可选设置节点关联的媒体素材 ID（不可与 `clear_asset_ref = true` 同时提供）。
    #[serde(default)]
    pub asset_ref: Option<AssetId>,
    /// 是否清除节点的媒体素材引用；默认 `false`。
    #[serde(default)]
    pub clear_asset_ref: bool,
    /// 可选更新重复区配置（自动同步至配对的入口与出口，并清理已删除携带槽的连线）。
    #[serde(default)]
    pub repeat_zone: Option<RepeatZoneSpec>,
    /// 可选更新 `node.group` 节点的引用子节点组 ID。
    #[serde(default)]
    pub group_ref: Option<GroupId>,
}

/// `group.set_node_bypass` 参数：切换节点组内单个非边界节点的旁通状态。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupSetNodeBypassArgs {
    pub group_id: GroupId,
    pub node_id: NodeId,
    pub bypassed: bool,
}

/// `group.connect` 参数：在节点组内建立有向信号连线，支持单输入端口自动替换已有活跃连线。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupConnectArgs {
    pub group_id: GroupId,
    pub from_node: NodeId,
    pub from_port: String,
    pub to_node: NodeId,
    pub to_port: String,
    /// 当目标输入端口不支持多路输入时，是否自动替换已有活跃连线；默认 `true`。
    #[serde(default = "default_true")]
    pub replace_existing: bool,
}

/// `group.disconnect` 参数：断开节点组内匹配起止端口的连线。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupDisconnectArgs {
    pub group_id: GroupId,
    pub from_node: NodeId,
    pub from_port: String,
    pub to_node: NodeId,
    pub to_port: String,
}

/// `group.set_connection_muted` 参数：切换节点组内指定连线的静音（旁路）标记。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupSetConnectionMutedArgs {
    pub group_id: GroupId,
    pub from_node: NodeId,
    pub from_port: String,
    pub to_node: NodeId,
    pub to_port: String,
    pub muted: bool,
}

/// `group.set_interface` 参数：更新节点组元信息及公开输入/输出接口，并级联清理失效连线。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupSetInterfaceArgs {
    pub group_id: GroupId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub is_instrument: Option<bool>,
    #[serde(default)]
    pub inputs: Option<Vec<GroupSocket>>,
    #[serde(default)]
    pub outputs: Option<Vec<GroupSocket>>,
}

/// `group.wrap_selection` 参数：将选中的内部子图封装为独立新节点组并在原图中以 `node.group` 替换。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupWrapSelectionArgs {
    pub group_id: GroupId,
    /// 待封装的内部节点 ID 列表（不能为空，不得包含组边界节点或撕裂重复区）。
    pub node_ids: Vec<NodeId>,
    /// 可选新建节点组的稳定 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub new_group_id: Option<GroupId>,
    /// 可选新建节点组名称；缺省为 `"新建节点组"`。
    #[serde(default)]
    pub name: Option<String>,
}

/// `group.unwrap_node` 参数：将父节点组内的 `node.group` 实例内联展开回父图。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupUnwrapNodeArgs {
    pub group_id: GroupId,
    pub node_id: NodeId,
}

/// `group.reset_builtin` 参数：将指定内置预设节点组恢复为出厂默认节点图与接口。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupResetBuiltinArgs {
    pub group_id: GroupId,
}
