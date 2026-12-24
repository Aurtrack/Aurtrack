pub mod automation;
pub mod clip;
pub mod device;
pub mod group;
pub mod marker;
pub mod midi_cc;
pub mod project;
pub mod runtime;
pub mod tempo;
pub mod track;

use aurtrack_core::{Gain, Pan};
use aurtrack_graph::NodeCategory;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub use self::automation::{
    AutomationLaneCreateArgs, AutomationLaneDeleteArgs, AutomationLaneSetEnabledArgs,
    AutomationPointAddArgs, AutomationPointDeleteArgs, AutomationPointInput,
    AutomationPointUpdateArgs,
};
pub use self::clip::{
    ClipCreateArgs, ClipDeleteArgs, ClipDuplicateArgs, ClipSplitArgs, ClipUpdateArgs, NoteAddArgs,
    NoteDeleteArgs, NoteInput, NoteQuantizeArgs, NoteUpdateArgs,
};
pub use self::device::{
    DeviceAddClapArgs, DeviceAddGroupArgs, DeviceRebindGroupArgs, DeviceRemoveArgs,
    DeviceReorderArgs, DeviceSetBypassArgs, DeviceSetParamArgs, DeviceSetPolyphonyArgs,
    DeviceSetSidechainArgs,
};
pub use self::group::{
    GroupAddNodeArgs, GroupAddRepeatZoneArgs, GroupConnectArgs, GroupDisconnectArgs,
    GroupDuplicateArgs, GroupDuplicateNodesArgs, GroupRemoveNodesArgs, GroupResetBuiltinArgs,
    GroupSetConnectionMutedArgs, GroupSetGraphArgs, GroupSetInterfaceArgs, GroupSetNodeBypassArgs,
    GroupSetNodeParamArgs, GroupUnwrapNodeArgs, GroupWrapSelectionArgs,
};
pub use self::marker::{MarkerCreateArgs, MarkerDeleteArgs, MarkerUpdateArgs};
pub use self::midi_cc::{MidiCcAddArgs, MidiCcDeleteArgs, MidiCcUpdateArgs};
pub use self::project::{
    ProjectCreateArgs, ProjectExportArchiveArgs, ProjectImportArchiveArgs, ProjectOpenArgs,
    ProjectQueryArgs, ProjectSaveArgs, ProjectUpdateArgs,
};
pub use self::runtime::{
    ClipConsolidateArgs, ClipSliceTransientsArgs, ExtensionListArgs, ExtensionRunArgs,
    MediaImportArgs, MidiExportArgs, MidiImportArgs, PluginInspectArgs, PluginScanArgs,
    PresetExportArgs, PresetImportArgs, ProjectCreateFromTemplateArgs, ProjectTemplatesArgs,
    RecordStartArgs, RenderStemsArgs, RenderWavArgs, TrackFreezeArgs, TransportAuditionArgs,
    TransportMetronomeSetArgs, TransportPlayArgs, TransportSeekArgs, TransportStateArgs,
    TransportStopArgs,
};
pub use self::tempo::{TempoCreateArgs, TempoDeleteArgs, TempoUpdateArgs, TimeSigSetArgs};
pub use self::track::{
    BusCreateArgs, BusDeleteArgs, BusSendSetArgs, BusUpdateArgs, TrackCreateArgs, TrackDeleteArgs,
    TrackDuplicateArgs, TrackReorderArgs, TrackSendSetArgs, TrackUnfreezeArgs, TrackUpdateArgs,
};

pub(super) const fn default_true() -> bool {
    true
}

fn default_json_object() -> Value {
    Value::Object(Map::new())
}

/// 无参数命令的标准对象入参（使用花括号结构体以确保 JSON Schema 顶层为 `object`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyArgs {}

/// 混音通道局部更新补丁，仅覆盖显式提供的字段。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MixerPatch {
    #[serde(default)]
    pub gain: Option<Gain>,
    #[serde(default)]
    pub pan: Option<Pan>,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub solo: Option<bool>,
}

/// `system.describe` 参数：按前缀或精确标识检索命令目录，默认不展开 Schema 以节省 token。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SystemDescribeArgs {
    /// 按命令 ID 前缀过滤（例如 `"track."`、`"device."`）。
    #[serde(default)]
    pub prefix: Option<String>,
    /// 按精确命令 ID 或 MCP 工具名查询单条命令。
    #[serde(default)]
    pub id: Option<String>,
    /// 是否附带 `schemars` 自动生成的完整参数 JSON Schema；默认 `false`。
    #[serde(default)]
    pub include_schema: bool,
    /// 分页起始偏移，默认 `0`。
    #[serde(default)]
    pub offset: usize,
    /// 分页返回上限（默认 50，最大 200）。
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `system.node_types` 参数：按分类或类型 ID 内省统一节点原语目录。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SystemNodeTypesArgs {
    /// 按节点功能分类过滤（例如 `"oscillator"`、`"filter"`、`"math"`）。
    #[serde(default)]
    pub category: Option<NodeCategory>,
    /// 按精确节点 `type_id` 查询单个节点规范。
    #[serde(default)]
    pub type_id: Option<String>,
    /// 是否包含完整输入/输出端口元数据；默认 `true`。
    #[serde(default = "default_true")]
    pub include_ports: bool,
    /// 分页起始偏移，默认 `0`。
    #[serde(default)]
    pub offset: usize,
    /// 分页返回上限（默认 50，最大 200）。
    #[serde(default)]
    pub limit: Option<usize>,
}

impl Default for SystemNodeTypesArgs {
    fn default() -> Self {
        Self {
            category: None,
            type_id: None,
            include_ports: true,
            offset: 0,
            limit: None,
        }
    }
}

/// `transaction.batch` 内的单条子命令项。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchCommandItem {
    pub cmd: String,
    #[serde(default = "default_json_object")]
    pub args: Value,
}

/// `transaction.batch` 参数：按顺序原子执行多条文档命令并合并为单条撤销记录。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransactionBatchArgs {
    /// 待原子执行的子命令列表（不能为空，且不允许嵌套运行时、历史或持久化命令）。
    pub commands: Vec<BatchCommandItem>,
    /// 可选事务摘要标签，记录在撤销栈中便于审阅。
    #[serde(default)]
    pub label: Option<String>,
}
