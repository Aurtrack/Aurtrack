use std::f32::consts::FRAC_PI_4;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::CoreError;

/// 无 panic 钳制：遇到 `NaN` 或 `min > max` 时安全归一，绝不在音频线程触发 panic。
#[inline]
pub fn safe_clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

/// 双精度无 panic 钳制，语义与 `safe_clamp_f32` 一致。
#[inline]
pub fn safe_clamp_f64(value: f64, min: f64, max: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

/// 线性增益倍数（非负有限数）。
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Gain(f32);

impl Gain {
    pub const SILENT: Self = Self(0.0);
    pub const UNITY: Self = Self(1.0);
    pub const MAX_LINEAR: f32 = 4.0;

    pub fn new(linear: f32) -> Self {
        Self(safe_clamp_f32(linear, 0.0, Self::MAX_LINEAR))
    }

    pub fn from_db(db: f32) -> Self {
        if !db.is_finite() || db <= -120.0 {
            return Self::SILENT;
        }
        Self::new(10.0_f32.powf(db / 20.0))
    }

    pub fn to_db(self) -> f32 {
        if self.0 <= 1.0e-6 {
            -120.0
        } else {
            20.0 * self.0.log10()
        }
    }

    pub const fn linear(self) -> f32 {
        self.0
    }
}

impl Default for Gain {
    fn default() -> Self {
        Self::UNITY
    }
}

/// 立体声声像（`-1.0` 极左，`0.0` 居中，`1.0` 极右）。
#[derive(
    Debug, Clone, Copy, PartialEq, PartialOrd, Default, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct Pan(f32);

impl Pan {
    pub const CENTER: Self = Self(0.0);
    pub const LEFT: Self = Self(-1.0);
    pub const RIGHT: Self = Self(1.0);

    pub fn new(value: f32) -> Self {
        Self(safe_clamp_f32(value, -1.0, 1.0))
    }

    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// 等功率声像增益，保证居中时能量平滑过渡。
    pub fn stereo_gains(self) -> (f32, f32) {
        let angle = (self.0 + 1.0) * FRAC_PI_4;
        (angle.cos(), angle.sin())
    }
}

/// 标准 MIDI 音高（0..=127，A4 = 69 = 440 Hz）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct MidiPitch(u8);

impl MidiPitch {
    pub const C4: Self = Self(60);
    pub const A4: Self = Self(69);

    pub fn new(pitch: u8) -> Result<Self, CoreError> {
        if pitch > 127 {
            return Err(CoreError::InvalidMidiPitch(pitch));
        }
        Ok(Self(pitch))
    }

    pub const fn as_u8(self) -> u8 {
        self.0
    }

    pub fn to_hz(self) -> f64 {
        440.0 * 2.0_f64.powf((f64::from(self.0) - 69.0) / 12.0)
    }
}

/// 演奏力度（0.0..=1.0）。
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Velocity(f32);

impl Velocity {
    pub fn new(value: f32) -> Self {
        Self(safe_clamp_f32(value, 0.0, 1.0))
    }

    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl Default for Velocity {
    fn default() -> Self {
        Self(0.8)
    }
}

/// 归一化参数值（0.0..=1.0）。
#[derive(
    Debug, Clone, Copy, PartialEq, PartialOrd, Default, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct NormalizedValue(f32);

impl NormalizedValue {
    pub fn new(value: f32) -> Self {
        Self(safe_clamp_f32(value, 0.0, 1.0))
    }

    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_power_pan_preserves_center_and_extremes() {
        let (l, r) = Pan::CENTER.stereo_gains();
        assert!((l - r).abs() < 1e-6);
        assert!((l * l + r * r - 1.0).abs() < 1e-6);
        let (ll, lr) = Pan::LEFT.stereo_gains();
        assert!((ll - 1.0).abs() < 1e-6 && lr.abs() < 1e-6);
    }

    #[test]
    fn midi_a4_is_440_hz_and_safe_clamp_never_panics() {
        assert!((MidiPitch::A4.to_hz() - 440.0).abs() < 1e-9);
        assert!(MidiPitch::new(128).is_err());
        assert_eq!(safe_clamp_f32(f32::NAN, 0.0, 1.0), 0.0);
        assert_eq!(safe_clamp_f32(5.0, 2.0, 1.0), 2.0);
    }
}
