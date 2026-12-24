use std::collections::BTreeMap;

use aurtrack_core::{
    BusId, ClipId, GroupId, MidiPitch, NodeId, SampleRate, Tick, TrackId, Velocity,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::default_true;

/// `transport.play` 参数（运行时路由）：从当前位置或指定音乐刻启动实时回放。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportPlayArgs {
    /// 可选起播位置（960 PPQ 音乐刻）；缺省从当前播放头继续播放。
    #[serde(default)]
    pub from_tick: Option<Tick>,
}

/// `transport.stop` 参数（运行时路由）：停止回放并可选将播放头复位。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportStopArgs {
    /// 为 `true` 时将播放头复位至工程起点（或循环起点），默认 `false`。
    #[serde(default)]
    pub rewind: bool,
}

/// `transport.seek` 参数（运行时路由）：将实时回放播放头定位到指定音乐刻。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportSeekArgs {
    /// 目标音乐刻（960 PPQ，非负）。
    pub tick: Tick,
}

/// `transport.state` 参数（运行时路由）：查询当前回放状态、播放头位置与实时表头电平。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportStateArgs {}

/// `transport.audition` 参数（运行时路由）：在指定 MIDI 轨道上即时试听单个音符。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportAuditionArgs {
    pub track_id: TrackId,
    pub pitch: MidiPitch,
    /// 可选演奏力度（0.0..=1.0），缺省为 `0.8`。
    #[serde(default)]
    pub velocity: Option<Velocity>,
    /// 可选持续音乐刻数（960 PPQ），缺省为 `480`（八分音符）。
    #[serde(default)]
    pub duration_ticks: Option<Tick>,
}

/// `transport.metronome_set` 参数（运行时路由）：局部更新节拍器开关状态与输出增益。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportMetronomeSetArgs {
    /// 可选是否启用节拍器；缺省保持当前开关状态不变。
    #[serde(default)]
    pub enabled: Option<bool>,
    /// 可选节拍器输出增益；缺省保持当前增益不变。
    #[serde(default)]
    pub gain: Option<f32>,
}

/// `record.start` 参数（运行时路由）：在指定轨道启动录音并可选配置预备拍与输入设备。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordStartArgs {
    /// 目标录音轨道 ID。
    pub track_id: TrackId,
    /// 可选预备拍小节数（`0..=4`）；缺省为 `0`（不播放预备拍）。
    #[serde(default)]
    #[schemars(range(min = 0, max = 4))]
    pub count_in_bars: Option<u32>,
    /// 可选输入设备名称或标识；缺省使用系统默认输入设备。
    #[serde(default)]
    pub input_device: Option<String>,
}

/// `render.wav` 参数（运行时路由）：离线渲染立体声 WAV 并可选附带客观音频分析报告。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderWavArgs {
    /// 输出 WAV 文件路径。
    pub output_path: String,
    /// 可选渲染起始音乐刻；缺省为 `0`。
    #[serde(default)]
    pub start_tick: Option<Tick>,
    /// 可选渲染结束音乐刻；缺省为工程总音乐刻数。
    #[serde(default)]
    pub end_tick: Option<Tick>,
    /// 可选覆盖渲染采样率；缺省沿用工程采样率。
    #[serde(default)]
    pub sample_rate: Option<SampleRate>,
    /// 可选输出位深（`"i16"` | `"i24"` | `"f32"`）；缺省为 `"i16"`。
    #[serde(default)]
    pub bit_depth: Option<String>,
    /// 可选归一化模式（`"none"` | `"peak"` | `"lufs"`）；缺省为 `"none"`。
    #[serde(default)]
    pub normalize_mode: Option<String>,
    /// 可选归一化目标电平（dBFS 或 LUFS）。
    #[serde(default)]
    pub normalize_target_db: Option<f64>,
    /// 是否计算并返回 RMS、峰值、波峰因数、削波计数与频带能量分析；默认 `true`。
    #[serde(default = "default_true")]
    pub analyze: bool,
}

