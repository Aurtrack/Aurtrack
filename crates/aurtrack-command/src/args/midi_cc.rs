use aurtrack_core::{ClipId, MidiExpressionId, Tick, TrackId};
use aurtrack_doc::MidiExpressionKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `midi_cc.add` 参数：向指定 MIDI 片段添加 CC 控制器或弯音表情事件。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MidiCcAddArgs {
    /// 可选显式 MIDI 表情事件 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<MidiExpressionId>,
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// 相对于所属片段起点的音乐刻（960 PPQ，非负）。
    pub tick: Tick,
    /// 表情事件类型（连续控制器 `cc` 或弯音 `pitch_bend`）。
    pub kind: MidiExpressionKind,
    /// 归一化表情数值（`cc` 为 `[0.0, 1.0]`，`pitch_bend` 为 `[-1.0, 1.0]`）。
    pub value: f32,
}

/// `midi_cc.update` 参数：更新指定 MIDI 表情事件的时间刻或数值（支持手势合并撤销）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MidiCcUpdateArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub event_id: MidiExpressionId,
    /// 可选更新后的相对片段音乐刻（960 PPQ，非负）。
    #[serde(default)]
    pub tick: Option<Tick>,
    /// 可选更新后的归一化表情数值。
    #[serde(default)]
    pub value: Option<f32>,
}

/// `midi_cc.delete` 参数：按单个 ID 或批量 ID 数组删除 MIDI 片段中的表情事件。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MidiCcDeleteArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    /// 单个待删除表情事件 ID（与 `event_ids` 至少提供一个）。
    #[serde(default)]
    pub event_id: Option<MidiExpressionId>,
    /// 批量待删除表情事件 ID 数组（与 `event_id` 至少提供一个）。
    #[serde(default)]
    pub event_ids: Vec<MidiExpressionId>,
}
