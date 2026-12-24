use aurtrack_core::{SampleRate, Tempo, Tick, TimeSignature};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{MixerPatch, default_true};

/// `project.create` 参数：创建包含内置透明预设节点组的新工程。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreateArgs {
    pub name: String,
    #[serde(default)]
    pub sample_rate: Option<SampleRate>,
    #[serde(default)]
    pub tempo: Option<Tempo>,
    #[serde(default)]
    pub time_signature: Option<TimeSignature>,
    #[serde(default)]
    pub length_bars: Option<u32>,
}

/// `project.query` 参数：按路径精确定位并分页查询工程子结构，避免一次性倾倒整棵文档。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectQueryArgs {
    /// 支持路径：`/tracks`、`/tracks/{id}`、`/tracks/{id}/clips`、`/tracks/{id}/clips/{cid}`、
    /// `/buses`、`/buses/{id}`、`/master_devices`、`/master_devices/{id}`、
    /// `/groups`、`/groups/{gid}`、`/assets`、`/assets/{aid}`、
    /// `/automation`、`/automation/{id}`、`/markers`、`/markers/{id}`、
    /// `/tempo_events`、`/tempo_events/{id}`、`/time_sig_events`、`/time_sig_events/{id}`。
    pub path: String,
    /// 列表或 MIDI 音符分页起始偏移，默认 `0`。
    #[serde(default)]
    pub offset: usize,
    /// 分页返回上限（默认 50，最大 500）。
    #[serde(default)]
    pub limit: Option<usize>,
    /// 查询单个轨道等对象时是否展开子元素细节；默认 `false` 以节省 token。
    #[serde(default)]
    pub detailed: bool,
}

/// `project.update` 参数：更新工程级元信息、时间参数、循环区间与主总线混音参数。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectUpdateArgs {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub sample_rate: Option<SampleRate>,
    #[serde(default)]
    pub tempo: Option<Tempo>,
    #[serde(default)]
    pub time_signature: Option<TimeSignature>,
    #[serde(default)]
    pub length_bars: Option<u32>,
    #[serde(default)]
    pub loop_enabled: Option<bool>,
    #[serde(default)]
    pub loop_start: Option<Tick>,
    #[serde(default)]
    pub loop_end: Option<Tick>,
    /// 同轨音频片段重叠时是否自动建立交叉淡变。
    #[serde(default)]
    pub auto_crossfade: Option<bool>,
    #[serde(default)]
    pub master: Option<MixerPatch>,
}

/// `project.save` 参数：将当前工程原子保存为标准工程文件夹。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectSaveArgs {
    /// 目标工程目录路径；缺省时沿用当前会话关联的 `project_dir`。
    #[serde(default)]
    pub dir: Option<String>,
}

/// `project.open` 参数：从工程文件夹加载并校验 `project.json`。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectOpenArgs {
    /// 包含 `project.json` 的工程文件夹路径。
    pub dir: String,
}

/// `project.export_archive` 参数：将工程文件夹打包为单文件 ZIP 归档（自动跳过 `cache/`）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectExportArchiveArgs {
    /// 输出 ZIP 归档文件路径。
    pub archive_path: String,
    /// 可选源工程目录；缺省时使用当前会话关联的 `project_dir` 并先保存内存工程。
    #[serde(default)]
    pub project_dir: Option<String>,
}

/// `project.import_archive` 参数：安全解包 ZIP 工程归档到目标文件夹并校验合法性。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectImportArchiveArgs {
    /// 待导入的 ZIP 归档文件路径。
    pub archive_path: String,
    /// 解包目标工程文件夹路径。
    pub target_dir: String,
    /// 解包成功后是否立即在当前会话打开该工程，默认 `true`。
    #[serde(default = "default_true")]
    pub open: bool,
}
