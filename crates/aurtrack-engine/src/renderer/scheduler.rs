use aurtrack_core::{EventBuffer, Frame, NoteEvent, ParamEvent, ProcessContext, StereoBlock};
use aurtrack_doc::TrackKind;
use aurtrack_media::hermite4_sample;

use crate::session::{
    CompiledDevice, CompiledTrack, ScheduledAudioClip, ScheduledExprKind, ScheduledMidiExpr,
    ScheduledNoteEvent,
};

/// 将与当前子段重叠的立体声音频素材片段累加到轨道工作缓冲中（零堆分配）。
pub(crate) fn mix_audio_clips(
    clips: &[ScheduledAudioClip],
    seg_start: Frame,
    seg_len: usize,
    dst_left: &mut [f32],
    dst_right: &mut [f32],
) {
    let valid_len = seg_len.min(dst_left.len()).min(dst_right.len());
    let seg_end = seg_start.saturating_add(Frame(valid_len as i64));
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
        let count = ((overlap_end.as_i64() - overlap_start.as_i64()).max(0) as usize)
            .min(valid_len.saturating_sub(dst_offset));
        if count == 0 {
            continue;
        }

        if !clip.reversed && (clip.effective_rate - 1.0).abs() <= 1e-6 {
            mix_audio_clip_unity(clip, overlap_start, dst_offset, count, dst_left, dst_right);
        } else {
            mix_audio_clip_general(clip, overlap_start, dst_offset, count, dst_left, dst_right);
        }
    }
}

/// 单位倍速正向回放快路径：直接整数索引读取，保持既有工程逐位一致。
fn mix_audio_clip_unity(
    clip: &ScheduledAudioClip,
    overlap_start: Frame,
    dst_offset: usize,
    count: usize,
    dst_left: &mut [f32],
    dst_right: &mut [f32],
) {
    let src_base = clip
        .source_offset
        .saturating_add((overlap_start.as_i64() - clip.start_frame.as_i64()) as usize);
    let audio_frames = clip.audio.frames();
    if src_base >= audio_frames {
        return;
    }
    let copy_len = count.min(audio_frames - src_base);
    let gain = clip.gain;
    let src_l = &clip.audio.left[src_base..src_base + copy_len];
    let src_r = &clip.audio.right[src_base..src_base + copy_len];
    if clip.fade_in_frames == 0 && clip.fade_out_frames == 0 {
        for i in 0..copy_len {
            dst_left[dst_offset + i] += src_l[i] * gain;
            dst_right[dst_offset + i] += src_r[i] * gain;
        }
        return;
    }

    let clip_len = clip
        .end_frame
        .as_i64()
        .saturating_sub(clip.start_frame.as_i64())
        .max(0) as u64;
    if clip_len == 0 {
        return;
    }
    let rel_base = (overlap_start.as_i64() - clip.start_frame.as_i64()) as u64;
    let fade_in = clip.fade_in_frames.min(clip_len);
    let fade_out = clip.fade_out_frames.min(clip_len);
    let fade_out_start = clip_len - fade_out;
    let fade_in_denom = fade_in.max(1) as f32;
    let fade_out_denom = fade_out.max(1) as f32;
    for i in 0..copy_len {
        let rel = rel_base + i as u64;
        let fade_gain = evaluate_clip_fade(
            clip,
            rel,
            clip_len,
            fade_in,
            fade_out,
            fade_out_start,
            fade_in_denom,
            fade_out_denom,
        );
        dst_left[dst_offset + i] += src_l[i] * gain * fade_gain;
        dst_right[dst_offset + i] += src_r[i] * gain * fade_gain;
    }
}

