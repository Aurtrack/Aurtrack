use aurtrack_core::{Gain, StereoBlock, safe_clamp_f32};

use crate::automation::CompiledAutomationLane;
use crate::mixer::sanitize_sample;
use crate::session::{BusTarget, CompiledBus, CompiledSend};

/// 发送阶段（推子前或推子后）共享的只读调度参数。
#[derive(Clone, Copy)]
pub(super) struct SendStage<'a> {
    pub(super) pre_fader: bool,
    pub(super) feed_source: bool,
    pub(super) seg_start: i64,
    pub(super) seg_len: usize,
    pub(super) is_playing: bool,
    pub(super) mute_auto: Option<&'a CompiledAutomationLane>,
}

/// 轨道或总线写入其他自定义总线与主总线缓冲的目标集合（零分配、任意拓扑序安全切片视图）。
pub(super) struct BusTargets<'a> {
    before: &'a mut [CompiledBus],
    after: &'a mut [CompiledBus],
    after_offset: usize,
    pub(super) master_buf: &'a mut StereoBlock,
}

impl<'a> BusTargets<'a> {
    /// 为轨道构造覆盖全部自定义总线与主总线的目标视图。
    pub(super) fn all(buses: &'a mut [CompiledBus], master_buf: &'a mut StereoBlock) -> Self {
        let len = buses.len();
        Self {
            before: buses,
            after: &mut [],
            after_offset: len,
            master_buf,
        }
    }

    /// 为指定总线构造排除自身下标、覆盖其余全部自定义总线与主总线的目标视图。
    pub(super) fn around_bus(
        before: &'a mut [CompiledBus],
        after: &'a mut [CompiledBus],
        after_offset: usize,
        master_buf: &'a mut StereoBlock,
    ) -> Self {
        Self {
            before,
            after,
            after_offset,
            master_buf,
        }
    }

    fn bus_mut(&mut self, bus_idx: usize) -> Option<&mut CompiledBus> {
        if bus_idx < self.before.len() {
            self.before.get_mut(bus_idx)
        } else {
            bus_idx
                .checked_sub(self.after_offset)
                .and_then(|rel| self.after.get_mut(rel))
        }
    }
}

/// 轨道或总线单条发送的门控与自动化上下文（仅借用，零堆分配）。
#[derive(Clone, Copy)]
struct SendGate<'a> {
    feed_source: bool,
    seg_start: i64,
    mute_auto: Option<&'a CompiledAutomationLane>,
    gain_auto: Option<&'a CompiledAutomationLane>,
}

/// 按推子前/推子后阶段路由轨道或总线的全部发送，并对齐各自的独立 PDC 延迟线。
pub(super) fn route_sends_for_stage(
    stage: SendStage<'_>,
    sends: &mut [CompiledSend],
    send_gain_auto: &[Option<CompiledAutomationLane>],
    source: &StereoBlock,
    scratch_send: &mut StereoBlock,
    targets: &mut BusTargets<'_>,
) {
    for (idx, send) in sends.iter_mut().enumerate() {
        if send.pre_fader != stage.pre_fader {
            continue;
        }
        let gain_auto = stage
            .is_playing
            .then(|| send_gain_auto.get(idx).and_then(Option::as_ref))
            .flatten();
        let gate = SendGate {
            feed_source: stage.feed_source,
            seg_start: stage.seg_start,
            mute_auto: stage.mute_auto,
            gain_auto,
        };
        route_send_signal(source, scratch_send, send, gate, targets, stage.seg_len);
    }
}

/// 将单条发送信号经自动化门控/增益与独立 PDC 延迟线累加到目标总线。
fn route_send_signal(
    source: &StereoBlock,
    scratch_send: &mut StereoBlock,
    send: &mut CompiledSend,
    gate: SendGate<'_>,
    targets: &mut BusTargets<'_>,
    seg_len: usize,
) {
    let _ = scratch_send.set_frames(seg_len);
    if !gate.feed_source {
        // 静音状态下仍用零样本冲刷 PDC 延迟线，避免后续取消静音时吐出历史残留样本。
        scratch_send.clear();
    } else if gate.mute_auto.is_none() && gate.gain_auto.is_none() {
        scratch_send.as_slice_mut().copy_from(source.as_slice());
    } else {
        fill_automated_send_buffer(source, scratch_send, gate, send.gain, seg_len);
    }
    send.pdc.process_block(scratch_send.as_slice_mut());
    let output_gain = if gate.gain_auto.is_some() {
        1.0
    } else if send.gain <= 0.0 {
        return;
    } else {
        send.gain
    };
    accumulate_to_target(
        send.target,
        scratch_send.left(),
        scratch_send.right(),
        output_gain,
        targets,
        seg_len,
    );
}

fn fill_automated_send_buffer(
    source: &StereoBlock,
    scratch_send: &mut StereoBlock,
    gate: SendGate<'_>,
    static_gain: f32,
    seg_len: usize,
) {
    let src_l = source.left();
    let src_r = source.right();
    let mut dst_slice = scratch_send.as_slice_mut();
    let (dst_l, dst_r) = dst_slice.channels_mut();
    for idx in 0..seg_len {
        let frame = gate.seg_start.saturating_add(idx as i64);
        let muted = gate
            .mute_auto
            .and_then(|lane| lane.evaluate_at_frame(frame))
            .is_some_and(|value| value.is_finite() && value >= 0.5);
        if muted {
            dst_l[idx] = 0.0;
            dst_r[idx] = 0.0;
            continue;
        }
        let scale = gate.gain_auto.map_or(1.0, |lane| {
            lane.evaluate_at_frame(frame).map_or(static_gain, |value| {
                safe_clamp_f32(value as f32, 0.0, Gain::MAX_LINEAR)
            })
        });
        dst_l[idx] = sanitize_sample(src_l[idx]) * scale;
        dst_r[idx] = sanitize_sample(src_r[idx]) * scale;
    }
}

/// 将清洗后的立体声源按固定增益累加至指定目标总线或主总线缓冲。
pub(super) fn accumulate_to_target(
    target: BusTarget,
    src_left: &[f32],
    src_right: &[f32],
    gain: f32,
    targets: &mut BusTargets<'_>,
    seg_len: usize,
) {
    match target {
        BusTarget::Master => {
            let mut master_slice = targets.master_buf.as_slice_mut();
            let (dst_l, dst_r) = master_slice.channels_mut();
            add_scaled_stereo(dst_l, dst_r, src_left, src_right, gain, seg_len);
        },
        BusTarget::Bus(bus_idx) => {
            if let Some(bus) = targets.bus_mut(bus_idx) {
                let mut bus_slice = bus.buffer.as_slice_mut();
                let (dst_l, dst_r) = bus_slice.channels_mut();
                add_scaled_stereo(dst_l, dst_r, src_left, src_right, gain, seg_len);
            }
        },
    }
}

/// 将清洗后的立体声源按标量增益就地累加到目标左右切片。
pub(super) fn add_scaled_stereo(
    dst_left: &mut [f32],
    dst_right: &mut [f32],
    src_left: &[f32],
    src_right: &[f32],
    gain: f32,
    frames: usize,
) {
    for idx in 0..frames {
        dst_left[idx] += sanitize_sample(src_left[idx]) * gain;
        dst_right[idx] += sanitize_sample(src_right[idx]) * gain;
    }
}
