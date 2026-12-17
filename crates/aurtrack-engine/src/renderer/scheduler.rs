use aurtrack_core::{EventBuffer, Frame, NoteEvent, ParamEvent, ProcessContext, StereoBlock};
use aurtrack_doc::TrackKind;

use crate::session::{CompiledDevice, CompiledTrack, ScheduledAudioClip, ScheduledNoteEvent};

/// 将与当前子段重叠的立体声音频素材片段累加到轨道工作缓冲中（零堆分配）。
pub(crate) fn mix_audio_clips(
    clips: &[ScheduledAudioClip],
    seg_start: Frame,
    seg_len: usize,
    dst_left: &mut [f32],
    dst_right: &mut [f32],
) {
    let seg_end = seg_start.saturating_add(Frame(seg_len as i64));
    for clip in clips {
        if clip.start_frame >= seg_end {
            break;
        }
        if clip.end_frame <= seg_start {
            continue;
        }
        let overlap_start = seg_start.max(clip.start_frame);
        let overlap_end = seg_end.min(clip.end_frame);
        let dst_offset = (overlap_start.as_i64() - seg_start.as_i64()) as usize;
        let src_base = clip
            .source_offset
            .saturating_add((overlap_start.as_i64() - clip.start_frame.as_i64()) as usize);
        let count = (overlap_end.as_i64() - overlap_start.as_i64()) as usize;
        let audio_frames = clip.audio.frames();
        if src_base >= audio_frames {
            continue;
        }
        let copy_len = count.min(audio_frames - src_base).min(seg_len - dst_offset);
        let gain = clip.gain;
        let src_l = &clip.audio.left[src_base..src_base + copy_len];
        let src_r = &clip.audio.right[src_base..src_base + copy_len];
        if clip.fade_in_frames == 0 && clip.fade_out_frames == 0 {
            for i in 0..copy_len {
                dst_left[dst_offset + i] += src_l[i] * gain;
                dst_right[dst_offset + i] += src_r[i] * gain;
            }
            continue;
        }

        let clip_len = clip
            .end_frame
            .as_i64()
            .saturating_sub(clip.start_frame.as_i64())
            .max(0) as u64;
        if clip_len == 0 {
            continue;
        }
        let rel_base = (overlap_start.as_i64() - clip.start_frame.as_i64()) as u64;
        let fade_in = clip.fade_in_frames.min(clip_len);
        let fade_out = clip.fade_out_frames.min(clip_len);
        let fade_out_start = clip_len - fade_out;
        let fade_in_denom = fade_in.max(1) as f32;
        let fade_out_denom = fade_out.max(1) as f32;
        for i in 0..copy_len {
            let rel = rel_base + i as u64;
            let mut fade_gain = 1.0_f32;
            if rel < fade_in {
                fade_gain *= clip.fade_in_curve.evaluate((rel as f32) / fade_in_denom);
            }
            if fade_out > 0 && rel >= fade_out_start {
                let remaining = clip_len.saturating_sub(1).saturating_sub(rel);
                fade_gain *= clip
                    .fade_out_curve
                    .evaluate((remaining as f32) / fade_out_denom);
            }
            dst_left[dst_offset + i] += src_l[i] * gain * fade_gain;
            dst_right[dst_offset + i] += src_r[i] * gain * fade_gain;
        }
    }
}

