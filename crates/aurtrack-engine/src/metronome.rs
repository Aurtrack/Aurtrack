//! 零堆分配的引擎内置节拍器状态机与合成器。
//!
//! 继承 crate 根 `#![forbid(unsafe_code)]`，全部状态驻留内联字段，
//! 基于预编译 `TempoMap` 支持任意速度斜坡与拍号切换，适用于音频线程实时块渲染及
//! 暂停态录前预备拍（count-in）单次触发。

#![forbid(unsafe_code)]

use std::f32::consts::TAU;

use aurtrack_core::{Frame, SampleRate, TempoMap, Tick, safe_clamp_f32};

/// 节拍器默认线性输出增益（`0.0..=1.0`）。
pub const DEFAULT_METRONOME_GAIN: f32 = 0.35;

/// 强拍（小节首拍）点击音频率（Hz）。
const ACCENT_FREQ_HZ: f32 = 1_200.0;

/// 弱拍点击音频率（Hz）。
const BEAT_FREQ_HZ: f32 = 800.0;

/// 单次点击音持续时长（秒，约 24 ms）。
const CLICK_DURATION_SECONDS: f32 = 0.024;

/// 指数包络衰减常数（末采样衰减至 `e^-6 ≈ 0.0025`）。
const DECAY_EXPONENT: f32 = -6.0;

/// 向前微调搜索的音乐刻回退量，用于消除 `frame_to_tick` 舍入导致的拍边界漏检。
const SEARCH_BACKTRACK_TICKS: i64 = 4;

/// 零堆分配实时节拍器运行态。
///
/// 默认禁用（`enabled = false`），确保离线渲染 `render_offline` 绝不混入滴答音。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetronomeState {
    enabled: bool,
    gain: f32,
    sample_rate: f32,
    phase: f32,
    phase_inc: f32,
    env: f32,
    env_decay: f32,
    active_samples: u32,
    last_beat_tick: Option<i64>,
}

impl MetronomeState {
    /// 以默认禁用状态与 `0.35` 增益构造节拍器运行态。
    pub fn new(sample_rate: SampleRate) -> Self {
        Self {
            enabled: false,
            gain: DEFAULT_METRONOME_GAIN,
            sample_rate: sample_rate.as_f32(),
            phase: 0.0,
            phase_inc: 0.0,
            env: 0.0,
            env_decay: 0.0,
            active_samples: 0,
            last_beat_tick: None,
        }
    }

    /// 返回节拍器当前是否启用。
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 返回当前已钳位的线性输出增益（`0.0..=1.0`）。
    pub const fn gain(&self) -> f32 {
        self.gain
    }

    /// 更新启用开关与输出增益（自动钳位到 `0.0..=1.0`，非有限值归零）。
    pub fn set_config(&mut self, enabled: bool, gain: f32) {
        self.enabled = enabled;
        self.gain = safe_clamp_f32(gain, 0.0, 1.0);
    }

    /// 在热替换会话变更采样率时同步更新内部采样率（零分配）。
    pub fn set_sample_rate(&mut self, sample_rate: SampleRate) {
        self.sample_rate = sample_rate.as_f32();
    }

    /// 触发一次清脆的指数衰减正弦木鱼/滴答音（强拍 1200 Hz，弱拍 800 Hz，约 24 ms）。
    ///
    /// 不受 `enabled` 与走带播放态限制，可用于暂停态录前预备拍。
    pub fn trigger_click(&mut self, accent: bool) {
        let sr = self.effective_sample_rate();
        let freq_hz = if accent { ACCENT_FREQ_HZ } else { BEAT_FREQ_HZ };
        let duration = ((CLICK_DURATION_SECONDS * sr) as u32).max(1);
        self.phase = 0.0;
        self.phase_inc = freq_hz / sr;
        self.env = 1.0;
        self.env_decay = (DECAY_EXPONENT / duration as f32).exp();
        self.active_samples = duration;
    }

    /// 清除最近触发的拍刻（在 `Seek`、`Stop` 或循环回绕时调用，确保重入拍点稳定发声）。
    pub fn reset_cursor(&mut self) {
        self.last_beat_tick = None;
    }

