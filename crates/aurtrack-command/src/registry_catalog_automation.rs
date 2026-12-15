use schemars::schema::RootSchema;
use schemars::{JsonSchema, schema_for};

use crate::args::{
    AutomationLaneCreateArgs, AutomationLaneDeleteArgs, AutomationLaneSetEnabledArgs,
    AutomationPointAddArgs, AutomationPointDeleteArgs, AutomationPointUpdateArgs,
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

/// 自动化通道与控制点编辑命令目录（由 `registry_catalog` 合并进全局静态注册表）。
pub(crate) const AUTOMATION_COMMANDS: &[CommandSpec] = &[
    entry!(
        cmd_ids::AUTOMATION_LANE_CREATE,
        "aurtrack_automation_lane_create",
        Route::Document,
        Undo::Snapshot,
        AutomationLaneCreateArgs,
        "为指定参数目标创建自动化通道并可选写入初始控制点"
    ),
    entry!(
        cmd_ids::AUTOMATION_LANE_DELETE,
        "aurtrack_automation_lane_delete",
        Route::Document,
        Undo::Snapshot,
        AutomationLaneDeleteArgs,
        "删除指定自动化通道及其全部控制点"
    ),
    entry!(
        cmd_ids::AUTOMATION_LANE_SET_ENABLED,
        "aurtrack_automation_lane_set_enabled",
        Route::Document,
        Undo::Snapshot,
        AutomationLaneSetEnabledArgs,
        "启用或禁用指定自动化通道的回放求值"
    ),
    entry!(
        cmd_ids::AUTOMATION_POINT_ADD,
        "aurtrack_automation_point_add",
        Route::Document,
        Undo::Snapshot,
        AutomationPointAddArgs,
        "向自动化通道添加控制点（可选替换同刻已有控制点）"
    ),
    entry!(
        cmd_ids::AUTOMATION_POINT_UPDATE,
        "aurtrack_automation_point_update",
        Route::Document,
        Undo::CoalesceByGesture,
        AutomationPointUpdateArgs,
        "更新自动化控制点的时间刻、数值或曲线形态（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::AUTOMATION_POINT_DELETE,
        "aurtrack_automation_point_delete",
        Route::Document,
        Undo::Snapshot,
        AutomationPointDeleteArgs,
        "从自动化通道中删除指定控制点"
    ),
];