/// 倒放或非单位倍速通用路径：逐采样 4 点 Hermite 插值（零堆分配），淡入/淡出与快路径语义一致。
fn mix_audio_clip_general(
    clip: &ScheduledAudioClip,
    overlap_start: Frame,
    dst_offset: usize,
    count: usize,
    dst_left: &mut [f32],
    dst_right: &mut [f32],
) {
    let audio_frames = clip.audio.frames();
    if audio_frames == 0 || clip.source_offset >= audio_frames {
        return;
    }
    let clip_len = clip
        .end_frame
        .as_i64()
        .saturating_sub(clip.start_frame.as_i64())
        .max(0) as u64;
    if clip_len == 0 {
        return;
    }

    let rate = clip.effective_rate;
    let audio_limit = audio_frames as f64;
    let src_offset_f64 = clip.source_offset as f64;
    let span = if clip.reversed {
        let s = ((clip_len as f64) * rate)
            .min((audio_frames.saturating_sub(clip.source_offset)) as f64);
        if s <= 0.0 {
            return;
        }
        s
    } else {
        0.0
    };

    let rel_base = (overlap_start.as_i64() - clip.start_frame.as_i64()) as u64;
    let gain = clip.gain;
    let has_fades = clip.fade_in_frames > 0 || clip.fade_out_frames > 0;
    let fade_in = clip.fade_in_frames.min(clip_len);
    let fade_out = clip.fade_out_frames.min(clip_len);
    let fade_out_start = clip_len - fade_out;
    let fade_in_denom = fade_in.max(1) as f32;
    let fade_out_denom = fade_out.max(1) as f32;

    for i in 0..count {
        let rel = rel_base + i as u64;
        let src_pos = if clip.reversed {
            let local_pos = span - 1.0 - (rel as f64) * rate;
            if local_pos < 0.0 {
                continue;
            }
            src_offset_f64 + local_pos
        } else {
            src_offset_f64 + (rel as f64) * rate
        };
        if src_pos < 0.0 || src_pos >= audio_limit {
            continue;
        }
        let sample_l = hermite4_sample(&clip.audio.left, src_pos);
        let sample_r = hermite4_sample(&clip.audio.right, src_pos);
        let fade_gain = if has_fades {
            evaluate_clip_fade(
                clip,
                rel,
                clip_len,
                fade_in,
                fade_out,
                fade_out_start,
                fade_in_denom,
                fade_out_denom,
            )
        } else {
            1.0_f32
        };
        dst_left[dst_offset + i] += sample_l * gain * fade_gain;
        dst_right[dst_offset + i] += sample_r * gain * fade_gain;
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn evaluate_clip_fade(
    clip: &ScheduledAudioClip,
    rel: u64,
    clip_len: u64,
    fade_in: u64,
    fade_out: u64,
    fade_out_start: u64,
    fade_in_denom: f32,
    fade_out_denom: f32,
) -> f32 {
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
    fade_gain
}

/// 按确定性时序装配本子段的音符与 MIDI 表情事件：
/// `offset == 0` 严格保证 `AllNotesOff -> NoteOff -> CC/PitchBend -> NoteOn -> Audition`，
/// `offset > 0` 按采样帧双指针稳定归并，同帧保证 `NoteOff -> CC/PitchBend -> NoteOn`，全程零堆分配。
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
    let (note_slice, expr_slice) = if track.kind == TrackKind::Midi && is_playing {
        let note_start = track.note_events.partition_point(|ev| ev.frame < seg_start);
        let expr_start = track
            .midi_expr_events
            .partition_point(|ev| ev.frame < seg_start);
        (
            &track.note_events[note_start..],
            &track.midi_expr_events[expr_start..],
        )
    } else {
        (&[][..], &[][..])
    };

    let mut cursors = (0_usize, 0_usize);

    // 先写入与子段起点重合（sample_offset == 0）的时间线事件：NoteOff -> CC/PitchBend -> NoteOn。
    emit_timeline_frame_events(note_slice, expr_slice, &mut cursors, seg_start, 0, out);

    // 写入实时试听事件（含音符、CC 与弯音，均落在 sample_offset == 0，暂停态同样生效）。
    for &event in &track.audition_queue[..track.audition_len] {
        push_note_bounded(out, event);
    }
    track.audition_len = 0;

    // 写入子段内部偏移 > 0 的剩余时间线音符与表情事件（双指针稳定归并，严格零堆分配）。
    loop {
        let next_note = note_slice
            .get(cursors.0)
            .map(|ev| ev.frame)
            .filter(|&frame| frame < seg_end);
        let next_expr = expr_slice
            .get(cursors.1)
            .map(|ev| ev.frame)
            .filter(|&frame| frame < seg_end);
        let next_frame = match (next_note, next_expr) {
            (Some(nf), Some(ef)) => nf.min(ef),
            (Some(nf), None) => nf,
            (None, Some(ef)) => ef,
            (None, None) => break,
        };
        let offset = (next_frame.as_i64() - seg_start.as_i64()) as u32;
        emit_timeline_frame_events(
            note_slice,
            expr_slice,
            &mut cursors,
            next_frame,
            offset,
            out,
        );
    }
}

fn emit_timeline_frame_events(
    note_slice: &[ScheduledNoteEvent],
    expr_slice: &[ScheduledMidiExpr],
    cursors: &mut (usize, usize),
    target_frame: Frame,
    sample_offset: u32,
    out: &mut Vec<NoteEvent>,
) {
    while let Some(ev) = note_slice.get(cursors.0) {
        if ev.frame != target_frame || ev.is_note_on {
            break;
        }
        push_note_bounded(out, scheduled_to_note_event(*ev, sample_offset));
        cursors.0 += 1;
    }
    while let Some(ev) = expr_slice.get(cursors.1) {
        if ev.frame != target_frame {
            break;
        }
        push_note_bounded(out, scheduled_expr_to_note_event(*ev, sample_offset));
        cursors.1 += 1;
    }
    while let Some(ev) = note_slice.get(cursors.0) {
        if ev.frame != target_frame {
            break;
        }
        push_note_bounded(out, scheduled_to_note_event(*ev, sample_offset));
        cursors.0 += 1;
    }
}

/// 串联执行轨道、总线或主总线设备链（乒乓复用 `work_a`/`work_b`，并按需馈入只读侧链抽头）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_device_chain(
    devices: &mut [CompiledDevice],
    ctx: &ProcessContext,
    track_notes: &[NoteEvent],
    sidechain_taps: &[StereoBlock],
    work_a: &mut StereoBlock,
    work_b: &mut StereoBlock,
    scratch_sidechain: &mut StereoBlock,
    event_buf: &mut EventBuffer,
) -> bool {
    let mut a_is_current = true;
    for device in devices {
        if device.bypassed {
            // 旁通设备若配有侧链 PDC 延迟线，仍需冲刷延迟线以防解除旁通吐出陈旧样本。
            if device.sidechain_pdc.delay_frames() > 0
                && let Some(tap_idx) = device.sidechain_tap_idx
                && let Some(tap) = sidechain_taps.get(tap_idx)
            {
                let _ = scratch_sidechain.set_frames(ctx.frames);
                device
                    .sidechain_pdc
                    .process_from(tap.as_slice(), scratch_sidechain.as_slice_mut());
            }
            continue;
        }
        fill_device_events(device, ctx, track_notes, event_buf);

        let sidechain = if let Some(tap_idx) = device.sidechain_tap_idx
            && let Some(tap) = sidechain_taps.get(tap_idx)
        {
            if device.sidechain_pdc.delay_frames() > 0 {
                let _ = scratch_sidechain.set_frames(ctx.frames);
                device
                    .sidechain_pdc
                    .process_from(tap.as_slice(), scratch_sidechain.as_slice_mut());
                Some(scratch_sidechain.as_slice())
            } else {
                Some(tap.as_slice())
            }
        } else {
            None
        };

        let (input, output) = if a_is_current {
            (work_a.as_slice(), work_b.as_slice_mut())
        } else {
            (work_b.as_slice(), work_a.as_slice_mut())
        };
        if device
            .processor
            .process_with_sidechain(ctx, input, sidechain, output, event_buf)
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

fn scheduled_expr_to_note_event(ev: ScheduledMidiExpr, sample_offset: u32) -> NoteEvent {
    match ev.kind {
        ScheduledExprKind::Cc(controller) => NoteEvent::ControlChange {
            sample_offset,
            controller,
            value: ev.value,
        },
        ScheduledExprKind::PitchBend => NoteEvent::PitchBend {
            sample_offset,
            value: ev.value,
        },
    }
}

fn push_note_bounded(out: &mut Vec<NoteEvent>, event: NoteEvent) {
    if out.len() < out.capacity() {
        out.push(event);
    }
}
