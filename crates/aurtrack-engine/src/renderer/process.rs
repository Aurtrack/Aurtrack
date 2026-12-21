use aurtrack_core::{
    DEFAULT_BLOCK_SIZE, EventBuffer, Frame, NoteEvent, ProcessContext, SampleRate, StereoBlock,
    Tempo,
};
use aurtrack_doc::TrackKind;

use super::routing::{BusTargets, SendStage, accumulate_to_target, route_sends_for_stage};
use super::scheduler::{collect_track_notes, mix_audio_clips, run_device_chain};
use crate::control::{MAX_TELEMETRY_BUSES, MAX_TELEMETRY_TRACKS};
use crate::metronome::MetronomeState;
use crate::mixer::{ChannelAutomation, sanitize_sample};
use crate::session::{CompiledBus, CompiledTrack, ExecStep, PreparedSession};

/// 单子段预分配事件容量上限，音频线程只清零复用，绝不扩容。
const TRACK_NOTE_BUFFER_CAPACITY: usize = 256;
const DEVICE_PARAM_BUFFER_CAPACITY: usize = 256;

/// 音频线程预分配的工作缓冲组，保证整个多轨混音管线严格零堆分配。
#[derive(Debug)]
pub(crate) struct ScratchBuffers {
    pub(crate) work_a: StereoBlock,
    pub(crate) work_b: StereoBlock,
    pub(super) scratch_send: StereoBlock,
    pub(crate) scratch_sidechain: StereoBlock,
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
            scratch_sidechain: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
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
    for tap in &mut session.sidechain_taps {
        let _ = tap.set_frames(spec.seg_len);
        tap.clear();
    }

    // 按统一轨道/总线/侧链 DAG 拓扑序推进执行，确保所有侧链抽头与上游总线均先于消费者就绪。
    for step_idx in 0..session.exec_order.len() {
        match session.exec_order[step_idx] {
            ExecStep::Track(track_idx) => {
                let track_peak = process_single_track(
                    &mut session.tracks[track_idx],
                    &mut session.buses,
                    &mut session.sidechain_taps,
                    scratch,
                    spec,
                );
                peaks.merge_track(track_idx, track_peak);
            },
            ExecStep::Bus(bus_idx) => {
                let (before, rest) = session.buses.split_at_mut(bus_idx);
                let Some((bus, after)) = rest.split_first_mut() else {
                    continue;
                };
                let bus_peak = process_single_bus(
                    bus,
                    before,
                    after,
                    bus_idx + 1,
                    &mut session.sidechain_taps,
                    scratch,
                    spec,
                );
                peaks.merge_bus(bus.project_index, bus_peak);
            },
        }
    }

    let master_peak = finalize_master_output(session, scratch, spec, out_left, out_right);
    peaks.merge_master(master_peak);
    // 在总输出定型之后叠加节拍器，避免总推子衰减或静音影响监听点击，并保持输出钳位有限。
    metronome.process_segment(
        spec.seg_start.as_i64(),
        spec.seg_len,
        spec.is_playing,
        &session.tempo_map,
        out_left,
        out_right,
    );
}

fn process_single_track(
    track: &mut CompiledTrack,
    buses: &mut [CompiledBus],
    sidechain_taps: &mut [StereoBlock],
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
        sidechain_taps,
        &mut scratch.work_a,
        &mut scratch.work_b,
        &mut scratch.scratch_sidechain,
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
        sidechain_taps,
        buses,
        &mut scratch.master_buf,
        spec,
    )
}

fn route_track_outputs(
    track: &mut CompiledTrack,
    post_fx: &mut StereoBlock,
    scratch_send: &mut StereoBlock,
    sidechain_taps: &mut [StereoBlock],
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

    // 推子前侧链抽头：采集设备链后、混音台推子前的干净立体声信号。
    capture_sidechain_tap(track.pre_fader_tap_idx, post_fx, sidechain_taps, seg_len);

    let mut targets = BusTargets::all(buses, master_buf);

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

    // 推子后侧链抽头：采集混音台后、主输出 PDC 延迟前的信号（供各下游消费者按需独立对齐）。
    capture_sidechain_tap(track.post_fader_tap_idx, post_fx, sidechain_taps, seg_len);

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
    before_buses: &mut [CompiledBus],
    after_buses: &mut [CompiledBus],
    after_offset: usize,
    sidechain_taps: &mut [StereoBlock],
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
        sidechain_taps,
        &mut scratch.work_a,
        &mut scratch.work_b,
        &mut scratch.scratch_sidechain,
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
        sidechain_taps,
        &mut BusTargets::around_bus(before_buses, after_buses, after_offset, master_buf),
        spec,
    )
}

fn route_bus_outputs(
    bus: &mut CompiledBus,
    bus_out: &mut StereoBlock,
    scratch_send: &mut StereoBlock,
    sidechain_taps: &mut [StereoBlock],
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

    // 总线推子后侧链抽头：采集总线推子后、输出 PDC 延迟前的信号。
    capture_sidechain_tap(bus.post_fader_tap_idx, bus_out, sidechain_taps, seg_len);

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
            &session.sidechain_taps,
            &mut scratch.work_a,
            &mut scratch.work_b,
            &mut scratch.scratch_sidechain,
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

fn capture_sidechain_tap(
    tap_idx: Option<usize>,
    source: &StereoBlock,
    sidechain_taps: &mut [StereoBlock],
    seg_len: usize,
) {
    let Some(idx) = tap_idx else {
        return;
    };
    let Some(tap) = sidechain_taps.get_mut(idx) else {
        return;
    };
    let _ = tap.set_frames(seg_len);
    let src_l = source.left();
    let src_r = source.right();
    let mut dst_slice = tap.as_slice_mut();
    let (dst_l, dst_r) = dst_slice.channels_mut();
    for i in 0..seg_len {
        dst_l[i] = sanitize_sample(src_l[i]);
        dst_r[i] = sanitize_sample(src_r[i]);
    }
}
