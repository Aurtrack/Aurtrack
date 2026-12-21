use schemars::schema::RootSchema;
use schemars::{JsonSchema, schema_for};

use crate::args::{
    DeviceAddClapArgs, DeviceAddGroupArgs, DeviceRebindGroupArgs, DeviceRemoveArgs,
    DeviceReorderArgs, DeviceSetBypassArgs, DeviceSetParamArgs, DeviceSetPolyphonyArgs,
    DeviceSetSidechainArgs, GroupAddNodeArgs, GroupAddRepeatZoneArgs, GroupConnectArgs,
    GroupDisconnectArgs, GroupDuplicateArgs, GroupDuplicateNodesArgs, GroupRemoveNodesArgs,
    GroupResetBuiltinArgs, GroupSetConnectionMutedArgs, GroupSetGraphArgs, GroupSetInterfaceArgs,
    GroupSetNodeBypassArgs, GroupSetNodeParamArgs, GroupUnwrapNodeArgs, GroupWrapSelectionArgs,
};
use crate::protocol::{CommandRoute as Route, CommandSpec, UndoPolicy as Undo};
use crate::registry::cmd_ids;

fn schema_of<T: JsonSchema>() -> RootSchema {
    schema_for!(T)
}

macro_rules! entry {
    ($id:expr, $mcp:expr, $route:expr, $undo:expr, $args:ty, $summary:expr) => {
        CommandSpec {
            id: $id,
            mcp_name: $mcp,
            summary: $summary,
            route: $route,
            undo: $undo,
            schema: schema_of::<$args>,
        }
    };
}

