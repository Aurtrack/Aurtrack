//! 速度与拍号映射表：支持阶跃与线性速度斜坡的解析积分解、零分配实时查询与小节/拍换算。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Frame, SampleRate, TICKS_PER_QUARTER, Tempo, Tick, TimeSignature};

const BPM_EPSILON: f64 = 1e-6;

/// 速度段内变化曲线类型。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TempoCurve {
    /// 阶跃切换：当前段内保持起点 BPM 不变。
    #[default]
    Step,
    /// 线性斜坡：在起止音乐刻之间按刻线性过渡至下一点 BPM。
    Linear,
}

/// 速度事件点，定义某音乐刻上的目标 BPM 与向后过渡曲线。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TempoPoint {
    pub tick: Tick,
    pub bpm: Tempo,
    pub curve: TempoCurve,
}
impl TempoPoint {
    /// 构造一个速度事件点。
    pub const fn new(tick: Tick, bpm: Tempo, curve: TempoCurve) -> Self {
        Self { tick, bpm, curve }
    }
}

/// 拍号事件点，定义某音乐刻起生效的拍号。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimeSigPoint {
    pub tick: Tick,
    pub signature: TimeSignature,
}
impl TimeSigPoint {
    /// 构造一个拍号事件点。
    pub const fn new(tick: Tick, signature: TimeSignature) -> Self {
        Self { tick, signature }
    }
}

