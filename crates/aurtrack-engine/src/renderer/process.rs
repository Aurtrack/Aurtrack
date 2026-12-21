use aurtrack_core::{
    DEFAULT_BLOCK_SIZE, EventBuffer, Frame, NoteEvent, ProcessContext, SampleRate, StereoBlock,
    Tempo, TimeSignature,
};
use aurtrack_doc::TrackKind;

use super::routing::{BusTargets, SendStage, accumulate_to_target, route_sends_for_stage};
use super::scheduler::{collect_track_notes, mix_audio_clips, run_device_chain};
use crate::control::{MAX_TELEMETRY_BUSES, MAX_TELEMETRY_TRACKS};
use crate::metronome::MetronomeState;
use crate::mixer::{ChannelAutomation, sanitize_sample};
use crate::session::{CompiledBus, CompiledTrack, PreparedSession};

/// 单子段预分配事件容量上限，音频线程只清零复用，绝不扩容。
const TRACK_NOTE_BUFFER_CAPACITY: usize = 256;
const DEVICE_PARAM_BUFFER_CAPACITY: usize = 256;

/// 音频线程预分配的工作缓冲组，保证整个多轨混音管线严格零堆分配。
#[derive(Debug)]
pub(crate) struct ScratchBuffers {
    pub(crate) work_a: StereoBlock,
    pub(crate) work_b: StereoBlock,
    pub(super) scratch_send: StereoBlock,
    pub(super) master_buf: StereoBlock,
    pub(crate) track_notes: Vec<NoteEvent>,
    pub(crate) device_events: EventBuffer,
}

