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

/// `clip.update` 参数：更新片段名称、时间范围或音频片段的偏移、增益与淡入淡出参数。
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
