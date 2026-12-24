use std::f32::consts::FRAC_PI_2;

use aurtrack_core::{AssetId, ClipId, Gain, MidiExpressionId, MidiPitch, NoteId, Tick, Velocity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 音频片段默认播放倍速（原速 `1.0`）。
const fn default_playback_rate() -> f64 {
    1.0
}

/// 音频片段淡入与淡出包络曲线形态。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FadeCurve {
    /// 线性淡变曲线。
    #[default]
    Linear,
    /// 等功率淡变曲线（四分之一周期正弦）。
    EqualPower,
    /// 指数型缓入曲线（`t^2`，无超越函数开销）。
    Exponential,
    /// 对数型快起曲线（`1 - (1 - t)^2`，平滑上凸）。
    Logarithmic,
}

impl FadeCurve {
    /// 计算归一化进度 `t`（钳制到 `[0.0, 1.0]`，`NaN` 视为 `0.0`）对应的淡变线性增益。
    pub fn evaluate(self, t: f32) -> f32 {
        if t.is_nan() || t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let gain = match self {
            Self::Linear => t,
            Self::EqualPower => (t * FRAC_PI_2).sin(),
            Self::Exponential => t * t,
            Self::Logarithmic => {
                let inv = 1.0 - t;
                1.0 - inv * inv
            },
        };
        gain.clamp(0.0, 1.0)
    }

    /// 返回与序列化 `snake_case` 契约一致的曲线名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::EqualPower => "equal_power",
            Self::Exponential => "exponential",
            Self::Logarithmic => "logarithmic",
        }
    }
}

/// MIDI 片段中的单个音符事件（`start` 相对于所属片段起点，单位为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Note {
    pub id: NoteId,
    pub pitch: MidiPitch,
    pub start: Tick,
    pub duration: Tick,
    #[serde(default)]
    pub velocity: Velocity,
}

impl Note {
    pub fn new(id: NoteId, pitch: MidiPitch, start: Tick, duration: Tick) -> Self {
        Self {
            id,
            pitch,
            start,
            duration,
            velocity: Velocity::default(),
        }
    }

    #[must_use]
    pub fn with_velocity(mut self, velocity: Velocity) -> Self {
        self.velocity = velocity;
        self
    }

    /// 返回音符相对片段起点的结束刻。
    pub const fn end(&self) -> Tick {
        self.start.saturating_add(self.duration)
    }
}

/// MIDI 片段表情事件类型（连续控制器 CC 或弯音 Pitch Bend）。
#[non_exhaustive]
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MidiExpressionKind {
    /// 标准 MIDI 连续控制器（`controller` 合法范围 `0..=127`）。
    Cc { controller: u8 },
    /// MIDI 弯音事件（归一化范围 `[-1.0, 1.0]`）。
    PitchBend,
}

impl MidiExpressionKind {
    /// 标准 MIDI CC 控制器编号的最大允许值（7 位无符号上限 `127`）。
    pub const MAX_CC_CONTROLLER: u8 = 127;
}

/// MIDI 片段中的单个表情控制点（`tick` 相对于所属片段起点，单位为 960 PPQ `Tick`）。
///
/// - `Cc` 的归一化数值合法范围为 `[0.0, 1.0]`；
/// - `PitchBend` 的归一化数值合法范围为 `[-1.0, 1.0]`。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MidiExpressionPoint {
    pub id: MidiExpressionId,
    pub tick: Tick,
    pub kind: MidiExpressionKind,
    pub value: f32,
}

impl MidiExpressionPoint {
    /// 构造一条 MIDI 连续控制器（CC）表情事件。
    pub fn cc(id: MidiExpressionId, tick: Tick, controller: u8, value: f32) -> Self {
        Self {
            id,
            tick,
            kind: MidiExpressionKind::Cc { controller },
            value,
        }
    }

