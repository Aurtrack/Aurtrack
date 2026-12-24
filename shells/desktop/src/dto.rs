//! 桌面壳与前端 WebView 之间的 Specta 强类型 DTO 与事件契约。
//!
//! 所有数值字段刻意避免 `i64` / `u64` / `usize`，确保生成的 TypeScript 全部映射为原生 `number`，
//! 彻底消除前端 `bigint` 互操作摩擦。

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

/// 轨道、总线或主输出的混音通道快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct MixerDto {
    pub gain: f32,
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
}

/// 轨道或总线指向指定混音总线的发送路由快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct BusSendDto {
    pub target_bus_id: String,
    pub gain: f32,
    pub pre_fader: bool,
}

/// 设备槽上单条已覆盖参数的数值记录。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct DeviceParamOverrideDto {
    pub id: u32,
    pub value: f64,
}

/// 设备槽绑定的外部侧链调制输入源快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SidechainSourceDto {
    /// `"track"` 或 `"bus"`。
    pub kind: String,
    pub id: String,
    pub pre_fader: bool,
}

/// 轨道或总线设备链上的单个处理槽位快照（统一透明节点组与 CLAP 插件）。
#[allow(clippy::struct_excessive_bools)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct DeviceSlotDto {
    pub id: String,
    /// `"node_group"` 或 `"clap_plugin"`。
    pub kind: String,
    pub name: String,
    pub bypassed: bool,
    pub group_id: Option<String>,
    pub polyphony: Option<u32>,
    pub plugin_path: Option<String>,
    pub plugin_id: Option<String>,
    pub has_gui: bool,
    pub gui_open: bool,
    pub params: Vec<DeviceParamOverrideDto>,
    pub sidechain_source: Option<SidechainSourceDto>,
    pub has_sidechain_input: bool,
}

/// MIDI 片段中的单条音符快照（时间单位为 960 PPQ 相对刻）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct NoteDto {
    pub id: String,
    pub pitch: u32,
    pub start_tick: f64,
    pub duration_tick: f64,
    pub velocity: f32,
}

/// MIDI 片段中的单个 CC / 弯音表情事件快照（时间单位为 960 PPQ 相对刻）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct MidiExpressionDto {
    pub id: String,
    pub tick: f64,
    /// `"cc"` 或 `"pitch_bend"`。
    pub kind: String,
    pub controller: Option<u8>,
    pub value: f32,
}

/// 时间线上的单个 MIDI 或音频片段快照。
#[allow(clippy::struct_excessive_bools)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ClipDto {
    pub id: String,
    pub name: String,
    /// `"midi"` 或 `"audio"`。
    pub kind: String,
    pub start_tick: f64,
    pub duration_tick: f64,
    pub muted: bool,
    pub loop_enabled: bool,
    pub loop_length_tick: Option<f64>,
    pub notes: Vec<NoteDto>,
    pub cc_events: Vec<MidiExpressionDto>,
    pub asset_id: Option<String>,
    pub source_offset_frames: Option<f64>,
    pub gain: Option<f32>,
    pub fade_in_frames: Option<f64>,
    pub fade_out_frames: Option<f64>,
    pub fade_in_curve: Option<String>,
    pub fade_out_curve: Option<String>,
    pub reversed: bool,
    pub playback_rate: f64,
    pub pitch_semitones: f64,
    pub preserve_pitch: bool,
}

/// 音轨快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct TrackDto {
    pub id: String,
    pub name: String,
    /// `"midi"` 或 `"audio"`。
    pub kind: String,
    pub color: Option<String>,
    pub mixer: MixerDto,
    /// `None` 表示默认直连主总线 `"bus-master"`；`Some` 表示路由到自定义辅助/子混音总线。
    pub output_bus_id: Option<String>,
    pub sends: Vec<BusSendDto>,
    pub devices: Vec<DeviceSlotDto>,
    pub clips: Vec<ClipDto>,
    pub frozen: bool,
    pub freeze_frames: Option<f64>,
}

