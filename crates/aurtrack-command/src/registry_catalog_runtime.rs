use schemars::schema::RootSchema;
use schemars::{JsonSchema, schema_for};

use crate::args::{
    ClipConsolidateArgs, ClipSliceTransientsArgs, EmptyArgs, ExtensionListArgs, ExtensionRunArgs,
    MediaImportArgs, MidiExportArgs, MidiImportArgs, PluginInspectArgs, PluginScanArgs,
    PresetExportArgs, PresetImportArgs, ProjectCreateFromTemplateArgs, ProjectTemplatesArgs,
    RecordStartArgs, RenderStemsArgs, RenderWavArgs, TrackFreezeArgs, TransportAuditionArgs,
    TransportMetronomeSetArgs, TransportPlayArgs, TransportSeekArgs, TransportStateArgs,
    TransportStopArgs,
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

/// 运行时路由命令目录（走带、录音、渲染、媒体与 MIDI 导入导出、冻结、插件与预设）。
pub(crate) const RUNTIME_COMMANDS: &[CommandSpec] = &[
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
        "离线渲染工程为立体声 WAV（支持位深、响度归一化与客观音频分析，运行时路由）"
    ),
    entry!(
        cmd_ids::RENDER_STEMS,
        "aurtrack_render_stems",
        Route::Runtime,
        Undo::None,
        RenderStemsArgs,
        "批量离线导出指定轨道、总线与主总线的分轨 WAV 文件（运行时路由）"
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
        cmd_ids::MIDI_IMPORT,
        "aurtrack_midi_import",
        Route::Runtime,
        Undo::None,
        MidiImportArgs,
        "导入标准 MIDI 文件（SMF）到新建或指定轨道（运行时路由）"
    ),
    entry!(
        cmd_ids::MIDI_EXPORT,
        "aurtrack_midi_export",
        Route::Runtime,
        Undo::None,
        MidiExportArgs,
        "将指定或全部非空 MIDI 轨道导出为标准 MIDI 文件（运行时路由）"
    ),
    entry!(
        cmd_ids::TRACK_FREEZE,
        "aurtrack_track_freeze",
        Route::Runtime,
        Undo::None,
        TrackFreezeArgs,
        "离线预渲染指定轨道并写入冻结快照状态（运行时路由）"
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
    entry!(
        cmd_ids::EXTENSION_LIST,
        "aurtrack_extension_list",
        Route::Runtime,
        Undo::None,
        ExtensionListArgs,
        "列出全部已发现的内置、用户与工程级扩展及其脱敏动作摘要（运行时路由）"
    ),
    entry!(
        cmd_ids::EXTENSION_RUN,
        "aurtrack_extension_run",
        Route::Runtime,
        Undo::None,
        ExtensionRunArgs,
        "按声明权限规划并原子事务执行指定扩展动作（运行时路由）"
    ),
    entry!(
        cmd_ids::CLIP_SLICE_TRANSIENTS,
        "aurtrack_clip_slice_transients",
        Route::Runtime,
        Undo::None,
        ClipSliceTransientsArgs,
        "检测音频片段瞬态并按灵敏度自动切分或提取 MIDI 节奏片段（运行时路由）"
    ),
    entry!(
        cmd_ids::CLIP_CONSOLIDATE,
        "aurtrack_clip_consolidate",
        Route::Runtime,
        Undo::Snapshot,
        ClipConsolidateArgs,
        "将指定轨道上的一个或多个片段并轨合并为单个新片段（运行时路由）"
    ),
    entry!(
        cmd_ids::PROJECT_TEMPLATES,
        "aurtrack_project_templates",
        Route::Runtime,
        Undo::None,
        ProjectTemplatesArgs,
        "列出全部可用的内置工程模板摘要目录（运行时路由）"
    ),
    entry!(
        cmd_ids::PROJECT_CREATE_FROM_TEMPLATE,
        "aurtrack_project_create_from_template",
        Route::Runtime,
        Undo::None,
        ProjectCreateFromTemplateArgs,
        "基于指定内置工程模板创建并初始化新工程（运行时路由）"
    ),
];