/// `render.stems` 参数（运行时路由）：批量离线导出指定轨道、总线与主总线的分轨 WAV 文件。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderStemsArgs {
    /// 分轨 WAV 输出目录路径。
    pub output_dir: String,
    /// 待导出的轨道 ID 列表（空列表且未指定总线与主总线时由运行时按默认策略导出）。
    #[serde(default)]
    pub track_ids: Vec<TrackId>,
    /// 待导出的自定义总线 ID 列表。
    #[serde(default)]
    pub bus_ids: Vec<BusId>,
    /// 是否一并导出主总线混音分轨；默认 `false`。
    #[serde(default)]
    pub include_master: bool,
    /// 是否推子前导出（跳过目标通道自身推子增益与声像）；默认 `false`。
    #[serde(default)]
    pub pre_fader: bool,
    /// 可选渲染起始音乐刻；缺省为 `0`。
    #[serde(default)]
    pub start_tick: Option<Tick>,
    /// 可选渲染结束音乐刻；缺省为工程总音乐刻数。
    #[serde(default)]
    pub end_tick: Option<Tick>,
    /// 可选覆盖渲染采样率；缺省沿用工程采样率。
    #[serde(default)]
    pub sample_rate: Option<SampleRate>,
    /// 可选输出位深（`"i16"` | `"i24"` | `"f32"`）；缺省为 `"i16"`。
    #[serde(default)]
    pub bit_depth: Option<String>,
    /// 可选归一化模式（`"none"` | `"peak"` | `"lufs"`）；缺省为 `"none"`。
    #[serde(default)]
    pub normalize_mode: Option<String>,
    /// 可选归一化目标电平（dBFS 或 LUFS）。
    #[serde(default)]
    pub normalize_target_db: Option<f64>,
    /// 是否为每条分轨计算客观音频分析；默认 `true`。
    #[serde(default = "default_true")]
    pub analyze: bool,
}

/// `media.import` 参数（运行时路由）：解码外部音频文件、按 `blake3` 去重落盘并登记为工程素材。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MediaImportArgs {
    /// 源音频文件本地路径（WAV/FLAC/MP3）。
    pub source_path: String,
    /// 可选素材显示名；缺省取源文件名。
    #[serde(default)]
    pub name: Option<String>,
}

/// `plugin.scan` 参数（运行时路由）：通过隔离扫描子进程发现可用 CLAP 插件。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginScanArgs {
    /// 可选附加 CLAP 插件扫描目录；缺省扫描系统标准路径。
    #[serde(default)]
    pub search_paths: Vec<String>,
}

/// `plugin.inspect` 参数（运行时路由）：隔离探测指定 CLAP 插件的端口与参数目录。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginInspectArgs {
    /// `.clap` 插件文件路径。
    pub plugin_path: String,
    /// 可选包内稳定插件 ID（单文件包含多个插件时用于精确指定）。
    #[serde(default)]
    pub plugin_id: Option<String>,
}

/// `preset.export` 参数（运行时路由）：将节点组打包导出为便携预设归档，并可选附带设备槽默认值与采样素材。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresetExportArgs {
    /// 待导出的工程节点组 ID。
    pub group_id: GroupId,
    /// 输出预设归档文件路径。
    pub output_path: String,
    /// 可选设备槽 ID；提供时复制其当前 `params`、`polyphony` 与 `asset_ref` 作为默认值。
    #[serde(default)]
    pub device_id: Option<NodeId>,
    /// 可选预设显示名称；缺省沿用节点组名称。
    #[serde(default)]
    pub name: Option<String>,
    /// 可选预设描述文本。
    #[serde(default)]
    pub description: Option<String>,
    /// 可选预设作者信息。
    #[serde(default)]
    pub author: Option<String>,
    /// 可选预设分类标签列表。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 是否将关联采样音频素材一并打包进归档；默认 `true`。
    #[serde(default = "default_true")]
    pub include_samples: bool,
    /// 可选自定义 UI 布局 JSON 字符串。
    #[serde(default)]
    pub ui_layout_json: Option<String>,
}

/// `preset.import` 参数（运行时路由）：从预设归档导入节点组到当前工程，并可选立即挂载到指定轨道或总线。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresetImportArgs {
    /// 待导入的预设归档文件路径。
    pub archive_path: String,
    /// 可选挂载目标 ID（轨道 ID 或混音总线 ID）；提供时立即挂载导入的节点组。
    #[serde(default)]
    pub mount_target_id: Option<String>,
}