    /// 构造一条 MIDI 弯音（Pitch Bend）表情事件。
    pub fn pitch_bend(id: MidiExpressionId, tick: Tick, value: f32) -> Self {
        Self {
            id,
            tick,
            kind: MidiExpressionKind::PitchBend,
            value,
        }
    }
}

/// 片段载荷：按轨道类型显式区分 MIDI 音符序列与音频素材切片。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipContent {
    Midi {
        #[serde(default)]
        notes: Vec<Note>,
        #[serde(default)]
        cc_events: Vec<MidiExpressionPoint>,
    },
    Audio {
        asset_id: AssetId,
        #[serde(default)]
        source_offset_frames: u64,
        #[serde(default)]
        gain: Gain,
        /// 工程采样率下的淡入长度（帧）。
        #[serde(default)]
        fade_in_frames: u64,
        /// 工程采样率下的淡出长度（帧）。
        #[serde(default)]
        fade_out_frames: u64,
        /// 淡入包络曲线形态。
        #[serde(default)]
        fade_in_curve: FadeCurve,
        /// 淡出包络曲线形态。
        #[serde(default)]
        fade_out_curve: FadeCurve,
        /// 是否反向播放该音频片段。
        #[serde(default)]
        reversed: bool,
        /// 音频片段播放倍速（合法范围 `[0.25, 4.0]`，默认 `1.0`）。
        #[serde(default = "default_playback_rate")]
        playback_rate: f64,
        /// 音频片段移调半音数（合法范围 `[-24.0, 24.0]`，默认 `0.0`）。
        #[serde(default)]
        pitch_semitones: f64,
        /// 变速时是否启用保调时间拉伸。
        #[serde(default)]
        preserve_pitch: bool,
    },
}

impl ClipContent {
    /// 音频片段允许的最小播放倍速。
    pub const MIN_PLAYBACK_RATE: f64 = 0.25;
    /// 音频片段允许的最大播放倍速。
    pub const MAX_PLAYBACK_RATE: f64 = 4.0;
    /// 音频片段允许的最小移调半音数。
    pub const MIN_PITCH_SEMITONES: f64 = -24.0;
    /// 音频片段允许的最大移调半音数。
    pub const MAX_PITCH_SEMITONES: f64 = 24.0;

    pub fn midi(notes: Vec<Note>) -> Self {
        Self::Midi {
            notes,
            cc_events: Vec::new(),
        }
    }

    /// 设置 MIDI 片段的 CC / 弯音表情事件序列；对音频片段无效果。
    #[must_use]
    pub fn with_cc_events(mut self, events: Vec<MidiExpressionPoint>) -> Self {
        if let Self::Midi { cc_events, .. } = &mut self {
            *cc_events = events;
        }
        self
    }

    pub fn audio(asset_id: AssetId) -> Self {
        Self::Audio {
            asset_id,
            source_offset_frames: 0,
            gain: Gain::UNITY,
            fade_in_frames: 0,
            fade_out_frames: 0,
            fade_in_curve: FadeCurve::default(),
            fade_out_curve: FadeCurve::default(),
            reversed: false,
            playback_rate: 1.0,
            pitch_semitones: 0.0,
            preserve_pitch: false,
        }
    }

    #[must_use]
    pub fn with_source_offset_frames(mut self, offset: u64) -> Self {
        if let Self::Audio {
            source_offset_frames,
            ..
        } = &mut self
        {
            *source_offset_frames = offset;
        }
        self
    }

    #[must_use]
    pub fn with_gain(mut self, clip_gain: Gain) -> Self {
        if let Self::Audio { gain, .. } = &mut self {
            *gain = clip_gain;
        }
        self
    }

    /// 设置音频片段是否反向播放；对 MIDI 片段无效果。
    #[must_use]
    pub fn with_reversed(mut self, value: bool) -> Self {
        if let Self::Audio { reversed, .. } = &mut self {
            *reversed = value;
        }
        self
    }