/// 自定义辅助/子混音总线快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct BusDto {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub mixer: MixerDto,
    /// 输出目标总线 ID（默认为主总线 `"bus-master"`，或指向其他自定义子混音总线）。
    pub output_bus_id: String,
    pub sends: Vec<BusSendDto>,
    pub devices: Vec<DeviceSlotDto>,
}

/// 工程登记的音频媒体素材元数据快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct AssetDto {
    pub id: String,
    pub name: String,
    pub relative_path: String,
    pub blake3: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub frames: f64,
}

/// 工程节点组库中的节点组摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct GroupSummaryDto {
    pub id: String,
    pub name: String,
    pub description: String,
    pub node_count: u32,
    pub is_instrument: bool,
    pub is_builtin: bool,
}

/// 自动化通道绑定的工程参数目标快照（扁平化结构，与 `AutomationTarget` 一一对应）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AutomationTargetDto {
    /// 目标种类：`"track_gain"` | `"track_pan"` | `"track_mute"` | `"track_send_gain"` |
    /// `"bus_gain"` | `"bus_pan"` | `"bus_mute"` | `"bus_send_gain"` |
    /// `"master_gain"` | `"master_pan"` | `"device_param"`。
    pub kind: String,
    pub track_id: Option<String>,
    pub bus_id: Option<String>,
    pub target_bus_id: Option<String>,
    pub device_id: Option<String>,
    pub param_key: Option<String>,
}

/// 自动化通道上的单个控制点快照（时间单位为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct AutomationPointDto {
    pub id: String,
    pub tick: f64,
    pub value: f64,
    /// 插值曲线形态：`"linear"` | `"step"` | `"smooth"`。
    pub curve: String,
}

/// 针对单一参数目标的时间线自动化通道快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct AutomationLaneDto {
    pub id: String,
    pub target: AutomationTargetDto,
    pub label: String,
    /// 数值语义类别：`"gain"` | `"pan"` | `"mute"` | `"param"`。
    pub value_kind: String,
    pub min: f64,
    pub max: f64,
    pub unit: String,
    pub enabled: bool,
    pub points: Vec<AutomationPointDto>,
}

/// 工程时间线段落标记快照（时间单位为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct MarkerDto {
    pub id: String,
    pub name: String,
    pub tick: f64,
    pub color: Option<String>,
}

/// 工程时间线速度变更事件快照（时间单位为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct TempoEventDto {
    pub id: String,
    pub tick: f64,
    pub bpm: f64,
    /// 速度过渡曲线形态：`"step"` | `"linear"`。
    pub curve: String,
}

/// 工程时间线拍号变更事件快照（时间单位为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct TimeSignatureEventDto {
    pub id: String,
    pub tick: f64,
    pub numerator: u8,
    pub denominator: u8,
}

/// 完整音乐工程的桌面前端只读快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ProjectSnapshotDto {
    pub id: String,
    pub name: String,
    pub sample_rate: u32,
    pub tempo_bpm: f64,
    pub time_sig_num: u32,
    pub time_sig_den: u32,
    pub length_ticks: f64,
    pub loop_enabled: bool,
    pub loop_start_tick: f64,
    pub loop_end_tick: f64,
    pub auto_crossfade: bool,
    pub master: MixerDto,
    pub master_devices: Vec<DeviceSlotDto>,
    pub buses: Vec<BusDto>,
    pub tracks: Vec<TrackDto>,
    pub assets: Vec<AssetDto>,
    pub groups: Vec<GroupSummaryDto>,
    pub automation: Vec<AutomationLaneDto>,
    pub markers: Vec<MarkerDto>,
    pub tempo_events: Vec<TempoEventDto>,
    pub time_sig_events: Vec<TimeSignatureEventDto>,
}

/// 撤销与重做栈状态摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct HistoryStatusDto {
    pub undo_depth: u32,
    pub redo_depth: u32,
    pub can_undo: bool,
    pub can_redo: bool,
    pub last_undo_label: Option<String>,
    pub last_redo_label: Option<String>,
}

/// 内置透明乐器与效果器预设目录项。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PresetSummaryDto {
    pub group_id: String,
    pub name: String,
    pub description: String,
    /// `"instrument"` 或 `"effect"`。
    pub category: String,
    pub node_count: u32,
}

