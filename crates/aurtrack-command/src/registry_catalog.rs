use std::sync::LazyLock;

use schemars::schema::RootSchema;
use schemars::{JsonSchema, schema_for};

use crate::args::{
    BusCreateArgs, BusDeleteArgs, BusSendSetArgs, BusUpdateArgs, ClipCreateArgs, ClipDeleteArgs,
    ClipDuplicateArgs, ClipSplitArgs, ClipUpdateArgs, EmptyArgs, MarkerCreateArgs,
    MarkerDeleteArgs, MarkerUpdateArgs, MidiCcAddArgs, MidiCcDeleteArgs, MidiCcUpdateArgs,
    NoteAddArgs, NoteDeleteArgs, NoteQuantizeArgs, NoteUpdateArgs, ProjectCreateArgs,
    ProjectExportArchiveArgs, ProjectImportArchiveArgs, ProjectOpenArgs, ProjectQueryArgs,
    ProjectSaveArgs, ProjectUpdateArgs, SystemDescribeArgs, SystemNodeTypesArgs, TempoCreateArgs,
    TempoDeleteArgs, TempoUpdateArgs, TimeSigSetArgs, TrackCreateArgs, TrackDeleteArgs,
    TrackDuplicateArgs, TrackReorderArgs, TrackSendSetArgs, TrackUnfreezeArgs, TrackUpdateArgs,
    TransactionBatchArgs,
};
use crate::protocol::{CommandRoute as Route, CommandSpec, UndoPolicy as Undo};
use crate::registry::cmd_ids;
use crate::registry_catalog_automation::AUTOMATION_COMMANDS;
use crate::registry_catalog_group::DEVICE_AND_GROUP_COMMANDS;
use crate::registry_catalog_runtime::RUNTIME_COMMANDS;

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

const CORE_HEAD_COMMANDS: &[CommandSpec] = &[
    entry!(
        cmd_ids::SYSTEM_DESCRIBE,
        "aurtrack_system_describe",
        Route::Document,
        Undo::None,
        SystemDescribeArgs,
        "查询命令目录，支持前缀过滤、分页与按需展开参数 Schema"
    ),
    entry!(
        cmd_ids::SYSTEM_NODE_TYPES,
        "aurtrack_system_node_types",
        Route::Document,
        Undo::None,
        SystemNodeTypesArgs,
        "内省统一节点图原语目录，支持按分类与类型 ID 过滤"
    ),
    entry!(
        cmd_ids::SYSTEM_PROJECT_SCHEMA,
        "aurtrack_system_project_schema",
        Route::Document,
        Undo::None,
        EmptyArgs,
        "导出 Project 工程文档根 JSON Schema 契约"
    ),
    entry!(
        cmd_ids::PROJECT_CREATE,
        "aurtrack_project_create",
        Route::Document,
        Undo::None,
        ProjectCreateArgs,
        "创建包含全部内置透明节点组预设的新工程"
    ),
    entry!(
        cmd_ids::PROJECT_SUMMARY,
        "aurtrack_project_summary",
        Route::Document,
        Undo::None,
        EmptyArgs,
        "返回省 token 的工程全局紧凑摘要（不倾倒节点图与音符明细）"
    ),
    entry!(
        cmd_ids::PROJECT_QUERY,
        "aurtrack_project_query",
        Route::Document,
        Undo::None,
        ProjectQueryArgs,
        "按寻址路径与分页查询轨道、片段、总线、主总线设备、节点组、媒体素材、自动化通道、段落标记或速度/拍号事件"
    ),
    entry!(
        cmd_ids::PROJECT_UPDATE,
        "aurtrack_project_update",
        Route::Document,
        Undo::CoalesceByGesture,
        ProjectUpdateArgs,
        "更新工程名称、采样率、速度、拍号、长度、循环区间、自动交叉淡变或主总线参数"
    ),
    entry!(
        cmd_ids::PROJECT_SAVE,
        "aurtrack_project_save",
        Route::Document,
        Undo::None,
        ProjectSaveArgs,
        "静态校验并将当前工程原子保存到工程文件夹"
    ),
    entry!(
        cmd_ids::PROJECT_OPEN,
        "aurtrack_project_open",
        Route::Document,
        Undo::None,
        ProjectOpenArgs,
        "从工程文件夹加载并校验工程文档到当前会话"
    ),
    entry!(
        cmd_ids::PROJECT_EXPORT_ARCHIVE,
        "aurtrack_project_export_archive",
        Route::Document,
        Undo::None,
        ProjectExportArchiveArgs,
        "将工程文档与媒体素材打包导出为单文件 ZIP 归档（跳过缓存）"
    ),
    entry!(
        cmd_ids::PROJECT_IMPORT_ARCHIVE,
        "aurtrack_project_import_archive",
        Route::Document,
        Undo::None,
        ProjectImportArchiveArgs,
        "安全解包 ZIP 工程归档到目标文件夹并可选立即打开"
    ),
    entry!(
        cmd_ids::TRACK_CREATE,
        "aurtrack_track_create",
        Route::Document,
        Undo::Snapshot,
        TrackCreateArgs,
        "新建一条 MIDI 或音频轨道"
    ),
    entry!(
        cmd_ids::TRACK_DELETE,
        "aurtrack_track_delete",
        Route::Document,
        Undo::Snapshot,
        TrackDeleteArgs,
        "删除指定轨道及其包含的片段和设备链"
    ),
    entry!(
        cmd_ids::TRACK_UPDATE,
        "aurtrack_track_update",
        Route::Document,
        Undo::CoalesceByGesture,
        TrackUpdateArgs,
        "更新轨道名称、语义色标签、输出总线或混音通道参数（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::TRACK_DUPLICATE,
        "aurtrack_track_duplicate",
        Route::Document,
        Undo::Snapshot,
        TrackDuplicateArgs,
        "深拷贝指定轨道（含路由、标签色、设备链与可选片段）并紧接原轨道插入"
    ),
    entry!(
        cmd_ids::TRACK_REORDER,
        "aurtrack_track_reorder",
        Route::Document,
        Undo::Snapshot,
        TrackReorderArgs,
        "调整指定轨道在工程轨道列表中的排列顺序"
    ),
    entry!(
        cmd_ids::TRACK_SEND_SET,
        "aurtrack_track_send_set",
        Route::Document,
        Undo::CoalesceByGesture,
        TrackSendSetArgs,
        "设置、更新或移除轨道指向指定混音总线的发送路由"
    ),
    entry!(
        cmd_ids::TRACK_UNFREEZE,
        "aurtrack_track_unfreeze",
        Route::Document,
        Undo::Snapshot,
        TrackUnfreezeArgs,
        "解除指定轨道的冻结状态（保留预渲染素材以便撤销恢复）"
    ),
    entry!(
        cmd_ids::BUS_CREATE,
        "aurtrack_bus_create",
        Route::Document,
        Undo::Snapshot,
        BusCreateArgs,
        "新建一条辅助或子混音总线"
    ),
    entry!(
        cmd_ids::BUS_DELETE,
        "aurtrack_bus_delete",
        Route::Document,
        Undo::Snapshot,
        BusDeleteArgs,
        "删除自定义混音总线（可选将引用轨道与引用总线重定向回主总线）"
    ),
    entry!(
        cmd_ids::BUS_UPDATE,
        "aurtrack_bus_update",
        Route::Document,
        Undo::CoalesceByGesture,
        BusUpdateArgs,
        "更新混音总线输出路由或主总线与自定义总线的混音参数（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::BUS_SEND_SET,
        "aurtrack_bus_send_set",
        Route::Document,
        Undo::CoalesceByGesture,
        BusSendSetArgs,
        "设置、更新或移除自定义混音总线指向另一总线的发送路由"
    ),
];