/// 设备槽与透明节点组细粒度编辑命令目录（由 `registry_catalog` 合并进全局静态注册表）。
pub(crate) const DEVICE_AND_GROUP_COMMANDS: &[CommandSpec] = &[
    entry!(
        cmd_ids::DEVICE_ADD_GROUP,
        "aurtrack_device_add_group",
        Route::Document,
        Undo::Snapshot,
        DeviceAddGroupArgs,
        "在轨道或总线设备链上挂载透明节点组设备槽"
    ),
    entry!(
        cmd_ids::DEVICE_ADD_CLAP,
        "aurtrack_device_add_clap",
        Route::Document,
        Undo::Snapshot,
        DeviceAddClapArgs,
        "在轨道或总线设备链上挂载第三方 CLAP 插件槽位"
    ),
    entry!(
        cmd_ids::DEVICE_REMOVE,
        "aurtrack_device_remove",
        Route::Document,
        Undo::Snapshot,
        DeviceRemoveArgs,
        "按全局设备槽 ID 移除指定设备"
    ),
    entry!(
        cmd_ids::DEVICE_SET_PARAM,
        "aurtrack_device_set_param",
        Route::Document,
        Undo::CoalesceByGesture,
        DeviceSetParamArgs,
        "调整设备槽参数覆盖值（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::DEVICE_SET_BYPASS,
        "aurtrack_device_set_bypass",
        Route::Document,
        Undo::Snapshot,
        DeviceSetBypassArgs,
        "切换设备槽旁通状态"
    ),
    entry!(
        cmd_ids::DEVICE_SET_POLYPHONY,
        "aurtrack_device_set_polyphony",
        Route::Document,
        Undo::Snapshot,
        DeviceSetPolyphonyArgs,
        "调整透明节点组设备槽的复音上限"
    ),
    entry!(
        cmd_ids::DEVICE_REBIND_GROUP,
        "aurtrack_device_rebind_group",
        Route::Document,
        Undo::Snapshot,
        DeviceRebindGroupArgs,
        "将节点组设备槽重新绑定到目标节点组，或克隆生成独立单用户副本"
    ),
    entry!(
        cmd_ids::DEVICE_REORDER,
        "aurtrack_device_reorder",
        Route::Document,
        Undo::Snapshot,
        DeviceReorderArgs,
        "调整轨道或总线设备链中指定设备槽的排列顺序"
    ),
    entry!(
        cmd_ids::DEVICE_SET_SIDECHAIN,
        "aurtrack_device_set_sidechain",
        Route::Document,
        Undo::Snapshot,
        DeviceSetSidechainArgs,
        "为轨道、自定义总线或主总线上的设备槽绑定或清除侧链输入源"
    ),
    entry!(
        cmd_ids::GROUP_DUPLICATE,
        "aurtrack_group_duplicate",
        Route::Document,
        Undo::Snapshot,
        GroupDuplicateArgs,
        "克隆已有节点组（含内置预设）生成可独立修改的新节点组"
    ),
    entry!(
        cmd_ids::GROUP_SET_GRAPH,
        "aurtrack_group_set_graph",
        Route::Document,
        Undo::Snapshot,
        GroupSetGraphArgs,
        "替换或新建节点组的内部有向图并执行完整静态图校验"
    ),
    entry!(
        cmd_ids::GROUP_ADD_NODE,
        "aurtrack_group_add_node",
        Route::Document,
        Undo::Snapshot,
        GroupAddNodeArgs,
        "向节点组内部添加单个节点并校验类型与引用合法性"
    ),
    entry!(
        cmd_ids::GROUP_ADD_REPEAT_ZONE,
        "aurtrack_group_add_repeat_zone",
        Route::Document,
        Undo::Snapshot,
        GroupAddRepeatZoneArgs,
        "原子成对插入重复区入口与出口节点并初始化携带槽规范"
    ),
    entry!(
        cmd_ids::GROUP_REMOVE_NODES,
        "aurtrack_group_remove_nodes",
        Route::Document,
        Undo::Snapshot,
        GroupRemoveNodesArgs,
        "从节点组移除一个或多个节点（重复区自动成对级联移除并清理连线）"
    ),
    entry!(
        cmd_ids::GROUP_DUPLICATE_NODES,
        "aurtrack_group_duplicate_nodes",
        Route::Document,
        Undo::Snapshot,
        GroupDuplicateNodesArgs,
        "克隆节点组内选中的内部节点及其内部连线（自动为重复区分配新 zone_id）"
    ),
    entry!(
        cmd_ids::GROUP_SET_NODE_PARAM,
        "aurtrack_group_set_node_param",
        Route::Document,
        Undo::CoalesceByGesture,
        GroupSetNodeParamArgs,
        "修改节点组内节点参数覆盖、素材引用、重复区配置或子节点组引用（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::GROUP_SET_NODE_BYPASS,
        "aurtrack_group_set_node_bypass",
        Route::Document,
        Undo::Snapshot,
        GroupSetNodeBypassArgs,
        "切换节点组内单个非边界节点的旁通状态"
    ),
    entry!(
        cmd_ids::GROUP_CONNECT,
        "aurtrack_group_connect",
        Route::Document,
        Undo::Snapshot,
        GroupConnectArgs,
        "在节点组内建立端口连线并校验类型兼容，单输入端口支持自动替换"
    ),
    entry!(
        cmd_ids::GROUP_DISCONNECT,
        "aurtrack_group_disconnect",
        Route::Document,
        Undo::Snapshot,
        GroupDisconnectArgs,
        "断开节点组内匹配起止端口的有向连线"
    ),
    entry!(
        cmd_ids::GROUP_SET_CONNECTION_MUTED,
        "aurtrack_group_set_connection_muted",
        Route::Document,
        Undo::Snapshot,
        GroupSetConnectionMutedArgs,
        "切换节点组内指定连线的静音（旁路）状态"
    ),
    entry!(
        cmd_ids::GROUP_SET_INTERFACE,
        "aurtrack_group_set_interface",
        Route::Document,
        Undo::Snapshot,
        GroupSetInterfaceArgs,
        "更新节点组名称、乐器标记与对外输入/输出接口，并级联清理失效连线"
    ),
    entry!(
        cmd_ids::GROUP_WRAP_SELECTION,
        "aurtrack_group_wrap_selection",
        Route::Document,
        Undo::Snapshot,
        GroupWrapSelectionArgs,
        "将节点组内选中的子图封装为独立新节点组并替换为 node.group 实例"
    ),
    entry!(
        cmd_ids::GROUP_UNWRAP_NODE,
        "aurtrack_group_unwrap_node",
        Route::Document,
        Undo::Snapshot,
        GroupUnwrapNodeArgs,
        "将节点组内的 node.group 实例内联展开回父图并桥接外部连线"
    ),
    entry!(
        cmd_ids::GROUP_RESET_BUILTIN,
        "aurtrack_group_reset_builtin",
        Route::Document,
        Undo::Snapshot,
        GroupResetBuiltinArgs,
        "将内置预设节点组恢复为出厂默认节点图与接口定义"
    ),
];
