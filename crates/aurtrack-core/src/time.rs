use std::ops::{Add, Sub};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::CoreError;

/// 每四分音符的音乐刻数（PPQ）。
pub const TICKS_PER_QUARTER: i64 = 960;

/// 音乐编排时间单位（960 PPQ），仅用于工程文档与编排调度。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(transparent)]
pub struct Tick(pub i64);

impl Tick {
    pub const ZERO: Self = Self(0);

    pub const fn as_i64(self) -> i64 {
        self.0
    }

    #[must_use]
    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    #[must_use]
    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    /// 转换为精确音频帧；秒只留在换算公式内部，不作为内部时钟传递。
    pub fn to_frame(self, tempo: Tempo, sample_rate: SampleRate) -> Frame {
        let frames_per_tick =
            (60.0 * sample_rate.as_f64()) / (tempo.as_f64() * TICKS_PER_QUARTER as f64);
        Frame((self.0 as f64 * frames_per_tick).round() as i64)
    }

    /// 从音频帧反算最近的音乐刻。
    pub fn from_frame(frame: Frame, tempo: Tempo, sample_rate: SampleRate) -> Self {
        let ticks_per_frame =
            (tempo.as_f64() * TICKS_PER_QUARTER as f64) / (60.0 * sample_rate.as_f64());
        Self((frame.0 as f64 * ticks_per_frame).round() as i64)
    }
}

impl Add for Tick {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        self.saturating_add(rhs)
    }
}

impl Sub for Tick {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        self.saturating_sub(rhs)
    }
}

/// 采样精确的音频时钟单位；1 帧对应立体声左右各 1 个采样。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(transparent)]
pub struct Frame(pub i64);

impl Frame {
    pub const ZERO: Self = Self(0);

    pub const fn as_i64(self) -> i64 {
        self.0
    }

    #[must_use]
    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    #[must_use]
    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    /// 仅在 UI 与 IO 边界转换为秒。
    pub fn to_seconds(self, sample_rate: SampleRate) -> f64 {
        self.0 as f64 / sample_rate.as_f64()
    }

    /// 仅在 UI 与 IO 边界从秒构造音频帧。
    pub fn from_seconds(seconds: f64, sample_rate: SampleRate) -> Self {
        if !seconds.is_finite() {
            return Self::ZERO;
        }
        Self((seconds * sample_rate.as_f64()).round() as i64)
    }
}

impl Add for Frame {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        self.saturating_add(rhs)
    }
}

impl Sub for Frame {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        self.saturating_sub(rhs)
    }
}

/// 处理延迟（单位：音频帧），用于全图延迟补偿（PDC）。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(transparent)]
pub struct Latency(pub u32);

impl Latency {
    pub const ZERO: Self = Self(0);

    pub const fn frames(self) -> u32 {
        self.0
    }
}

/// 采样率（Hz），保证落在合理音频范围内。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct SampleRate(u32);

impl SampleRate {
    pub const DEFAULT_HZ: u32 = 48_000;
    pub const MIN_HZ: u32 = 8_000;
    pub const MAX_HZ: u32 = 384_000;
    pub const DEFAULT: Self = Self(Self::DEFAULT_HZ);

    pub fn new(hz: u32) -> Result<Self, CoreError> {
        if !(Self::MIN_HZ..=Self::MAX_HZ).contains(&hz) {
            return Err(CoreError::InvalidSampleRate(hz));
        }
        Ok(Self(hz))
    }

    pub const fn as_u32(self) -> u32 {
        self.0
    }

    pub const fn as_f64(self) -> f64 {
        self.0 as f64
    }

    pub const fn as_f32(self) -> f32 {
        self.0 as f32
    }
}

impl Default for SampleRate {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// 速度（BPM），限定为有限正数。
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Tempo(f64);

impl Tempo {
    pub const DEFAULT_BPM: f64 = 120.0;
    pub const MIN_BPM: f64 = 20.0;
    pub const MAX_BPM: f64 = 999.0;
    pub const DEFAULT: Self = Self(Self::DEFAULT_BPM);

    pub fn new(bpm: f64) -> Result<Self, CoreError> {
        if !bpm.is_finite() || !(Self::MIN_BPM..=Self::MAX_BPM).contains(&bpm) {
            return Err(CoreError::InvalidTempo(bpm));
        }
        Ok(Self(bpm))
    }

    pub const fn as_f64(self) -> f64 {
        self.0
    }
}

impl Default for Tempo {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// 拍号，分母限定为 2 的幂次音符时值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimeSignature {
    pub numerator: u8,
    pub denominator: u8,
}

impl TimeSignature {
    pub fn new(numerator: u8, denominator: u8) -> Result<Self, CoreError> {
        let valid_denom = matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32);
        if numerator == 0 || numerator > 32 || !valid_denom {
            return Err(CoreError::InvalidTimeSignature {
                numerator,
                denominator,
            });
        }
        Ok(Self {
            numerator,
            denominator,
        })
    }

    /// 计算一小节包含的音乐刻数。
    pub const fn ticks_per_bar(self) -> Tick {
        let denom = self.denominator as i64;
        Tick(TICKS_PER_QUARTER * (self.numerator as i64) * 4 / denom)
    }
}

impl Default for TimeSignature {
    fn default() -> Self {
        Self {
            numerator: 4,
            denominator: 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_and_frame_round_trip_at_120_bpm() {
        let tempo = Tempo::DEFAULT;
        let rate = SampleRate::DEFAULT;
        // 120 BPM 下 1 个四分音符 = 0.5 秒 = 24000 帧。
        let quarter = Tick(TICKS_PER_QUARTER);
        let frame = quarter.to_frame(tempo, rate);
        assert_eq!(frame, Frame(24_000));
        assert_eq!(Tick::from_frame(frame, tempo, rate), quarter);
    }

    #[test]
    fn rejects_out_of_range_rates_and_tempos() {
        assert!(SampleRate::new(0).is_err());
        assert!(SampleRate::new(500_000).is_err());
        assert!(Tempo::new(f64::NAN).is_err());
        assert!(Tempo::new(5.0).is_err());
        assert!(TimeSignature::new(4, 3).is_err());
        assert_eq!(TimeSignature::default().ticks_per_bar(), Tick(3_840));
    }
}