    /// 设置音频片段播放倍速（合法范围 `[0.25, 4.0]`）；对 MIDI 片段无效果。
    #[must_use]
    pub fn with_playback_rate(mut self, rate: f64) -> Self {
        if let Self::Audio { playback_rate, .. } = &mut self {
            *playback_rate = rate;
        }
        self
    }

    /// 设置音频片段移调半音数（合法范围 `[-24.0, 24.0]`）；对 MIDI 片段无效果。
    #[must_use]
    pub fn with_pitch_semitones(mut self, semitones: f64) -> Self {
        if let Self::Audio {
            pitch_semitones, ..
        } = &mut self
        {
            *pitch_semitones = semitones;
        }
        self
    }

    /// 设置音频片段变速时是否启用保调时间拉伸；对 MIDI 片段无效果。
    #[must_use]
    pub fn with_preserve_pitch(mut self, value: bool) -> Self {
        if let Self::Audio { preserve_pitch, .. } = &mut self {
            *preserve_pitch = value;
        }
        self
    }
}

/// 时间线上的单个 MIDI 或音频片段。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    pub start: Tick,
    pub duration: Tick,
    pub content: ClipContent,
    /// 片段是否处于静音状态（静音片段在播放与导出时跳过发声）。
    #[serde(default)]
    pub muted: bool,
    /// 是否启用片段内部循环播放。
    #[serde(default)]
    pub loop_enabled: bool,
    /// 可选自定义循环周期长度（单位 `Tick`；为 `None` 时默认使用片段自身 `duration`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_length: Option<Tick>,
}

impl Clip {
    pub fn new(
        id: ClipId,
        name: impl Into<String>,
        start: Tick,
        duration: Tick,
        content: ClipContent,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            start,
            duration,
            content,
            muted: false,
            loop_enabled: false,
            loop_length: None,
        }
    }

    pub fn new_midi(
        id: ClipId,
        name: impl Into<String>,
        start: Tick,
        duration: Tick,
        notes: Vec<Note>,
    ) -> Self {
        Self::new(id, name, start, duration, ClipContent::midi(notes))
    }

    pub fn new_audio(
        id: ClipId,
        name: impl Into<String>,
        start: Tick,
        duration: Tick,
        asset_id: AssetId,
    ) -> Self {
        Self::new(id, name, start, duration, ClipContent::audio(asset_id))
    }

    /// 设置片段是否处于静音状态。
    #[must_use]
    pub fn with_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// 设置片段循环开关与可选自定义循环周期长度（`None` 表示以片段自身 `duration` 作为周期）。
    #[must_use]
    pub fn with_loop(mut self, enabled: bool, length: Option<Tick>) -> Self {
        self.loop_enabled = enabled;
        self.loop_length = length;
        self
    }

    /// 返回片段启用循环时的有效循环周期长度；未启用或周期非正数时返回 `None`。
    pub fn effective_loop_length(&self) -> Option<Tick> {
        if !self.loop_enabled {
            return None;
        }
        let len = self.loop_length.unwrap_or(self.duration);
        (len > Tick::ZERO).then_some(len)
    }

    /// 设置音频片段的淡入/淡出帧数与曲线形态；对 MIDI 片段无效果。
    #[must_use]
    pub fn with_fades(
        mut self,
        fade_in_frames: u64,
        fade_out_frames: u64,
        fade_in_curve: FadeCurve,
        fade_out_curve: FadeCurve,
    ) -> Self {
        if let ClipContent::Audio {
            fade_in_frames: in_frames,
            fade_out_frames: out_frames,
            fade_in_curve: in_curve,
            fade_out_curve: out_curve,
            ..
        } = &mut self.content
        {
            *in_frames = fade_in_frames;
            *out_frames = fade_out_frames;
            *in_curve = fade_in_curve;
            *out_curve = fade_out_curve;
        }
        self
    }

    /// 返回片段在时间线上的结束刻。
    pub const fn end(&self) -> Tick {
        self.start.saturating_add(self.duration)
    }
}