/// `midi.import` 参数（运行时路由）：导入标准 MIDI 文件（SMF）到新建或指定轨道。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MidiImportArgs {
    /// 源 MIDI 文件本地路径。
    pub path: String,
    /// 可选目标 MIDI 轨道 ID；缺省时按 MIDI 轨道自动新建。
    #[serde(default)]
    pub target_track_id: Option<TrackId>,
    /// 是否在导入空工程或按需应用 MIDI 文件的初始速度与拍号；默认 `true`。
    #[serde(default = "default_true")]
    pub apply_tempo: bool,
    /// 可选导入起始音乐刻（960 PPQ）；缺省为 `Tick::ZERO`。
    #[serde(default)]
    pub start_tick: Option<Tick>,
}

/// `midi.export` 参数（运行时路由）：将指定或全部非空 MIDI 轨道导出为标准 MIDI 文件（SMF）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MidiExportArgs {
    /// 输出 MIDI 文件路径。
    pub output_path: String,
    /// 可选待导出 MIDI 轨道 ID；缺省时导出全部非空 MIDI 轨道。
    #[serde(default)]
    pub track_id: Option<TrackId>,
}

/// `track.freeze` 参数（运行时路由）：离线预渲染指定轨道并写入冻结快照状态。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackFreezeArgs {
    /// 目标轨道 ID。
    pub track_id: TrackId,
    /// 可选尾音渲染时长（秒，范围 `0.0..=30.0`）；缺省为 `2.0`。
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 30.0))]
    pub tail_seconds: Option<f64>,
}

/// `extension.list` 参数（运行时路由）：列举全部已发现的内置、用户与工程级扩展清单摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionListArgs {}

/// `extension.run` 参数（运行时路由）：按权限约束规划并执行指定扩展动作。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionRunArgs {
    /// 目标扩展稳定标识（如 `"builtin.mastering_chain"`）。
    pub extension_id: String,
    /// 目标扩展内声明的动作标识（如 `"apply_mastering_chain"`）。
    pub action_id: String,
    /// 可选动作参数键值表（由扩展清单参数规范校验并补齐默认值）。
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
    /// 可选编辑器当前选中的轨道 ID，供扩展上下文读取。
    #[serde(default)]
    pub selected_track_id: Option<TrackId>,
    /// 可选编辑器当前选中的总线 ID，供扩展上下文读取。
    #[serde(default)]
    pub selected_bus_id: Option<BusId>,
    /// 可选播放头音乐刻位置，供扩展上下文读取。
    #[serde(default)]
    pub playhead_tick: Option<Tick>,
}

/// `clip.slice_transients` 参数（运行时路由）：检测音频片段瞬态并按灵敏度切分或生成 MIDI 节奏片段。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipSliceTransientsArgs {
    /// 目标音频轨道 ID。
    pub track_id: TrackId,
    /// 目标音频片段 ID。
    pub clip_id: ClipId,
    /// 可选瞬态检测灵敏度（越高越容易触发切点）。
    #[serde(default)]
    pub sensitivity: Option<f32>,
    /// 可选相邻瞬态最小时间间隔（毫秒）。
    #[serde(default)]
    pub min_gap_ms: Option<f64>,
    /// 可选切分模式（`"split_clips"` 或 `"create_midi_groove"`，缺省 `"split_clips"`）。
    #[serde(default)]
    pub mode: Option<String>,
}

/// `clip.consolidate` 参数（运行时路由）：将指定轨道上的一个或多个片段并轨合并为单个新片段。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipConsolidateArgs {
    /// 目标轨道 ID。
    pub track_id: TrackId,
    /// 待并轨合并的源片段 ID 列表（不能为空）。
    #[schemars(length(min = 1))]
    pub clip_ids: Vec<ClipId>,
    /// 可选并轨后新片段名称；缺省由运行时自动命名。
    #[serde(default)]
    pub name: Option<String>,
}

/// `project.templates` 参数（运行时路由）：列出全部可用内置工程模板摘要目录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectTemplatesArgs {}

/// `project.create_from_template` 参数（运行时路由）：基于指定内置工程模板创建并初始化新工程。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreateFromTemplateArgs {
    /// 目标内置工程模板稳定标识。
    pub template_id: String,
    /// 可选覆盖新工程显示名称；缺省沿用模板默认工程名。
    #[serde(default)]
    pub name: Option<String>,
}
