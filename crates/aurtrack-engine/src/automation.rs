//! 编译期自动化曲线求值与设备参数事件收集。
//!
//! 全部控制点在控制线程编译期由 960 PPQ `Tick` 换算为精确音频帧 `Frame(i64)` 并按帧严格升序去重；
//! 音频线程仅对只读切片执行二分查找与多项式插值，严格零堆分配、零 `libm` 漂移、零 panic。

use aurtrack_core::{EventBuffer, ParamEvent, SampleRate, Tempo, TempoMap, TimeSignature};
use aurtrack_doc::{AutomationCurve, AutomationLane};

/// 已换算至精确音频帧的单个自动化控制点。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledAutomationPoint {
    pub frame: i64,
    pub value: f64,
    pub curve: AutomationCurve,
}

impl CompiledAutomationPoint {
    /// 构造一个已编译的自动化控制点。
    pub const fn new(frame: i64, value: f64, curve: AutomationCurve) -> Self {
        Self {
            frame,
            value,
            curve,
        }
    }
}

/// 编译后的只读自动化通道：控制点按 `frame` 严格递增排列。
///
/// 当两条不同 `Tick` 的控制点在目标采样率下舍入到同一 `frame` 时，
/// 编译期保留靠后的控制点以维持右连续的 `Step` 跳变语义。
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompiledAutomationLane {
    pub points: Vec<CompiledAutomationPoint>,
}

impl CompiledAutomationLane {
    /// 将文档层 `AutomationLane` 按恒定速度编译为按采样帧严格排序的只读通道。
    ///
    /// 若通道处于禁用状态（`enabled == false`）或不含任何有效有限控制点，返回 `None`。
    pub fn compile(lane: &AutomationLane, tempo: Tempo, sample_rate: SampleRate) -> Option<Self> {
        let tempo_map = TempoMap::constant(tempo, TimeSignature::default(), sample_rate);
        Self::compile_with_tempo_map(lane, &tempo_map)
    }

    /// 按工程预编译的 `TempoMap` 将文档层 `AutomationLane` 编译为按采样帧严格排序的只读通道。
    ///
    /// 若通道处于禁用状态（`enabled == false`）或不含任何有效有限控制点，返回 `None`。
    pub fn compile_with_tempo_map(lane: &AutomationLane, tempo_map: &TempoMap) -> Option<Self> {
        if !lane.enabled || lane.points.is_empty() {
            return None;
        }
        let mut staged: Vec<(i64, usize, CompiledAutomationPoint)> =
            Vec::with_capacity(lane.points.len());
        for (order, point) in lane.points.iter().enumerate() {
            if !point.value.is_finite() {
                continue;
            }
            let frame = tempo_map.tick_to_frame(point.tick).as_i64();
            staged.push((
                point.tick.as_i64(),
                order,
                CompiledAutomationPoint::new(frame, point.value, point.curve),
            ));
        }
        if staged.is_empty() {
            return None;
        }
        staged.sort_by_key(|&(tick, order, _)| (tick, order));
        let raw: Vec<CompiledAutomationPoint> =
            staged.into_iter().map(|(_, _, point)| point).collect();
        let compiled = Self::from_points(raw);
        (!compiled.points.is_empty()).then_some(compiled)
    }

    /// 在控制线程更换采样率时等比缩放控制点帧坐标并保持严格升序去重（同帧保留后者）。
    pub(crate) fn rescale_sample_rate(&mut self, old_rate: SampleRate, new_rate: SampleRate) {
        if old_rate == new_rate || self.points.is_empty() {
            return;
        }
        let ratio = new_rate.as_f64() / old_rate.as_f64();
        let scaled: Vec<CompiledAutomationPoint> = self
            .points
            .iter()
            .map(|pt| {
                let frame = (pt.frame as f64 * ratio).round() as i64;
                CompiledAutomationPoint::new(frame, pt.value, pt.curve)
            })
            .collect();
        *self = Self::from_points(scaled);
    }

