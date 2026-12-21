use aurtrack_core::{Tempo, TempoCurve, TempoEventId, Tick, TimeSigEventId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `tempo.create` 参数：在指定音乐刻新建速度变更事件。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TempoCreateArgs {
    /// 可选显式速度事件 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<TempoEventId>,
    /// 速度事件所在音乐刻（960 PPQ，必须非负）。
    pub tick: Tick,
    /// 目标速度（BPM，合法范围 `[20.0, 999.0]`）。
    pub bpm: Tempo,
    /// 向下一速度事件过渡的曲线类型；缺省为 `step`。
    #[serde(default)]
    pub curve: Option<TempoCurve>,
}

/// `tempo.update` 参数：更新指定速度事件的时间刻、速度值或过渡曲线（支持手势合并撤销）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TempoUpdateArgs {
    /// 待更新的速度事件 ID。
    pub event_id: TempoEventId,
    /// 可选更新后的音乐刻（必须非负且不与其他速度事件重叠）。
    #[serde(default)]
    pub tick: Option<Tick>,
    /// 可选更新后的目标速度（BPM）。
    #[serde(default)]
    pub bpm: Option<Tempo>,
    /// 可选更新后的速度过渡曲线。
    #[serde(default)]
    pub curve: Option<TempoCurve>,
}

/// `tempo.delete` 参数：按 ID 删除指定的速度变更事件。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TempoDeleteArgs {
    /// 待删除的速度事件 ID。
    pub event_id: TempoEventId,
}

/// `timesig.set` 参数：在指定音乐刻新增、原地更新或移除拍号变更事件。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeSigSetArgs {
    /// 可选拍号事件 ID；新增时作为显式 ID，更新或删除时可用于精确匹配事件。
    #[serde(default)]
    pub id: Option<TimeSigEventId>,
    /// 拍号事件所在音乐刻（960 PPQ，必须非负）。
    pub tick: Tick,
    /// 每小节拍数（分子，`remove = false` 时必填，范围 `1..=32`）。
    #[serde(default)]
    pub numerator: Option<u8>,
    /// 拍值分母（`remove = false` 时必填，须为 2 的幂 `1/2/4/8/16/32`）。
    #[serde(default)]
    pub denominator: Option<u8>,
    /// 为 `true` 时移除匹配 `id` 或 `tick` 的拍号事件；默认 `false`。
    #[serde(default)]
    pub remove: bool,
}