/// 音乐位置表示（`bar` 与 `beat` 均从 1 开始，`tick_in_beat` 从 0 开始）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BarBeatPosition {
    pub bar: u32,
    pub beat: u32,
    pub tick_in_beat: i64,
    pub signature: TimeSignature,
}
impl BarBeatPosition {
    /// 构造一个小节-拍-刻位置。
    pub const fn new(bar: u32, beat: u32, tick_in_beat: i64, signature: TimeSignature) -> Self {
        Self {
            bar,
            beat,
            tick_in_beat,
            signature,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TempoSegment {
    start_tick: i64,
    end_tick: Option<i64>,
    start_frame_f64: f64,
    end_frame_f64: Option<f64>,
    start_bpm: f64,
    end_bpm: f64,
    curve: TempoCurve,
}

impl TempoSegment {
    fn linear_params(&self) -> Option<(f64, f64, Option<f64>)> {
        let end_tick = self.end_tick?;
        let db = self.end_bpm - self.start_bpm;
        (self.curve == TempoCurve::Linear && db.abs() > BPM_EPSILON).then_some((
            (end_tick - self.start_tick) as f64,
            db,
            self.end_frame_f64,
        ))
    }

    fn frame_at_tick(&self, tick: i64, sr: f64) -> f64 {
        let dt = (tick - self.start_tick) as f64;
        if let Some((dt_seg, db, _)) = self.linear_params() {
            let bpm = self.start_bpm + db * (dt / dt_seg);
            let scale = (60.0 * sr * dt_seg) / (TICKS_PER_QUARTER as f64 * db);
            self.start_frame_f64 + scale * (bpm / self.start_bpm).ln()
        } else {
            self.start_frame_f64 + dt * ((60.0 * sr) / (self.start_bpm * TICKS_PER_QUARTER as f64))
        }
    }

    fn bpm_at_frame_f64(&self, frame_f64: f64, sr: f64) -> f64 {
        if let Some((dt_seg, db, Some(end_frame))) = self.linear_params() {
            let df = (frame_f64 - self.start_frame_f64)
                .clamp(0.0, (end_frame - self.start_frame_f64).max(0.0));
            let k = (TICKS_PER_QUARTER as f64 * db) / (60.0 * sr * dt_seg);
            let (lo, hi) = (
                self.start_bpm.min(self.end_bpm),
                self.start_bpm.max(self.end_bpm),
            );
            (self.start_bpm * (k * df).exp()).clamp(lo, hi)
        } else {
            self.start_bpm
        }
    }

    fn tick_at_frame(&self, frame_f64: f64, sr: f64) -> f64 {
        if let Some((dt_seg, db, _)) = self.linear_params() {
            let bpm = self.bpm_at_frame_f64(frame_f64, sr);
            self.start_tick as f64 + dt_seg * ((bpm - self.start_bpm) / db)
        } else {
            let tpf = (self.start_bpm * TICKS_PER_QUARTER as f64) / (60.0 * sr);
            self.start_tick as f64 + (frame_f64 - self.start_frame_f64) * tpf
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TimeSigSegment {
    start_tick: i64,
    start_bar: u32,
    signature: TimeSignature,
}

/// 预编译的速度与拍号映射表；全部查询均为 `O(log N)` 二分查找且零堆分配，适用于音频线程。
#[derive(Debug, Clone, PartialEq)]
pub struct TempoMap {
    sample_rate: SampleRate,
    segments: Vec<TempoSegment>,
    time_sigs: Vec<TimeSigSegment>,
}

impl TempoMap {
    /// 构造恒定速度与单一拍号的映射表。
    pub fn constant(tempo: Tempo, signature: TimeSignature, sample_rate: SampleRate) -> Self {
        Self::compile(tempo, signature, &[], &[], sample_rate)
    }

    /// 由基础速度/拍号及事件列表预编译映射表（排序、钳位负刻到 0、同刻保留最后一项）。
    pub fn compile(
        base_tempo: Tempo,
        base_signature: TimeSignature,
        tempo_points: &[TempoPoint],
        time_sig_points: &[TimeSigPoint],
        sample_rate: SampleRate,
    ) -> Self {
        let segments = compile_tempo_segments(base_tempo, tempo_points, sample_rate);
        let time_sigs = compile_time_sig_segments(base_signature, time_sig_points);
        Self {
            sample_rate,
            segments,
            time_sigs,
        }
    }

    /// 返回映射表绑定的采样率。
    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }
    /// 仅当全局速度保持恒定（仅含单段）时返回 `true`。
    pub fn is_constant_tempo(&self) -> bool {
        self.segments.len() == 1
    }
    /// 返回起始刻（tick 0）的有效速度。
    pub fn base_tempo(&self) -> Tempo {
        tempo_clamped(self.segments[0].start_bpm)
    }
    /// 返回起始刻（tick 0）的有效拍号。
    pub fn base_time_signature(&self) -> TimeSignature {
        self.time_sigs[0].signature
    }
    /// 查询指定音乐刻处生效的拍号。
    pub fn time_signature_at_tick(&self, tick: Tick) -> TimeSignature {
        self.time_sig_seg(tick.0).1.signature
    }

    /// 将音乐刻换算为采样精确音频帧；`tick == 0` 返回 `Frame::ZERO`，负刻按首段速度线性外推。
    pub fn tick_to_frame(&self, tick: Tick) -> Frame {
        let sr = self.sample_rate.as_f64();
        if tick.0 <= 0 {
            let fpt = (60.0 * sr) / (self.segments[0].start_bpm * TICKS_PER_QUARTER as f64);
            return Frame((tick.0 as f64 * fpt).round() as i64);
        }
        Frame(
            self.segment_for_tick(tick.0)
                .frame_at_tick(tick.0, sr)
                .round() as i64,
        )
    }

    /// 将音频帧通过解析逆公式反算为最近的音乐刻。
    pub fn frame_to_tick(&self, frame: Frame) -> Tick {
        let sr = self.sample_rate.as_f64();
        if frame.0 <= 0 {
            let tpf = (self.segments[0].start_bpm * TICKS_PER_QUARTER as f64) / (60.0 * sr);
            return Tick((frame.0 as f64 * tpf).round() as i64);
        }
        let f = frame.0 as f64;
        Tick(self.segment_for_frame(f).tick_at_frame(f, sr).round() as i64)
    }

    /// 查询指定音乐刻处的瞬时速度。
    pub fn bpm_at_tick(&self, tick: Tick) -> Tempo {
        if tick.0 <= 0 {
            return tempo_clamped(self.segments[0].start_bpm);
        }
        let seg = self.segment_for_tick(tick.0);
        if let Some((dt_seg, db, _)) = seg.linear_params() {
            return tempo_clamped(seg.start_bpm + db * ((tick.0 - seg.start_tick) as f64 / dt_seg));
        }
        tempo_clamped(seg.start_bpm)
    }

    /// 查询指定音频帧处的瞬时速度（使用解析段公式直接求解）。
    pub fn bpm_at_frame(&self, frame: Frame) -> Tempo {
        if frame.0 <= 0 {
            return tempo_clamped(self.segments[0].start_bpm);
        }
        let f = frame.0 as f64;
        tempo_clamped(
            self.segment_for_frame(f)
                .bpm_at_frame_f64(f, self.sample_rate.as_f64()),
        )
    }

    /// 将音乐刻换算为 1-based 小节、1-based 拍与 0-based 拍内刻偏移。
    pub fn bar_beat_at_tick(&self, tick: Tick) -> BarBeatPosition {
        if tick.0 <= 0 {
            return BarBeatPosition::new(1, 1, 0, self.time_sigs[0].signature);
        }
        let (_, seg) = self.time_sig_seg(tick.0);
        let offset = tick.0 - seg.start_tick;
        let (bar_ticks, beat_ticks) = (ticks_per_bar(seg.signature), ticks_per_beat(seg.signature));
        let bars_in_seg = (offset / bar_ticks).min(i64::from(u32::MAX)) as u32;
        let rem = offset % bar_ticks;
        BarBeatPosition::new(
            seg.start_bar.saturating_add(bars_in_seg),
            ((rem / beat_ticks) as u32).saturating_add(1),
            rem % beat_ticks,
            seg.signature,
        )
    }

    /// 返回大于等于 `tick` 的首个拍边界 `(beat_tick, is_bar_downbeat)`，供节拍器零分配步进。
    pub fn beat_at_or_after(&self, tick: Tick) -> (Tick, bool) {
        if tick.0 <= 0 {
            return (Tick::ZERO, true);
        }
        let (idx, seg) = self.time_sig_seg(tick.0);
        let offset = tick.0 - seg.start_tick;
        let beat_ticks = ticks_per_beat(seg.signature);
        let rem = offset % beat_ticks;
        let cand_offset = if rem == 0 {
            offset
        } else {
            offset.saturating_add(beat_ticks - rem)
        };
        let cand_tick = seg.start_tick.saturating_add(cand_offset);
        if let Some(next_seg) = self.time_sigs.get(idx + 1)
            && cand_tick >= next_seg.start_tick
        {
            return (Tick(next_seg.start_tick), true);
        }
        (
            Tick(cand_tick),
            cand_offset % ticks_per_bar(seg.signature) == 0,
        )
    }

    fn segment_for_tick(&self, tick: i64) -> &TempoSegment {
        &self.segments[self
            .segments
            .partition_point(|s| s.start_tick <= tick)
            .saturating_sub(1)]
    }
    fn segment_for_frame(&self, f: f64) -> &TempoSegment {
        &self.segments[self
            .segments
            .partition_point(|s| s.start_frame_f64 <= f)
            .saturating_sub(1)]
    }
    fn time_sig_seg(&self, tick: i64) -> (usize, &TimeSigSegment) {
        let idx = self
            .time_sigs
            .partition_point(|s| s.start_tick <= tick)
            .saturating_sub(1);
        (idx, &self.time_sigs[idx])
    }
}

impl Default for TempoMap {
    fn default() -> Self {
        Self::constant(
            Tempo::DEFAULT,
            TimeSignature::default(),
            SampleRate::DEFAULT,
        )
    }
}

fn normalize_points<T: Copy>(
    points: &[T],
    tick_of: fn(T) -> Tick,
    zero_tick: fn(T) -> T,
    fallback: T,
) -> Vec<T> {
    let mut sorted: Vec<T> = points
        .iter()
        .copied()
        .map(|pt| if tick_of(pt).0 < 0 { zero_tick(pt) } else { pt })
        .collect();
    sorted.sort_by_key(|&pt| tick_of(pt));
    let mut dedup = Vec::with_capacity(sorted.len() + 1);
    for pt in sorted {
        if let Some(last) = dedup.last_mut()
            && tick_of(*last) == tick_of(pt)
        {
            *last = pt;
        } else {
            dedup.push(pt);
        }
    }
    if dedup.first().is_none_or(|&pt| tick_of(pt).0 > 0) {
        dedup.insert(0, fallback);
    }
    dedup
}

fn compile_tempo_segments(
    base_tempo: Tempo,
    points: &[TempoPoint],
    sample_rate: SampleRate,
) -> Vec<TempoSegment> {
    let default_pt = TempoPoint::new(Tick::ZERO, base_tempo, TempoCurve::Step);
    let dedup = normalize_points(
        points,
        |pt| pt.tick,
        |pt| TempoPoint::new(Tick::ZERO, pt.bpm, pt.curve),
        default_pt,
    );
    let sr = sample_rate.as_f64();
    let mut segments = Vec::with_capacity(dedup.len());
    let mut acc_frame = 0.0_f64;
    for (idx, cur) in dedup.iter().enumerate() {
        let (b0, next) = (cur.bpm.as_f64(), dedup.get(idx + 1));
        let b1 = next
            .filter(|_| cur.curve == TempoCurve::Linear)
            .map_or(b0, |pt| pt.bpm.as_f64());
        let is_linear =
            next.is_some() && cur.curve == TempoCurve::Linear && (b1 - b0).abs() > BPM_EPSILON;
        let mut seg = TempoSegment {
            start_tick: cur.tick.0,
            end_tick: next.map(|pt| pt.tick.0),
            start_frame_f64: acc_frame,
            end_frame_f64: None,
            start_bpm: b0,
            end_bpm: if is_linear { b1 } else { b0 },
            curve: if is_linear {
                TempoCurve::Linear
            } else {
                TempoCurve::Step
            },
        };
        if let Some(end_tick) = seg.end_tick {
            let end_frame = seg.frame_at_tick(end_tick, sr);
            seg.end_frame_f64 = Some(end_frame);
            acc_frame = end_frame;
        }
        segments.push(seg);
    }
    segments
}

fn compile_time_sig_segments(
    base_sig: TimeSignature,
    points: &[TimeSigPoint],
) -> Vec<TimeSigSegment> {
    let default_pt = TimeSigPoint::new(Tick::ZERO, base_sig);
    let dedup = normalize_points(
        points,
        |pt| pt.tick,
        |pt| TimeSigPoint::new(Tick::ZERO, pt.signature),
        default_pt,
    );
    let mut segments = Vec::with_capacity(dedup.len());
    let mut cur_bar: u32 = 1;
    for (idx, pt) in dedup.iter().enumerate() {
        if idx > 0 {
            let prev = dedup[idx - 1];
            let delta = (pt.tick.0 - prev.tick.0).max(0) as u64;
            let elapsed = delta.div_ceil(ticks_per_bar(prev.signature).max(1) as u64);
            cur_bar = cur_bar.saturating_add(elapsed.min(u64::from(u32::MAX)) as u32);
        }
        segments.push(TimeSigSegment {
            start_tick: pt.tick.0,
            start_bar: cur_bar,
            signature: pt.signature,
        });
    }
    segments
}

const fn ticks_per_beat(sig: TimeSignature) -> i64 {
    let tpb = (TICKS_PER_QUARTER * 4)
        / if sig.denominator == 0 {
            4
        } else {
            sig.denominator as i64
        };
    if tpb <= 0 { 1 } else { tpb }
}

const fn ticks_per_bar(sig: TimeSignature) -> i64 {
    ticks_per_beat(sig).saturating_mul(if sig.numerator == 0 {
        1
    } else {
        sig.numerator as i64
    })
}

fn tempo_clamped(bpm: f64) -> Tempo {
    let clamped = if bpm.is_finite() {
        bpm.clamp(Tempo::MIN_BPM, Tempo::MAX_BPM)
    } else {
        Tempo::DEFAULT_BPM
    };
    Tempo::new(clamped).unwrap_or(Tempo::DEFAULT)
}

#[cfg(test)]
#[path = "tempo_map_tests.rs"]
mod tests;