/// 按确定性时序装配本子段的音符事件：
/// `offset == 0` 上严格保证 `AllNotesOff -> NoteOff -> NoteOn -> Audition`，
/// 其后紧接 `offset > 0` 的已排序时间线事件，全程零排序、零堆分配。
pub(crate) fn collect_track_notes(
    track: &mut CompiledTrack,
    seg_start: Frame,
    seg_len: usize,
    is_playing: bool,
    out: &mut Vec<NoteEvent>,
) {
    out.clear();

    if track.pending_all_notes_off {
        push_note_bounded(out, NoteEvent::AllNotesOff { sample_offset: 0 });
        track.pending_all_notes_off = false;
    }

    let seg_end = seg_start.saturating_add(Frame(seg_len as i64));
    let mut timeline_cursor = 0_usize;
    let timeline_slice = if track.kind == TrackKind::Midi && is_playing {
        let start_idx = track.note_events.partition_point(|ev| ev.frame < seg_start);
        &track.note_events[start_idx..]
    } else {
        &[]
    };

    // 先写入与子段起点重合（sample_offset == 0）的时间线事件。
    while let Some(ev) = timeline_slice.get(timeline_cursor) {
        if ev.frame != seg_start {
            break;
        }
        push_note_bounded(out, scheduled_to_note_event(*ev, 0));
        timeline_cursor += 1;
    }

    // 写入实时试听音符（均落在 sample_offset == 0，暂停状态同样生效）。
    for &event in &track.audition_queue[..track.audition_len] {
        push_note_bounded(out, event);
    }
    track.audition_len = 0;

    // 写入子段内部偏移 > 0 的剩余时间线事件。
    for ev in &timeline_slice[timeline_cursor..] {
        if ev.frame >= seg_end {
            break;
        }
        let offset = (ev.frame.as_i64() - seg_start.as_i64()) as u32;
        push_note_bounded(out, scheduled_to_note_event(*ev, offset));
    }
}

/// 串联执行轨道或总线设备链（乒乓复用 `work_a`/`work_b`，返回最终输出是否落在 `work_a`）。
pub(crate) fn run_device_chain(
    devices: &mut [CompiledDevice],
    ctx: &ProcessContext,
    track_notes: &[NoteEvent],
    work_a: &mut StereoBlock,
    work_b: &mut StereoBlock,
    event_buf: &mut EventBuffer,
) -> bool {
    let mut a_is_current = true;
    for device in devices {
        if device.bypassed {
            continue;
        }
        fill_device_events(device, ctx, track_notes, event_buf);

        let (input, output) = if a_is_current {
            (work_a.as_slice(), work_b.as_slice_mut())
        } else {
            (work_b.as_slice(), work_a.as_slice_mut())
        };
        if device
            .processor
            .process(ctx, input, output, event_buf)
            .is_err()
        {
            // 处理器偶发异常时安全透传原信号，避免音频线程崩溃或输出垃圾样本。
            continue;
        }
        a_is_current = !a_is_current;
    }
    a_is_current
}

fn fill_device_events(
    device: &mut CompiledDevice,
    ctx: &ProcessContext,
    track_notes: &[NoteEvent],
    event_buf: &mut EventBuffer,
) {
    event_buf.clear();
    for &note in track_notes {
        let _ = event_buf.push_note(note);
    }
    let automation_active = ctx.is_playing && ctx.frames > 0 && !device.param_automation.is_empty();
    if device.pending_initial_params {
        for &(param_id, value) in &device.target_params {
            // 播放态下受自动化驱动的参数由下方 `collect_device_param_events` 在 offset 0 精确写入，
            // 跳过静态初始事件可避免重复占位及 CLAP 宿主不稳定排序覆盖自动化首值。
            if automation_active && device.has_param_automation(param_id) {
                continue;
            }
            let _ = event_buf.push_param(ParamEvent::new(0, param_id, value));
        }
        device.pending_initial_params = false;
    }
    for idx in 0..device.pending_param_len {
        let param_ev = device.pending_param_events[idx];
        if automation_active && device.has_param_automation(param_ev.param_id) {
            continue;
        }
        let _ = event_buf.push_param(param_ev);
    }
    device.pending_param_len = 0;

    if automation_active {
        let seg_start = ctx.transport_frame.as_i64();
        for (param_id, lane) in &device.param_automation {
            lane.collect_device_param_events(*param_id, seg_start, ctx.frames, event_buf);
        }
    }
}

fn scheduled_to_note_event(ev: ScheduledNoteEvent, sample_offset: u32) -> NoteEvent {
    if ev.is_note_on {
        NoteEvent::NoteOn {
            sample_offset,
            note_id: ev.note_id,
            pitch: ev.pitch,
            velocity: ev.velocity,
        }
    } else {
        NoteEvent::NoteOff {
            sample_offset,
            note_id: ev.note_id,
            pitch: ev.pitch,
        }
    }
}

fn push_note_bounded(out: &mut Vec<NoteEvent>, event: NoteEvent) {
    if out.len() < out.capacity() {
        out.push(event);
    }
}