const CORE_TAIL_COMMANDS: &[CommandSpec] = &[
    entry!(
        cmd_ids::CLIP_CREATE,
        "aurtrack_clip_create",
        Route::Document,
        Undo::Snapshot,
        ClipCreateArgs,
        "在指定轨道创建 MIDI 或音频片段"
    ),
    entry!(
        cmd_ids::CLIP_DELETE,
        "aurtrack_clip_delete",
        Route::Document,
        Undo::Snapshot,
        ClipDeleteArgs,
        "删除指定轨道上的单个片段"
    ),
    entry!(
        cmd_ids::CLIP_UPDATE,
        "aurtrack_clip_update",
        Route::Document,
        Undo::CoalesceByGesture,
        ClipUpdateArgs,
        "更新片段名称、时间范围、静音、循环或音频偏移、增益、淡入淡出、反向、倍速与移调参数"
    ),
    entry!(
        cmd_ids::CLIP_SPLIT,
        "aurtrack_clip_split",
        Route::Document,
        Undo::Snapshot,
        ClipSplitArgs,
        "在指定音乐刻处将 MIDI 或音频片段无损拆分为左右两段"
    ),
    entry!(
        cmd_ids::CLIP_DUPLICATE,
        "aurtrack_clip_duplicate",
        Route::Document,
        Undo::Snapshot,
        ClipDuplicateArgs,
        "深拷贝指定轨道上的 MIDI 或音频片段并自动重生成音符与表情事件标识"
    ),
    entry!(
        cmd_ids::NOTE_ADD,
        "aurtrack_note_add",
        Route::Document,
        Undo::Snapshot,
        NoteAddArgs,
        "向 MIDI 片段写入单条或批量音符数组"
    ),
    entry!(
        cmd_ids::NOTE_UPDATE,
        "aurtrack_note_update",
        Route::Document,
        Undo::CoalesceByGesture,
        NoteUpdateArgs,
        "更新指定 MIDI 音符的音高、起止刻或力度"
    ),
    entry!(
        cmd_ids::NOTE_DELETE,
        "aurtrack_note_delete",
        Route::Document,
        Undo::Snapshot,
        NoteDeleteArgs,
        "按单个 ID 或批量 ID 数组删除 MIDI 片段中的音符"
    ),
    entry!(
        cmd_ids::NOTE_QUANTIZE,
        "aurtrack_note_quantize",
        Route::Document,
        Undo::Snapshot,
        NoteQuantizeArgs,
        "按网格、强度、摇摆与人性化参数量化 MIDI 片段中的音符"
    ),
    entry!(
        cmd_ids::MIDI_CC_ADD,
        "aurtrack_midi_cc_add",
        Route::Document,
        Undo::Snapshot,
        MidiCcAddArgs,
        "向 MIDI 片段添加 CC 控制器或弯音表情事件"
    ),
    entry!(
        cmd_ids::MIDI_CC_UPDATE,
        "aurtrack_midi_cc_update",
        Route::Document,
        Undo::CoalesceByGesture,
        MidiCcUpdateArgs,
        "更新 MIDI 片段中指定表情事件的时间刻或数值（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::MIDI_CC_DELETE,
        "aurtrack_midi_cc_delete",
        Route::Document,
        Undo::Snapshot,
        MidiCcDeleteArgs,
        "按单个 ID 或批量 ID 数组删除 MIDI 片段中的表情事件"
    ),
    entry!(
        cmd_ids::MARKER_CREATE,
        "aurtrack_marker_create",
        Route::Document,
        Undo::Snapshot,
        MarkerCreateArgs,
        "在指定音乐刻新建工程时间线段落标记"
    ),
    entry!(
        cmd_ids::MARKER_UPDATE,
        "aurtrack_marker_update",
        Route::Document,
        Undo::CoalesceByGesture,
        MarkerUpdateArgs,
        "更新工程段落标记的名称、时间刻或语义标签色（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::MARKER_DELETE,
        "aurtrack_marker_delete",
        Route::Document,
        Undo::Snapshot,
        MarkerDeleteArgs,
        "删除指定的工程时间线段落标记"
    ),
    entry!(
        cmd_ids::TEMPO_CREATE,
        "aurtrack_tempo_create",
        Route::Document,
        Undo::Snapshot,
        TempoCreateArgs,
        "在指定音乐刻新建工程速度变更事件（支持阶跃与线性斜坡）"
    ),
    entry!(
        cmd_ids::TEMPO_UPDATE,
        "aurtrack_tempo_update",
        Route::Document,
        Undo::CoalesceByGesture,
        TempoUpdateArgs,
        "更新工程速度变更事件的时间刻、速度或过渡曲线（支持手势合并撤销）"
    ),
    entry!(
        cmd_ids::TEMPO_DELETE,
        "aurtrack_tempo_delete",
        Route::Document,
        Undo::Snapshot,
        TempoDeleteArgs,
        "按 ID 删除指定的工程速度变更事件"
    ),
    entry!(
        cmd_ids::TIMESIG_SET,
        "aurtrack_timesig_set",
        Route::Document,
        Undo::Snapshot,
        TimeSigSetArgs,
        "在指定音乐刻新增、原地更新或移除工程拍号变更事件"
    ),
    entry!(
        cmd_ids::HISTORY_UNDO,
        "aurtrack_history_undo",
        Route::Document,
        Undo::None,
        EmptyArgs,
        "撤销最近一次已提交的文档变更或事务"
    ),
    entry!(
        cmd_ids::HISTORY_REDO,
        "aurtrack_history_redo",
        Route::Document,
        Undo::None,
        EmptyArgs,
        "重做最近一次已撤销的文档变更或事务"
    ),
    entry!(
        cmd_ids::HISTORY_STATUS,
        "aurtrack_history_status",
        Route::Document,
        Undo::None,
        EmptyArgs,
        "查询当前撤销栈与重做栈深度及最近操作标签"
    ),
    entry!(
        cmd_ids::TRANSACTION_BATCH,
        "aurtrack_transaction_batch",
        Route::Document,
        Undo::Snapshot,
        TransactionBatchArgs,
        "原子执行多条文档命令并合并提交为单条撤销记录（任一条失败全量回滚）"
    ),
];

/// Aurtrack v1 统一静态命令目录（CLI、桌面端 IPC 与 MCP 的单一真相源）。
pub(crate) static COMMAND_REGISTRY: LazyLock<Vec<CommandSpec>> = LazyLock::new(|| {
    let mut all = Vec::with_capacity(
        CORE_HEAD_COMMANDS.len()
            + DEVICE_AND_GROUP_COMMANDS.len()
            + AUTOMATION_COMMANDS.len()
            + CORE_TAIL_COMMANDS.len()
            + RUNTIME_COMMANDS.len(),
    );
    all.extend_from_slice(CORE_HEAD_COMMANDS);
    all.extend_from_slice(DEVICE_AND_GROUP_COMMANDS);
    all.extend_from_slice(AUTOMATION_COMMANDS);
    all.extend_from_slice(CORE_TAIL_COMMANDS);
    all.extend_from_slice(RUNTIME_COMMANDS);
    all
});
