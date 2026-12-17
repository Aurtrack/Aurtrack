use std::sync::LazyLock;

use schemars::schema::RootSchema;
use schemars::{JsonSchema, schema_for};

use crate::args::{
    BusCreateArgs, BusDeleteArgs, BusUpdateArgs, ClipCreateArgs, ClipDeleteArgs, ClipUpdateArgs,
    EmptyArgs, MediaImportArgs, NoteAddArgs, NoteDeleteArgs, NoteUpdateArgs, PluginInspectArgs,
    PluginScanArgs, PresetExportArgs, PresetImportArgs, ProjectCreateArgs,
    ProjectExportArchiveArgs, ProjectImportArchiveArgs, ProjectOpenArgs, ProjectQueryArgs,
    ProjectSaveArgs, ProjectUpdateArgs, RecordStartArgs, RenderWavArgs, SystemDescribeArgs,
    SystemNodeTypesArgs, TrackCreateArgs, TrackDeleteArgs, TrackSendSetArgs, TrackUpdateArgs,
    TransactionBatchArgs, TransportAuditionArgs, TransportMetronomeSetArgs, TransportPlayArgs,
    TransportSeekArgs, TransportStateArgs, TransportStopArgs,
};
use crate::protocol::{CommandRoute as Route, CommandSpec, UndoPolicy as Undo};
use crate::registry::cmd_ids;
use crate::registry_catalog_automation::AUTOMATION_COMMANDS;
use crate::registry_catalog_group::DEVICE_AND_GROUP_COMMANDS;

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
        "按寻址路径与分页查询轨道、片段、总线、节点组、媒体素材或自动化通道"
    ),
    entry!(
        cmd_ids::PROJECT_UPDATE,
        "aurtrack_project_update",
        Route::Document,
        Undo::CoalesceByGesture,
        ProjectUpdateArgs,
        "更新工程名称、采样率、速度、拍号、长度、循环区间或主总线参数"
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
        "更新轨道名称、输出总线或混音通道参数（支持手势合并撤销）"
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
        "删除自定义混音总线（可选将引用轨道重定向回主总线）"
    ),
    entry!(
        cmd_ids::BUS_UPDATE,
        "aurtrack_bus_update",
        Route::Document,
        Undo::CoalesceByGesture,
        BusUpdateArgs,
        "更新混音总线或主总线的名称与混音参数（支持手势合并撤销）"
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
        "更新片段名称、时间范围或音频偏移增益"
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
    entry!(
        cmd_ids::TRANSPORT_PLAY,
        "aurtrack_transport_play",
        Route::Runtime,
        Undo::None,
        TransportPlayArgs,
        "启动实时音频引擎播放（运行时路由）"
    ),
    entry!(
        cmd_ids::TRANSPORT_STOP,
        "aurtrack_transport_stop",
        Route::Runtime,
        Undo::None,
        TransportStopArgs,
        "停止实时音频引擎播放并可选复位播放头（运行时路由）"
    ),
    entry!(
        cmd_ids::TRANSPORT_SEEK,
        "aurtrack_transport_seek",
        Route::Runtime,
        Undo::None,
        TransportSeekArgs,
        "将播放头定位到指定 960 PPQ 音乐刻（运行时路由）"
    ),
    entry!(
        cmd_ids::TRANSPORT_STATE,
        "aurtrack_transport_state",
        Route::Runtime,
        Undo::None,
        TransportStateArgs,
        "读取当前走带状态、播放头位置与实时电平表头（运行时路由）"
    ),
    entry!(
        cmd_ids::TRANSPORT_AUDITION,
        "aurtrack_transport_audition",
        Route::Runtime,
        Undo::None,
        TransportAuditionArgs,
        "在指定 MIDI 轨道上即时试听单个音符（运行时路由）"
    ),
    entry!(
        cmd_ids::TRANSPORT_METRONOME_SET,
        "aurtrack_transport_metronome_set",
        Route::Runtime,
        Undo::None,
        TransportMetronomeSetArgs,
        "设置实时节拍器开关状态或输出增益（运行时路由）"
    ),
    entry!(
        cmd_ids::RECORD_START,
        "aurtrack_record_start",
        Route::Runtime,
        Undo::None,
        RecordStartArgs,
        "在指定轨道启动录音并可选设置预备拍与输入设备（运行时路由）"
    ),
    entry!(
        cmd_ids::RECORD_STOP,
        "aurtrack_record_stop",
        Route::Runtime,
        Undo::None,
        EmptyArgs,
        "停止当前实时录音（运行时路由）"
    ),
    entry!(
        cmd_ids::RECORD_STATE,
        "aurtrack_record_state",
        Route::Runtime,
        Undo::None,
        EmptyArgs,
        "读取当前录音状态与目标轨道信息（运行时路由）"
    ),
    entry!(
        cmd_ids::RENDER_WAV,
        "aurtrack_render_wav",
        Route::Runtime,
        Undo::None,
        RenderWavArgs,
        "离线渲染工程为立体声 WAV 并可选附带客观音频分析（运行时路由）"
    ),
    entry!(
        cmd_ids::MEDIA_IMPORT,
        "aurtrack_media_import",
        Route::Runtime,
        Undo::Snapshot,
        MediaImportArgs,
        "解码外部音频文件、按 blake3 去重入库并登记到工程（运行时路由）"
    ),
    entry!(
        cmd_ids::PLUGIN_SCAN,
        "aurtrack_plugin_scan",
        Route::Runtime,
        Undo::None,
        PluginScanArgs,
        "通过隔离扫描子进程发现可用第三方 CLAP 插件（运行时路由）"
    ),
    entry!(
        cmd_ids::PLUGIN_INSPECT,
        "aurtrack_plugin_inspect",
        Route::Runtime,
        Undo::None,
        PluginInspectArgs,
        "隔离探测指定 CLAP 插件的端口与参数目录（运行时路由）"
    ),
    entry!(
        cmd_ids::PRESET_EXPORT,
        "aurtrack_preset_export",
        Route::Runtime,
        Undo::None,
        PresetExportArgs,
        "将节点组及可选设备槽默认值与采样素材打包导出为预设归档（运行时路由）"
    ),
    entry!(
        cmd_ids::PRESET_IMPORT,
        "aurtrack_preset_import",
        Route::Runtime,
        Undo::None,
        PresetImportArgs,
        "导入预设归档节点组到当前工程并可选立即挂载到轨道或总线（运行时路由）"
    ),
];

/// Aurtrack v1 统一静态命令目录（CLI、桌面端 IPC 与 MCP 的单一真相源）。
pub(crate) static COMMAND_REGISTRY: LazyLock<Vec<CommandSpec>> = LazyLock::new(|| {
    let mut all = Vec::with_capacity(
        CORE_HEAD_COMMANDS.len()
            + DEVICE_AND_GROUP_COMMANDS.len()
            + AUTOMATION_COMMANDS.len()
            + CORE_TAIL_COMMANDS.len(),
    );
    all.extend_from_slice(CORE_HEAD_COMMANDS);
    all.extend_from_slice(DEVICE_AND_GROUP_COMMANDS);
    all.extend_from_slice(AUTOMATION_COMMANDS);
    all.extend_from_slice(CORE_TAIL_COMMANDS);
    all
});