    /// 按预编译 `TempoMap` 将节拍器点击音叠加到已清洗的立体声输出切片中（全程零堆分配）。
    ///
    /// 即使 `is_playing == false` 或 `enabled == false`，仍会继续渲染尚未衰减完毕的
    /// `active_samples`，以便 `TriggerMetronomeClick` 在录前预备拍中完整发声；
    /// 当既不追踪拍点也无残留衰减时直接返回，保持原输出逐位不变。
    pub fn process_segment(
        &mut self,
        seg_start: i64,
        seg_len: usize,
        is_playing: bool,
        tempo_map: &TempoMap,
        out_left: &mut [f32],
        out_right: &mut [f32],
    ) {
        let len = seg_len.min(out_left.len()).min(out_right.len());
        if len == 0 {
            return;
        }
        let seg_end = seg_start.saturating_add(len as i64);
        let track_beats = self.enabled && is_playing && seg_end > 0;
        if !track_beats {
            self.render_click_range(0, len, out_left, out_right);
            return;
        }

        let mut sample_cursor = 0_usize;
        if self.last_beat_tick.is_none() && seg_start >= 0 {
            let (cur_tick, is_downbeat) = beat_at_or_before(tempo_map, seg_start);
            self.last_beat_tick = Some(cur_tick.as_i64());
            self.trigger_click(is_downbeat);
        }

        let search_frame = seg_start.max(0);
        let start_tick = tempo_map.frame_to_tick(Frame(search_frame));
        let mut cursor = Tick(
            start_tick
                .as_i64()
                .saturating_sub(SEARCH_BACKTRACK_TICKS)
                .max(0),
        );
        let max_steps = len.saturating_add(8);

        for _ in 0..max_steps {
            let (beat_tick, is_downbeat) = tempo_map.beat_at_or_after(cursor);
            let beat_frame = tempo_map.tick_to_frame(beat_tick).as_i64();
            if beat_frame >= seg_end {
                break;
            }
            if beat_frame >= seg_start {
                let offset = (beat_frame - seg_start) as usize;
                if offset > sample_cursor {
                    self.render_click_range(sample_cursor, offset, out_left, out_right);
                    sample_cursor = offset;
                }
                if self.last_beat_tick != Some(beat_tick.as_i64()) {
                    self.last_beat_tick = Some(beat_tick.as_i64());
                    self.trigger_click(is_downbeat);
                }
            }
            let next_cursor = Tick(beat_tick.as_i64().saturating_add(1));
            if next_cursor <= cursor {
                break;
            }
            cursor = next_cursor;
        }

        self.render_click_range(sample_cursor, len, out_left, out_right);
    }

    fn render_click_range(
        &mut self,
        start: usize,
        end: usize,
        out_left: &mut [f32],
        out_right: &mut [f32],
    ) {
        if self.active_samples == 0 || start >= end {
            return;
        }
        let max_samples = (end - start).min(self.active_samples as usize);
        for i in start..(start + max_samples) {
            let raw = (self.phase * TAU).sin() * self.env * self.gain;
            let sample = safe_clamp_f32(raw, -1.0, 1.0);
            out_left[i] = safe_clamp_f32(out_left[i] + sample, -1.0, 1.0);
            out_right[i] = safe_clamp_f32(out_right[i] + sample, -1.0, 1.0);
            self.phase += self.phase_inc;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
            self.env *= self.env_decay;
            self.active_samples -= 1;
        }
    }

    #[inline]
    fn effective_sample_rate(&self) -> f32 {
        if self.sample_rate.is_finite() && self.sample_rate > 0.0 {
            self.sample_rate
        } else {
            SampleRate::DEFAULT.as_f32()
        }
    }
}

/// 查询位于或早于 `frame` 的最近拍边界 `(beat_tick, is_bar_downbeat)`（零分配）。
fn beat_at_or_before(tempo_map: &TempoMap, frame: i64) -> (Tick, bool) {
    if frame <= 0 {
        return (Tick::ZERO, true);
    }
    let mut tick = tempo_map.frame_to_tick(Frame(frame)).max(Tick::ZERO);
    for _ in 0..4 {
        let pos = tempo_map.bar_beat_at_tick(tick);
        let beat_tick = Tick(tick.as_i64().saturating_sub(pos.tick_in_beat).max(0));
        if tempo_map.tick_to_frame(beat_tick).as_i64() <= frame || beat_tick.as_i64() == 0 {
            let (next_tick, next_downbeat) =
                tempo_map.beat_at_or_after(Tick(beat_tick.as_i64().saturating_add(1)));
            if tempo_map.tick_to_frame(next_tick).as_i64() <= frame {
                return (next_tick, next_downbeat);
            }
            return (beat_tick, pos.beat == 1);
        }
        tick = Tick(beat_tick.as_i64().saturating_sub(1));
    }
    (Tick::ZERO, true)
}

impl Default for MetronomeState {
    fn default() -> Self {
        Self::new(SampleRate::DEFAULT)
    }
}
