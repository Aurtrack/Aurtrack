use aurtrack_core::{
    DEFAULT_BLOCK_SIZE, EventBuffer, Frame, NoteEvent, ProcessContext, SampleRate, StereoBlock,
    Tempo,
};
use aurtrack_doc::TrackKind;

use super::scheduler::{collect_track_notes, mix_audio_clips, run_device_chain};
use crate::control::MAX_TELEMETRY_TRACKS;
use crate::mixer::sanitize_sample;
use crate::session::{BusTarget, CompiledBus, CompiledSend, CompiledTrack, PreparedSession};

/// 单子段预分配事件容量上限，音频线程只清零复用，绝不扩容。
const TRACK_NOTE_BUFFER_CAPACITY: usize = 256;
const DEVICE_PARAM_BUFFER_CAPACITY: usize = 64;

/// 音频线程预分配的工作缓冲组，保证整个多轨混音管线严格零堆分配。
#[derive(Debug)]
pub(super) struct ScratchBuffers {
    pub(super) work_a: StereoBlock,
    pub(super) work_b: StereoBlock,
    pub(super) scratch_send: StereoBlock,
    pub(super) master_buf: StereoBlock,
    pub(super) track_notes: Vec<NoteEvent>,
    pub(super) device_events: EventBuffer,
}

impl ScratchBuffers {
    pub(super) fn allocate() -> Self {
        Self {
            work_a: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
            work_b: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
            scratch_send: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
            master_buf: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
            track_notes: Vec::with_capacity(TRACK_NOTE_BUFFER_CAPACITY),
            device_events: EventBuffer::with_capacity(
                TRACK_NOTE_BUFFER_CAPACITY,
                DEVICE_PARAM_BUFFER_CAPACITY,
            ),
        }
    }
}

/// 单个子段的只读时间与全局走带参数打包。
#[derive(Clone, Copy)]
pub(super) struct SegmentSpec {
    pub(super) sample_rate: SampleRate,
    pub(super) tempo: Tempo,
    pub(super) seg_start: Frame,
    pub(super) seg_len: usize,
    pub(super) is_playing: bool,
    pub(super) any_track_solo: bool,
}

/// 单个子段的峰值汇总结构（用于在外部 64 帧块跨越循环边界时合并两段峰值）。
pub(super) struct SegmentPeaks {
    pub(super) master: (f32, f32),
    pub(super) track_count: usize,
    pub(super) tracks: [(f32, f32); MAX_TELEMETRY_TRACKS],
}

impl SegmentPeaks {
    pub(super) const fn empty(track_count: usize) -> Self {
        let clamped = if track_count <= MAX_TELEMETRY_TRACKS {
            track_count
        } else {
            MAX_TELEMETRY_TRACKS
        };
        Self {
            master: (0.0, 0.0),
            track_count: clamped,
            tracks: [(0.0, 0.0); MAX_TELEMETRY_TRACKS],
        }
    }

    pub(super) fn merge_master(&mut self, peak: (f32, f32)) {
        self.master.0 = self.master.0.max(peak.0);
        self.master.1 = self.master.1.max(peak.1);
    }

    pub(super) fn merge_track(&mut self, index: usize, peak: (f32, f32)) {
        if index < self.track_count {
            self.tracks[index].0 = self.tracks[index].0.max(peak.0);
            self.tracks[index].1 = self.tracks[index].1.max(peak.1);
        }
    }
}