    /// 从原始帧坐标控制点构造严格按 `frame` 升序且无重复帧的通道（同帧保留后者）。
    pub fn from_points(mut points: Vec<CompiledAutomationPoint>) -> Self {
        points.retain(|point| point.value.is_finite());
        if points.len() <= 1 {
            return Self { points };
        }
        // 稳定排序确保输入中靠后的同帧点排在右侧，去重时覆盖前者以保持右连续性。
        points.sort_by_key(|point| point.frame);
        let mut write = 0_usize;
        for read in 1..points.len() {
            if points[read].frame == points[write].frame {
                points[write] = points[read];
            } else {
                write += 1;
                points[write] = points[read];
            }
        }
        points.truncate(write + 1);
        Self { points }
    }

    /// 返回当前通道是否不含任何控制点。
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// 在指定采样帧 `frame` 处零分配求值。
    ///
    /// - 空通道返回 `None`；
    /// - `frame <= first.frame` 钳制到首点值；
    /// - `frame >= last.frame` 钳制到末点值；
    /// - 区间内部按左端点曲线形态执行 `Step`、`Linear` 或多项式 `Smooth` 插值。
    #[inline]
    pub fn evaluate_at_frame(&self, frame: i64) -> Option<f64> {
        let first = self.points.first()?;
        if frame <= first.frame {
            return Some(first.value);
        }
        let last = self.points.last()?;
        if frame >= last.frame {
            return Some(last.value);
        }
        // `partition_point` 返回首个 `p.frame > frame` 的索引；
        // 因已排除 `<= first.frame` 与 `>= last.frame`，故恒有 `1 <= upper < points.len()`。
        let upper = self.points.partition_point(|point| point.frame <= frame);
        let left = self.points.get(upper.saturating_sub(1))?;
        let right = self.points.get(upper)?;
        Some(interpolate_points(*left, *right, frame))
    }

    /// 查询半开区间 `[start_frame, end_frame)` 内是否存在至少一个控制点（零分配）。
    #[inline]
    pub fn has_points_in_range(&self, start_frame: i64, end_frame: i64) -> bool {
        if end_frame <= start_frame || self.points.is_empty() {
            return false;
        }
        let idx = self
            .points
            .partition_point(|point| point.frame < start_frame);
        self.points
            .get(idx)
            .is_some_and(|point| point.frame < end_frame)
    }

    /// 为设备参数收集当前子段 `[seg_start, seg_start + seg_len)` 内的自动化事件（零分配）。
    ///
    /// 始终先在 `sample_offset == 0` 写入 `seg_start` 处的精确求值（保证 seek 与循环边界确定性），
    /// 随后按帧序写入全部落在 `seg_start < p.frame < seg_start + seg_len` 内的控制点，
    /// 使 `Step` 跳变与折线拐点精确落在对应采样偏移上。
    pub fn collect_device_param_events(
        &self,
        param_id: u32,
        seg_start: i64,
        seg_len: usize,
        out: &mut EventBuffer,
    ) {
        if seg_len == 0 {
            return;
        }
        let Some(start_value) = self.evaluate_at_frame(seg_start) else {
            return;
        };
        if !out.push_param(ParamEvent::new(0, param_id, start_value)) {
            return;
        }

        let seg_end = seg_start.saturating_add(seg_len as i64);
        let start_idx = self
            .points
            .partition_point(|point| point.frame <= seg_start);
        for point in &self.points[start_idx..] {
            if point.frame >= seg_end {
                break;
            }
            let offset = (point.frame - seg_start) as u32;
            if !out.push_param(ParamEvent::new(offset, param_id, point.value)) {
                break;
            }
        }
    }
}

#[inline]
fn interpolate_points(
    left: CompiledAutomationPoint,
    right: CompiledAutomationPoint,
    frame: i64,
) -> f64 {
    if matches!(left.curve, AutomationCurve::Step) || right.frame <= left.frame {
        return left.value;
    }
    let span = right.frame.saturating_sub(left.frame) as f64;
    let t = frame.saturating_sub(left.frame) as f64 / span;
    match left.curve {
        AutomationCurve::Linear => left.value + (right.value - left.value) * t,
        // 精确多项式 smoothstep，避免跨平台 libm `cos` 漂移，与前端 `automationMath.ts` 逐位一致。
        AutomationCurve::Smooth => {
            let s = t * t * (3.0 - 2.0 * t);
            left.value + (right.value - left.value) * s
        },
        // `Step` 已在上方早退；未来若扩展曲线变体，保守退化为阶跃保持以防音频线程异常。
        _ => left.value,
    }
}