impl ScratchBuffers {
    pub(crate) fn allocate() -> Self {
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
    pub(super) time_signature: TimeSignature,
    pub(super) seg_start: Frame,
    pub(super) seg_len: usize,
    pub(super) is_playing: bool,
    pub(super) any_track_solo: bool,
    pub(super) any_bus_solo: bool,
}

/// 单个子段的峰值汇总结构（用于在外部 64 帧块跨越循环边界时合并两段峰值）。
pub(super) struct SegmentPeaks {
    pub(super) master: (f32, f32),
    pub(super) track_count: usize,
    pub(super) tracks: [(f32, f32); MAX_TELEMETRY_TRACKS],
    pub(super) bus_count: usize,
    pub(super) buses: [(f32, f32); MAX_TELEMETRY_BUSES],
}

impl SegmentPeaks {
    pub(super) const fn empty(track_count: usize, bus_count: usize) -> Self {
        let clamped_tracks = if track_count <= MAX_TELEMETRY_TRACKS {
            track_count
        } else {
            MAX_TELEMETRY_TRACKS
        };
        let clamped_buses = if bus_count <= MAX_TELEMETRY_BUSES {
            bus_count
        } else {
            MAX_TELEMETRY_BUSES
        };
        Self {
            master: (0.0, 0.0),
            track_count: clamped_tracks,
            tracks: [(0.0, 0.0); MAX_TELEMETRY_TRACKS],
            bus_count: clamped_buses,
            buses: [(0.0, 0.0); MAX_TELEMETRY_BUSES],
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

    pub(super) fn merge_bus(&mut self, index: usize, peak: (f32, f32)) {
        if index < self.bus_count {
            self.buses[index].0 = self.buses[index].0.max(peak.0);
            self.buses[index].1 = self.buses[index].1.max(peak.1);
        }
    }
}

/// 执行单个长度不超过 `DEFAULT_BLOCK_SIZE` 的连续立体声子段完整混音管线。
pub(super) fn render_segment(
    session: &mut PreparedSession,
    scratch: &mut ScratchBuffers,
    metronome: &mut MetronomeState,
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

    for bus_idx in 0..session.buses.len() {
        let (head, downstream_buses) = session.buses.split_at_mut(bus_idx + 1);
        let bus = &mut head[bus_idx];
        let bus_peak = process_single_bus(bus, bus_idx + 1, downstream_buses, scratch, spec);
        peaks.merge_bus(bus.project_index, bus_peak);
    }

    let master_peak = finalize_master_output(session, scratch, spec, out_left, out_right);
    peaks.merge_master(master_peak);
    // 在总输出定型之后叠加节拍器，避免总推子衰减或静音影响监听点击，并保持输出钳位有限。
    metronome.process_segment(
        spec.seg_start.as_i64(),
        spec.seg_len,
        spec.is_playing,
        spec.tempo,
        spec.time_signature,
        out_left,
        out_right,
    );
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

    if (track.kind == TrackKind::Audio || track.is_frozen) && spec.is_playing {
        let mut work_a_slice = scratch.work_a.as_slice_mut();
        let (left, right) = work_a_slice.channels_mut();
        mix_audio_clips(&track.audio_clips, spec.seg_start, seg_len, left, right);
    }

    if track.is_frozen {
        scratch.track_notes.clear();
        track.audition_len = 0;
        track.pending_all_notes_off = false;
    } else {
        collect_track_notes(
            track,
            spec.seg_start,
            seg_len,
            spec.is_playing,
            &mut scratch.track_notes,
        );
    }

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
    let seg_start = spec.seg_start.as_i64();
    let active_mute_auto = spec
        .is_playing
        .then_some(track.mute_auto.as_ref())
        .flatten();
    let solo_allows = !spec.any_track_solo || track.mixer.solo;

    let mut targets = BusTargets {
        buses,
        bus_index_offset: 0,
        master_buf,
    };

    // 推子前发送：忽略轨道推子增益与声像，仅受轨级 Mute/Solo 门控并走独立 PDC 延迟线。
    let pre_fader_audible = if active_mute_auto.is_some() {
        solo_allows
    } else {
        track.mixer.is_effectively_audible(spec.any_track_solo)
    };
    let pre_fader_mute_auto = pre_fader_audible.then_some(active_mute_auto).flatten();
    route_sends_for_stage(
        SendStage {
            pre_fader: true,
            feed_source: pre_fader_audible,
            seg_start,
            seg_len,
            is_playing: spec.is_playing,
            mute_auto: pre_fader_mute_auto,
        },
        &mut track.sends,
        &track.send_gain_auto,
        post_fx,
        scratch_send,
        &mut targets,
    );

    // 应用轨道立体声增益/声像/Mute/Solo（命中自动化时按采样求值，否则走平滑快路径）。
    let track_auto = ChannelAutomation::for_segment(
        spec.is_playing,
        track.gain_auto.as_ref(),
        track.pan_auto.as_ref(),
        track.mute_auto.as_ref(),
    );
    let track_peak = {
        let mut post_fx_slice = post_fx.as_slice_mut();
        let (post_l, post_r) = post_fx_slice.channels_mut();
        track.mixer.apply_with_automation(
            post_l,
            post_r,
            seg_start,
            spec.any_track_solo,
            track_auto,
        )
    };

    // 推子后发送：使用推子后信号并走各自独立 PDC 延迟线。
    route_sends_for_stage(
        SendStage {
            pre_fader: false,
            feed_source: true,
            seg_start,
            seg_len,
            is_playing: spec.is_playing,
            mute_auto: None,
        },
        &mut track.sends,
        &track.send_gain_auto,
        post_fx,
        scratch_send,
        &mut targets,
    );

    // 轨道主输出经过主输出 PDC 延迟对齐后混入目标总线。
    track.output_pdc.process_block(post_fx.as_slice_mut());
    accumulate_to_target(
        track.output_bus,
        post_fx.left(),
        post_fx.right(),
        1.0,
        &mut targets,
        seg_len,
    );

    track_peak
}

fn process_single_bus(
    bus: &mut CompiledBus,
    bus_index_offset: usize,
    downstream_buses: &mut [CompiledBus],
    scratch: &mut ScratchBuffers,
    spec: SegmentSpec,
) -> (f32, f32) {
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

    let (bus_out, scratch_send, master_buf) = if a_is_current {
        (
            &mut scratch.work_a,
            &mut scratch.scratch_send,
            &mut scratch.master_buf,
        )
    } else {
        (
            &mut scratch.work_b,
            &mut scratch.scratch_send,
            &mut scratch.master_buf,
        )
    };

    route_bus_outputs(
        bus,
        bus_out,
        scratch_send,
        &mut BusTargets {
            buses: downstream_buses,
            bus_index_offset,
            master_buf,
        },
        spec,
    )
}

fn route_bus_outputs(
    bus: &mut CompiledBus,
    bus_out: &mut StereoBlock,
    scratch_send: &mut StereoBlock,
    targets: &mut BusTargets<'_>,
    spec: SegmentSpec,
) -> (f32, f32) {
    let seg_len = spec.seg_len;
    let seg_start = spec.seg_start.as_i64();
    let active_mute_auto = spec.is_playing.then_some(bus.mute_auto.as_ref()).flatten();
    let solo_allows = !spec.any_bus_solo || bus.mixer.solo;

    // 推子前发送：忽略总线推子增益与声像，仅受总线 Mute/Solo 门控并走独立 PDC 延迟线。
    let pre_fader_audible = if active_mute_auto.is_some() {
        solo_allows
    } else {
        bus.mixer.is_effectively_audible(spec.any_bus_solo)
    };
    let pre_fader_mute_auto = pre_fader_audible.then_some(active_mute_auto).flatten();
    route_sends_for_stage(
        SendStage {
            pre_fader: true,
            feed_source: pre_fader_audible,
            seg_start,
            seg_len,
            is_playing: spec.is_playing,
            mute_auto: pre_fader_mute_auto,
        },
        &mut bus.sends,
        &bus.send_gain_auto,
        bus_out,
        scratch_send,
        targets,
    );

    let bus_auto = ChannelAutomation::for_segment(
        spec.is_playing,
        bus.gain_auto.as_ref(),
        bus.pan_auto.as_ref(),
        bus.mute_auto.as_ref(),
    );
    let bus_peak = {
        let mut bus_out_slice = bus_out.as_slice_mut();
        let (bus_l, bus_r) = bus_out_slice.channels_mut();
        bus.mixer
            .apply_with_automation(bus_l, bus_r, seg_start, spec.any_bus_solo, bus_auto)
    };

    // 推子后发送：使用推子后总线信号并走各自独立 PDC 延迟线。
    route_sends_for_stage(
        SendStage {
            pre_fader: false,
            feed_source: true,
            seg_start,
            seg_len,
            is_playing: spec.is_playing,
            mute_auto: None,
        },
        &mut bus.sends,
        &bus.send_gain_auto,
        bus_out,
        scratch_send,
        targets,
    );

    // 总线主输出经 PDC 延迟对齐后累加至下游目标总线或主总线。
    bus.output_pdc.process_block(bus_out.as_slice_mut());
    accumulate_to_target(
        bus.output_bus,
        bus_out.left(),
        bus_out.right(),
        1.0,
        targets,
        seg_len,
    );

    bus_peak
}

fn finalize_master_output(
    session: &mut PreparedSession,
    scratch: &mut ScratchBuffers,
    spec: SegmentSpec,
    out_left: &mut [f32],
    out_right: &mut [f32],
) -> (f32, f32) {
    let master_out = if session.master_devices.is_empty() {
        &mut scratch.master_buf
    } else {
        let _ = scratch.work_a.set_frames(spec.seg_len);
        let _ = scratch.work_b.set_frames(spec.seg_len);
        scratch
            .work_a
            .as_slice_mut()
            .copy_from(scratch.master_buf.as_slice());
        let ctx = ProcessContext::new(
            spec.sample_rate,
            spec.seg_len,
            spec.seg_start,
            spec.tempo,
            spec.is_playing,
        );
        let a_is_current = run_device_chain(
            &mut session.master_devices,
            &ctx,
            &[],
            &mut scratch.work_a,
            &mut scratch.work_b,
            &mut scratch.device_events,
        );
        if a_is_current {
            &mut scratch.work_a
        } else {
            &mut scratch.work_b
        }
    };

    let master_auto = ChannelAutomation::for_segment(
        spec.is_playing,
        session.master_gain_auto.as_ref(),
        session.master_pan_auto.as_ref(),
        None,
    );
    let peak = {
        let mut master_slice = master_out.as_slice_mut();
        let (master_l, master_r) = master_slice.channels_mut();
        session.master_mixer.apply_with_automation(
            master_l,
            master_r,
            spec.seg_start.as_i64(),
            false,
            master_auto,
        )
    };
    let src_l = master_out.left();
    let src_r = master_out.right();
    for idx in 0..spec.seg_len {
        out_left[idx] = sanitize_sample(src_l[idx]);
        out_right[idx] = sanitize_sample(src_r[idx]);
    }
    peak
}