/// 执行单个长度不超过 `DEFAULT_BLOCK_SIZE` 的连续立体声子段完整混音管线。
pub(super) fn render_segment(
    session: &mut PreparedSession,
    scratch: &mut ScratchBuffers,
    spec: SegmentSpec,
    out_left: &mut [f32],
    out_right: &mut [f32],
    peaks: &mut SegmentPeaks,
) {
    if spec.seg_len == 0 {
        return;
    }

    let _ = scratch.master_buf.set_frames(spec.seg_len);
    scratch.master_buf.clear();
    for bus in &mut session.buses {
        let _ = bus.buffer.set_frames(spec.seg_len);
        bus.buffer.clear();
    }

    for (track_idx, track) in session.tracks.iter_mut().enumerate() {
        let track_peak = process_single_track(track, &mut session.buses, scratch, spec);
        peaks.merge_track(track_idx, track_peak);
    }

    for bus in &mut session.buses {
        process_single_bus(bus, scratch, spec);
    }

    let master_peak = finalize_master_output(
        session,
        &mut scratch.master_buf,
        spec.seg_len,
        out_left,
        out_right,
    );
    peaks.merge_master(master_peak);
}

fn process_single_track(
    track: &mut CompiledTrack,
    buses: &mut [CompiledBus],
    scratch: &mut ScratchBuffers,
    spec: SegmentSpec,
) -> (f32, f32) {
    let seg_len = spec.seg_len;
    let _ = scratch.work_a.set_frames(seg_len);
    let _ = scratch.work_b.set_frames(seg_len);
    scratch.work_a.clear();

    if track.kind == TrackKind::Audio && spec.is_playing {
        let mut work_a_slice = scratch.work_a.as_slice_mut();
        let (left, right) = work_a_slice.channels_mut();
        mix_audio_clips(&track.audio_clips, spec.seg_start, seg_len, left, right);
    }

    collect_track_notes(
        track,
        spec.seg_start,
        seg_len,
        spec.is_playing,
        &mut scratch.track_notes,
    );

    let ctx = ProcessContext::new(
        spec.sample_rate,
        seg_len,
        spec.seg_start,
        spec.tempo,
        spec.is_playing,
    );
    let a_is_current = run_device_chain(
        &mut track.devices,
        &ctx,
        &scratch.track_notes,
        &mut scratch.work_a,
        &mut scratch.work_b,
        &mut scratch.device_events,
    );

    let post_fx = if a_is_current {
        &mut scratch.work_a
    } else {
        &mut scratch.work_b
    };

    route_track_outputs(
        track,
        post_fx,
        &mut scratch.scratch_send,
        buses,
        &mut scratch.master_buf,
        spec,
    )
}

fn route_track_outputs(
    track: &mut CompiledTrack,
    post_fx: &mut StereoBlock,
    scratch_send: &mut StereoBlock,
    buses: &mut [CompiledBus],
    master_buf: &mut StereoBlock,
    spec: SegmentSpec,
) -> (f32, f32) {
    let seg_len = spec.seg_len;

    // 推子前发送：忽略轨道推子增益与声像，仅受轨级 Mute/Solo 门控并走独立 PDC 延迟线。
    let pre_fader_audible = track.mixer.is_effectively_audible(spec.any_track_solo);
    for send in &mut track.sends {
        if send.pre_fader {
            route_send_signal(
                post_fx,
                scratch_send,
                send,
                pre_fader_audible,
                buses,
                master_buf,
                seg_len,
            );
        }
    }

    // 应用轨道平滑立体声增益/声像/Mute/Solo，得到推子后信号与本轨峰值。
    let track_peak = {
        let mut post_fx_slice = post_fx.as_slice_mut();
        let (post_l, post_r) = post_fx_slice.channels_mut();
        track.mixer.apply_in_place(post_l, post_r)
    };

    // 推子后发送：使用推子后信号并走各自独立 PDC 延迟线。
    for send in &mut track.sends {
        if !send.pre_fader {
            route_send_signal(
                post_fx,
                scratch_send,
                send,
                true,
                buses,
                master_buf,
                seg_len,
            );
        }
    }

    // 轨道主输出经过主输出 PDC 延迟对齐后混入目标总线。
    track.output_pdc.process_block(post_fx.as_slice_mut());
    accumulate_to_target(
        track.output_bus,
        post_fx.left(),
        post_fx.right(),
        1.0,
        buses,
        master_buf,
        seg_len,
    );

    track_peak
}