/// 启动时探测到的崩溃恢复自动保存快照摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct RecoverySummaryDto {
    pub saved_at_unix_ms: f64,
    pub project_name: String,
    pub origin_dir: Option<String>,
    pub revision: f64,
}

/// 桌面前端初始化与增量重同步引导快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct DesktopBootstrapDto {
    pub project: ProjectSnapshotDto,
    pub revision: f64,
    pub project_dir: Option<String>,
    pub history: HistoryStatusDto,
    pub audio_output_active: bool,
    pub active_audio_device: Option<String>,
    pub last_audio_error: Option<String>,
    pub ipc_session_file: Option<String>,
    pub built_in_presets: Vec<PresetSummaryDto>,
    pub recovery_snapshot: Option<RecoverySummaryDto>,
}

/// 设备槽单个参数的元数据与当前有效值。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct DeviceParamDto {
    pub id: u32,
    pub key: String,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default_value: f64,
    pub current: f64,
    pub unit: String,
}

/// 面向 Canvas 波形绘制的分块立体声峰值瓦片。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct WaveformTileDto {
    pub asset_id: String,
    pub level_index: u32,
    pub samples_per_bin: u32,
    pub start_bin: u32,
    pub total_bins: u32,
    pub total_frames: f64,
    pub sample_rate: u32,
    pub min_left: Vec<f32>,
    pub max_left: Vec<f32>,
    pub min_right: Vec<f32>,
    pub max_right: Vec<f32>,
}

/// 本机可用音频输出设备摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AudioDeviceDto {
    pub name: String,
    pub is_default: bool,
    pub channels: u32,
    pub sample_rate: u32,
}

/// 扫描并内省得到的单个第三方 CLAP 插件摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PluginSummaryDto {
    pub plugin_id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub path: String,
    pub kind: String,
    pub latency_frames: u32,
    pub has_state: bool,
    pub has_gui: bool,
    pub parameter_count: u32,
}

/// 一次 CLAP 插件目录扫描的结果汇总。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PluginScanResultDto {
    pub plugins: Vec<PluginSummaryDto>,
    pub failures: Vec<String>,
}

/// 工程文档修订号推进事件（由桌面 UI、CLI 或 MCP 任意端修改触发）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, Event)]
pub struct ProjectChangedEvent {
    pub revision: f64,
    pub reason: String,
}

/// 走带状态或播放头位置变更事件。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, Event)]
pub struct TransportChangedEvent {
    pub is_playing: bool,
    pub frame: f64,
    pub tick: f64,
}

/// 高频（最高 60Hz）走带、立体声峰值电平与录音状态遥测推送事件。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, Event)]
pub struct TelemetryEvent {
    pub transport_frame: f64,
    pub transport_tick: f64,
    pub is_playing: bool,
    /// 当前播放头帧处基于 `TempoMap` 实时求解的瞬时速度（BPM）。
    pub current_bpm: f64,
    /// 当前播放头刻处生效的拍号分子。
    pub current_time_sig_num: u8,
    /// 当前播放头刻处生效的拍号分母。
    pub current_time_sig_den: u8,
    pub master_peak: [f32; 2],
    pub track_peaks: Vec<[f32; 2]>,
    pub bus_peaks: Vec<[f32; 2]>,
    /// 录音状态机阶段：`"idle"` | `"counting_in"` | `"recording"`。
    pub recording_phase: String,
    pub count_in_remaining_beats: u32,
    pub input_peak_left: f32,
    pub input_peak_right: f32,
    /// 主总线瞬时响度（ITU-R BS.1770-4，400 ms，静音为 `-120.0` LUFS）。
    pub lufs_momentary: f32,
    /// 主总线短时响度（3.0 s，静音为 `-120.0` LUFS）。
    pub lufs_short_term: f32,
    /// 主总线门控综合响度（静音为 `-120.0` LUFS）。
    pub lufs_integrated: f32,
    /// 主总线立体声相位相关系数（`-1.0..=1.0`）。
    pub stereo_correlation: f32,
    /// 主总线 24 段 ISO 对数实时频谱归一化幅度（`0.0..=1.0`）。
    pub spectrum_bands: Vec<f32>,
}
