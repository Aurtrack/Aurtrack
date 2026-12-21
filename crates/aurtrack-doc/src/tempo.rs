use aurtrack_core::{Tempo, TempoCurve, TempoEventId, Tick, TimeSigEventId, TimeSignature};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 工程时间线上的速度变更事件（支持阶跃切换与线性斜坡过渡）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TempoEvent {
    pub id: TempoEventId,
    pub tick: Tick,
    pub bpm: Tempo,
    #[serde(default)]
    pub curve: TempoCurve,
}

impl TempoEvent {
    /// 构造默认阶跃（`TempoCurve::Step`）的速度变更事件。
    pub fn new(id: TempoEventId, tick: Tick, bpm: Tempo) -> Self {
        Self {
            id,
            tick,
            bpm,
            curve: TempoCurve::default(),
        }
    }

    /// 设置当前速度事件向下一速度事件过渡的曲线类型。
    #[must_use]
    pub fn with_curve(mut self, curve: TempoCurve) -> Self {
        self.curve = curve;
        self
    }
}

/// 工程时间线上的拍号变更事件。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimeSignatureEvent {
    pub id: TimeSigEventId,
    pub tick: Tick,
    pub signature: TimeSignature,
}

impl TimeSignatureEvent {
    /// 构造一个拍号变更事件。
    pub fn new(id: TimeSigEventId, tick: Tick, signature: TimeSignature) -> Self {
        Self {
            id,
            tick,
            signature,
        }
    }
}