fn process_single_bus(bus: &mut CompiledBus, scratch: &mut ScratchBuffers, spec: SegmentSpec) {
    let seg_len = spec.seg_len;
    let _ = scratch.work_a.set_frames(seg_len);
    let _ = scratch.work_b.set_frames(seg_len);
    scratch
        .work_a
        .as_slice_mut()
        .copy_from(bus.buffer.as_slice());

    let ctx = ProcessContext::new(
        spec.sample_rate,
        seg_len,
        spec.seg_start,
        spec.tempo,
        spec.is_playing,
    );
    let a_is_current = run_device_chain(
        &mut bus.devices,
        &ctx,
        &[],
        &mut scratch.work_a,
        &mut scratch.work_b,
        &mut scratch.device_events,
    );

    let bus_out = if a_is_current {
        &mut scratch.work_a
    } else {
        &mut scratch.work_b
    };

    {
        let mut bus_out_slice = bus_out.as_slice_mut();
        let (bus_l, bus_r) = bus_out_slice.channels_mut();
        let _ = bus.mixer.apply_in_place(bus_l, bus_r);
    }
    bus.output_pdc.process_block(bus_out.as_slice_mut());
    {
        let mut master_slice = scratch.master_buf.as_slice_mut();
        let (master_l, master_r) = master_slice.channels_mut();
        add_scaled_stereo(
            master_l,
            master_r,
            bus_out.left(),
            bus_out.right(),
            1.0,
            seg_len,
        );
    }
}

fn finalize_master_output(
    session: &mut PreparedSession,
    master_buf: &mut StereoBlock,
    seg_len: usize,
    out_left: &mut [f32],
    out_right: &mut [f32],
) -> (f32, f32) {
    let peak = {
        let mut master_slice = master_buf.as_slice_mut();
        let (master_l, master_r) = master_slice.channels_mut();
        session.master_mixer.apply_in_place(master_l, master_r)
    };
    let src_l = master_buf.left();
    let src_r = master_buf.right();
    for idx in 0..seg_len {
        out_left[idx] = sanitize_sample(src_l[idx]);
        out_right[idx] = sanitize_sample(src_r[idx]);
    }
    peak
}

fn route_send_signal(
    source: &StereoBlock,
    scratch_send: &mut StereoBlock,
    send: &mut CompiledSend,
    feed_source: bool,
    buses: &mut [CompiledBus],
    master_buf: &mut StereoBlock,
    seg_len: usize,
) {
    let _ = scratch_send.set_frames(seg_len);
    if feed_source {
        scratch_send.as_slice_mut().copy_from(source.as_slice());
    } else {
        // 静音状态下仍用零样本冲刷 PDC 延迟线，避免后续取消静音时吐出历史残留样本。
        scratch_send.clear();
    }
    send.pdc.process_block(scratch_send.as_slice_mut());
    if send.gain <= 0.0 {
        return;
    }
    accumulate_to_target(
        send.target,
        scratch_send.left(),
        scratch_send.right(),
        send.gain,
        buses,
        master_buf,
        seg_len,
    );
}

fn accumulate_to_target(
    target: BusTarget,
    src_left: &[f32],
    src_right: &[f32],
    gain: f32,
    buses: &mut [CompiledBus],
    master_buf: &mut StereoBlock,
    seg_len: usize,
) {
    match target {
        BusTarget::Master => {
            let mut master_slice = master_buf.as_slice_mut();
            let (dst_l, dst_r) = master_slice.channels_mut();
            add_scaled_stereo(dst_l, dst_r, src_left, src_right, gain, seg_len);
        },
        BusTarget::Bus(bus_idx) => {
            if let Some(bus) = buses.get_mut(bus_idx) {
                let mut bus_slice = bus.buffer.as_slice_mut();
                let (dst_l, dst_r) = bus_slice.channels_mut();
                add_scaled_stereo(dst_l, dst_r, src_left, src_right, gain, seg_len);
            }
        },
    }
}

fn add_scaled_stereo(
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
