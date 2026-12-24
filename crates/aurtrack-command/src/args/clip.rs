use aurtrack_core::{AssetId, ClipId, Gain, MidiPitch, NoteId, Tick, TrackId, Velocity};
use aurtrack_doc::FadeCurve;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `clip.create` 参数：在指定轨道的时间线上新建 MIDI 或音频片段。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipCreateArgs {
    /// 可选显式片段 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<ClipId>,
    pub track_id: TrackId,
    pub name: String,
    pub start: Tick,
    pub duration: Tick,
    /// 音频轨道必填：引用已登记的媒体素材 ID；MIDI 轨道请勿提供。
    #[serde(default)]
    pub asset_id: Option<AssetId>,
    /// 仅音频片段有效：素材起始偏移帧数，默认 `0`。
    #[serde(default)]
    pub source_offset_frames: Option<u64>,
    /// 仅音频片段有效：片段线性增益，默认 `1.0`。
    #[serde(default)]
    pub gain: Option<Gain>,
}

/// `clip.delete` 参数：删除指定轨道上的单个片段。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipDeleteArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
}

/// `clip.update` 参数：更新片段名称、时间范围、静音、循环或音频片段的偏移、增益与淡入淡出参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipUpdateArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub start: Option<Tick>,
    #[serde(default)]
    pub duration: Option<Tick>,
    /// 设置片段是否静音（对 MIDI 与音频片段均有效）。
    #[serde(default)]
    pub muted: Option<bool>,
    /// 设置是否启用片段内部循环播放（对 MIDI 与音频片段均有效）。
    #[serde(default)]
    pub loop_enabled: Option<bool>,
    /// 设置片段自定义循环周期长度（单位 960 PPQ `Tick`，必须大于 0；对 MIDI 与音频片段均有效）。
    #[serde(default)]
    pub loop_length: Option<Tick>,
    /// 为 `true` 时清除自定义循环周期长度（重置为 `None`，循环时沿用片段自身 `duration`）。
    #[serde(default)]
    pub clear_loop_length: Option<bool>,
    /// 仅音频片段有效：更新源素材起始偏移帧数。
    #[serde(default)]
    pub source_offset_frames: Option<u64>,
    /// 仅音频片段有效：更新音频片段线性增益。
    #[serde(default)]
    pub gain: Option<Gain>,
    /// 仅音频片段有效：更新工程采样率下的淡入长度（帧）。
    #[serde(default)]
    pub fade_in_frames: Option<u64>,
    /// 仅音频片段有效：更新工程采样率下的淡出长度（帧）。
    #[serde(default)]
    pub fade_out_frames: Option<u64>,
    /// 仅音频片段有效：更新淡入包络曲线形态。
    #[serde(default)]
    pub fade_in_curve: Option<FadeCurve>,
    /// 仅音频片段有效：更新淡出包络曲线形态。
    #[serde(default)]
    pub fade_out_curve: Option<FadeCurve>,
    /// 仅音频片段有效：设置是否反向播放音频片段。
    #[serde(default)]
    pub reversed: Option<bool>,
    /// 仅音频片段有效：设置音频片段播放倍速（合法范围 `[0.25, 4.0]`）。
    #[serde(default)]
    pub playback_rate: Option<f64>,
    /// 仅音频片段有效：设置音频片段移调半音数（合法范围 `[-24.0, 24.0]`）。
    #[serde(default)]
    pub pitch_semitones: Option<f64>,
    /// 仅音频片段有效：设置变速时是否启用保调时间拉伸。
    #[serde(default)]
    pub preserve_pitch: Option<bool>,
}

/// 写入单个 MIDI 音符的输入结构（`start` 相对于所属片段起点，单位 960 PPQ `Tick`）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteInput {
    /// 可选显式音符 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<NoteId>,
    pub pitch: MidiPitch,
    pub start: Tick,
    pub duration: Tick,
    /// 可选演奏力度（0.0..=1.0），缺省为 `0.8`。
    #[serde(default)]
    pub velocity: Option<Velocity>,
}

/// `note.add` 参数：向指定 MIDI 片段写入单条或批量音符数组。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteAddArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// 单条音符写入（与 `notes` 二选一）。
    #[serde(default)]
    pub note: Option<NoteInput>,
    /// 批量音符数组写入（与 `note` 二选一）。
    #[serde(default)]
    pub notes: Option<Vec<NoteInput>>,
}

/// `note.update` 参数：更新指定 MIDI 音符的音高、起止时间或力度。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteUpdateArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub note_id: NoteId,
    #[serde(default)]
    pub pitch: Option<MidiPitch>,
    #[serde(default)]
    pub start: Option<Tick>,
    #[serde(default)]
    pub duration: Option<Tick>,
    #[serde(default)]
    pub velocity: Option<Velocity>,
}

/// `note.delete` 参数：删除指定 MIDI 片段中的单个或批量音符。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteDeleteArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// 单个待删除音符 ID（与 `note_ids` 二选一）。
    #[serde(default)]
    pub note_id: Option<NoteId>,
    /// 批量待删除音符 ID 数组（与 `note_id` 二选一）。
    #[serde(default)]
    pub note_ids: Option<Vec<NoteId>>,
}

/// `clip.split` 参数：在指定音乐刻处将 MIDI 或音频片段拆分为左右两段。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipSplitArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// 拆分时间刻（960 PPQ），必须严格落在片段 `(start, start + duration)` 开区间内。
    pub split_tick: Tick,
    /// 可选右半段片段 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub right_clip_id: Option<ClipId>,
}

/// `clip.duplicate` 参数：在指定轨道上深拷贝单个 MIDI 或音频片段（自动重生成音符与表情事件 ID）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipDuplicateArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// 可选副本起始时间刻（960 PPQ）；缺省紧接原片段结束刻 `clip.end()`。
    #[serde(default)]
    pub target_start: Option<Tick>,
    /// 可选显式副本片段 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub new_clip_id: Option<ClipId>,
    /// 可选副本片段显示名称；缺省为 `"{原名} 副本"`。
    #[serde(default)]
    pub name: Option<String>,
}

/// `note.quantize` 参数：按网格、强度、摇摆与人性化参数量化 MIDI 片段中的音符。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteQuantizeArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// 可选目标音符 ID 列表；缺省或为空数组时量化片段内全部音符。
    #[serde(default)]
    pub note_ids: Option<Vec<NoteId>>,
    /// 量化网格步长（单位 960 PPQ `Tick`，必须 `>= 1`）。
    #[schemars(range(min = 1))]
    pub grid_ticks: i64,
    /// 量化吸附强度（`0.0..=1.0`），缺省为 `1.0`。
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 1.0))]
    pub strength: Option<f64>,
    /// 奇数网格步摇摆偏移比例（`0.0..=0.75`），缺省为 `0.0`。
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 0.75))]
    pub swing: Option<f64>,
    /// 是否同步量化音符结束刻；缺省为 `false`。
    #[serde(default)]
    pub quantize_end: Option<bool>,
    /// 时间人性化最大抖动幅度（单位 `Tick`，范围 `0..=120`），缺省为 `0`。
    #[serde(default)]
    #[schemars(range(min = 0, max = 120))]
    pub humanize_tick: Option<i64>,
    /// 力度人性化最大抖动幅度（范围 `0.0..=0.5`），缺省为 `0.0`。
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 0.5))]
    pub humanize_velocity: Option<f64>,
}
