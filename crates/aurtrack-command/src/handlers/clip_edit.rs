use std::collections::BTreeSet;

use aurtrack_core::{ClipId, MidiExpressionId, NoteId, Tick, Velocity};
use aurtrack_doc::{Clip, ClipContent, MidiExpressionPoint, Note, Project};
use serde_json::{Value, json};

use crate::args::{ClipSplitArgs, NoteQuantizeArgs};
use crate::error::CommandError;

use super::midi_cc::sort_cc_events;
use super::{ensure_track_not_frozen, parse_args};

/// 处理 `clip.split`：在指定音乐刻处将 MIDI 或音频片段拆分为左右两段并相邻插入。
pub(crate) fn handle_clip_split(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: ClipSplitArgs = parse_args(raw)?;
    let (clip_pos, clip_start, clip_duration) = {
        let Some(track) = project.find_track(&args.track_id) else {
            return Err(CommandError::NotFound(format!(
                "轨道 `{}` 不存在",
                args.track_id
            )));
        };
        ensure_track_not_frozen(track)?;
        let Some(pos) = track.clips.iter().position(|clip| clip.id == args.clip_id) else {
            return Err(CommandError::NotFound(format!(
                "轨道 `{}` 中不存在片段 `{}`",
                args.track_id, args.clip_id
            )));
        };
        let clip = &track.clips[pos];
        (pos, clip.start, clip.duration)
    };

    let clip_end = clip_start.saturating_add(clip_duration);
    if args.split_tick <= clip_start || args.split_tick >= clip_end {
        return Err(CommandError::ValidationFailed(format!(
            "拆分时间刻 `{}` 必须严格落在片段区间 ({}, {}) 内",
            args.split_tick.as_i64(),
            clip_start.as_i64(),
            clip_end.as_i64()
        )));
    }

    let right_clip_id = match args.right_clip_id {
        Some(explicit) => ClipId::new(explicit.as_str())?,
        None => ClipId::generate(),
    };
    if project_has_clip_id(project, &right_clip_id) {
        return Err(CommandError::ValidationFailed(format!(
            "片段标识 `{right_clip_id}` 已存在，无法用于拆分后的右半段片段"
        )));
    }

    let split_offset = Tick(args.split_tick.as_i64() - clip_start.as_i64());
    let right_duration = Tick(clip_duration.as_i64() - split_offset.as_i64());
    let tempo_map = project.compile_tempo_map();
    let start_frame = tempo_map.tick_to_frame(clip_start).as_i64();
    let split_frame = tempo_map.tick_to_frame(args.split_tick).as_i64();
    let end_frame = tempo_map.tick_to_frame(clip_end).as_i64();
    let left_frames = split_frame.saturating_sub(start_frame).max(0) as u64;
    let right_frames = end_frame.saturating_sub(split_frame).max(0) as u64;

    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    let Some(left_clip) = track.clips.get_mut(clip_pos) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 中不存在片段 `{}`",
            args.track_id, args.clip_id
        )));
    };

    let right_clip = split_clip_content(
        left_clip,
        right_clip_id.clone(),
        args.split_tick,
        split_offset,
        right_duration,
        (left_frames, right_frames),
    )?;
    track.clips.insert(clip_pos + 1, right_clip);

    Ok(json!({
        "track_id": args.track_id,
        "left_clip_id": args.clip_id,
        "right_clip_id": right_clip_id,
        "split_tick": args.split_tick,
        "left_duration": split_offset,
        "right_duration": right_duration,
    }))
}

fn split_clip_content(
    left_clip: &mut Clip,
    right_clip_id: ClipId,
    split_tick: Tick,
    split_offset: Tick,
    right_duration: Tick,
    (left_frames, right_frames): (u64, u64),
) -> Result<Clip, CommandError> {
    left_clip.duration = split_offset;
    let right_name = left_clip.name.clone();
    // 左半段保留原片段的 `muted`、`loop_enabled` 与 `loop_length`；
    // 右半段继承 `muted`，但重置 `loop_enabled = false` 与 `loop_length = None`，
    // 避免拆分循环片段后右半段因相位偏移意外重复发声。
    let is_muted = left_clip.muted;

    match &mut left_clip.content {
        ClipContent::Audio {
            asset_id,
            source_offset_frames,
            gain,
            fade_in_frames,
            fade_out_frames,
            fade_in_curve,
            fade_out_curve,
            reversed,
            playback_rate,
            pitch_semitones,
            preserve_pitch,
        } => {
            let orig_fade_in = *fade_in_frames;
            let orig_fade_out = *fade_out_frames;
            let in_curve = *fade_in_curve;
            let out_curve = *fade_out_curve;
            let orig_offset = *source_offset_frames;
            let is_reversed = *reversed;
            let rate = *playback_rate;
            let semitones = *pitch_semitones;
            let keep_pitch = *preserve_pitch;

            let (left_offset, right_offset) = if is_reversed {
                let right_src = ((right_frames as f64) * rate).round().max(0.0) as u64;
                (orig_offset.saturating_add(right_src), orig_offset)
            } else {
                let left_src = ((left_frames as f64) * rate).round().max(0.0) as u64;
                (orig_offset, orig_offset.saturating_add(left_src))
            };

            *source_offset_frames = left_offset;
            *fade_in_frames = orig_fade_in.min(left_frames);
            *fade_out_frames = 0;

            let right_content = ClipContent::audio(asset_id.clone())
                .with_source_offset_frames(right_offset)
                .with_gain(*gain)
                .with_reversed(is_reversed)
                .with_playback_rate(rate)
                .with_pitch_semitones(semitones)
                .with_preserve_pitch(keep_pitch);
            Ok(Clip::new(
                right_clip_id,
                right_name,
                split_tick,
                right_duration,
                right_content,
            )
            .with_muted(is_muted)
            .with_fades(0, orig_fade_out.min(right_frames), in_curve, out_curve))
        },
        ClipContent::Midi { notes, cc_events } => {
            let (left_notes, right_notes) = split_midi_notes(std::mem::take(notes), split_offset);
            let (left_cc, right_cc) = split_cc_events(std::mem::take(cc_events), split_offset);
            *notes = left_notes;
            *cc_events = left_cc;

            let right_content = ClipContent::midi(right_notes).with_cc_events(right_cc);
            Ok(Clip::new(
                right_clip_id,
                right_name,
                split_tick,
                right_duration,
                right_content,
            )
            .with_muted(is_muted))
        },
        _ => Err(CommandError::InternalError(
            "遇到未支持的片段内容变体".to_owned(),
        )),
    }
}

fn split_midi_notes(orig_notes: Vec<Note>, split_offset: Tick) -> (Vec<Note>, Vec<Note>) {
    let split_rel = split_offset.as_i64();
    let mut left_notes = Vec::with_capacity(orig_notes.len());
    let mut right_notes = Vec::new();

    for mut note in orig_notes {
        let note_start = note.start.as_i64();
        let note_end = note_start.saturating_add(note.duration.as_i64());
        if note_end > split_rel {
            let right_start = Tick((note_start - split_rel).max(0));
            let right_dur = Tick((note_end - note_start.max(split_rel)).max(1));
            right_notes.push(
                Note::new(NoteId::generate(), note.pitch, right_start, right_dur)
                    .with_velocity(note.velocity),
            );
        }
        if note_start < split_rel {
            note.duration = Tick((note_end.min(split_rel) - note_start).max(1));
            left_notes.push(note);
        }
    }

    sort_notes(&mut left_notes);
    sort_notes(&mut right_notes);
    (left_notes, right_notes)
}

fn split_cc_events(
    orig_events: Vec<MidiExpressionPoint>,
    split_offset: Tick,
) -> (Vec<MidiExpressionPoint>, Vec<MidiExpressionPoint>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let split_rel = split_offset.as_i64();

    for mut ev in orig_events {
        if ev.tick < split_offset {
            left.push(ev);
        } else {
            ev.id = MidiExpressionId::generate();
            ev.tick = Tick(ev.tick.as_i64() - split_rel);
            right.push(ev);
        }
    }

    sort_cc_events(&mut left);
    sort_cc_events(&mut right);
    (left, right)
}

fn project_has_clip_id(project: &Project, clip_id: &ClipId) -> bool {
    project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .any(|clip| clip.id == *clip_id)
}

#[derive(Debug, Clone, Copy)]
struct QuantizeConfig {
    grid_ticks: i64,
    strength: f64,
    swing: f64,
    quantize_end: bool,
    humanize_tick: i64,
    humanize_velocity: f64,
}

/// 处理 `note.quantize`：按网格、强度、摇摆与确定性人性化参数量化 MIDI 片段音符。
pub(crate) fn handle_note_quantize(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: NoteQuantizeArgs = parse_args(raw)?;
    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    ensure_track_not_frozen(track)?;

    let Some(clip) = track.clips.iter_mut().find(|clip| clip.id == args.clip_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 中不存在片段 `{}`",
            args.track_id, args.clip_id
        )));
    };
    let clip_dur = clip.duration.as_i64();
    let ClipContent::Midi { notes, .. } = &mut clip.content else {
        return match &clip.content {
            ClipContent::Audio { .. } => Err(CommandError::ValidationFailed(format!(
                "片段 `{}` 为音频片段，不支持音符量化操作",
                args.clip_id
            ))),
            _ => Err(CommandError::InternalError(
                "遇到未支持的片段内容变体".to_owned(),
            )),
        };
    };

    let cfg = validate_quantize_config(&args)?;
    let target_ids = resolve_target_note_ids(notes, args.note_ids, &args.clip_id)?;

    let mut quantized_count = 0usize;
    for note in notes.iter_mut() {
        if target_ids
            .as_ref()
            .is_some_and(|targets| !targets.contains(&note.id))
        {
            continue;
        }
        apply_note_quantize(note, clip_dur, &cfg);
        quantized_count += 1;
    }

    sort_notes(notes);

    Ok(json!({
        "track_id": args.track_id,
        "clip_id": args.clip_id,
        "quantized_count": quantized_count,
    }))
}

fn validate_quantize_config(args: &NoteQuantizeArgs) -> Result<QuantizeConfig, CommandError> {
    if args.grid_ticks < 1 {
        return Err(CommandError::ValidationFailed(format!(
            "量化网格 grid_ticks 必须大于等于 1，当前为 {}",
            args.grid_ticks
        )));
    }
    let strength = args.strength.unwrap_or(1.0);
    if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
        return Err(CommandError::ValidationFailed(format!(
            "量化强度 strength 必须为 [0.0, 1.0] 内的有限数，当前为 {strength}"
        )));
    }
    let swing = args.swing.unwrap_or(0.0);
    if !swing.is_finite() || !(0.0..=0.75).contains(&swing) {
        return Err(CommandError::ValidationFailed(format!(
            "摇摆比例 swing 必须为 [0.0, 0.75] 内的有限数，当前为 {swing}"
        )));
    }
    let humanize_tick = args.humanize_tick.unwrap_or(0);
    if !(0..=120).contains(&humanize_tick) {
        return Err(CommandError::ValidationFailed(format!(
            "时间人性化幅度 humanize_tick 必须落在 0..=120 内，当前为 {humanize_tick}"
        )));
    }
    let humanize_velocity = args.humanize_velocity.unwrap_or(0.0);
    if !humanize_velocity.is_finite() || !(0.0..=0.5).contains(&humanize_velocity) {
        return Err(CommandError::ValidationFailed(format!(
            "力度人性化幅度 humanize_velocity 必须为 [0.0, 0.5] 内的有限数，当前为 {humanize_velocity}"
        )));
    }

    Ok(QuantizeConfig {
        grid_ticks: args.grid_ticks,
        strength,
        swing,
        quantize_end: args.quantize_end.unwrap_or(false),
        humanize_tick,
        humanize_velocity,
    })
}

fn resolve_target_note_ids(
    notes: &[Note],
    requested: Option<Vec<NoteId>>,
    clip_id: &ClipId,
) -> Result<Option<BTreeSet<NoteId>>, CommandError> {
    let Some(ids) = requested else {
        return Ok(None);
    };
    if ids.is_empty() {
        return Ok(None);
    }
    let existing: BTreeSet<&str> = notes.iter().map(|note| note.id.as_str()).collect();
    let mut targets = BTreeSet::new();
    for id in ids {
        if !existing.contains(id.as_str()) {
            return Err(CommandError::NotFound(format!(
                "片段 `{clip_id}` 中不存在音符 `{id}`"
            )));
        }
        targets.insert(id);
    }
    Ok(Some(targets))
}

fn apply_note_quantize(note: &mut Note, clip_dur: i64, cfg: &QuantizeConfig) {
    let orig_start = note.start.as_i64();
    let orig_dur = note.duration.as_i64();
    let orig_end = orig_start.saturating_add(orig_dur);

    let blended_start = quantize_position(orig_start, cfg.grid_ticks, cfg.strength, cfg.swing);
    let (h_t, h_v) = humanize_pair(note.id.as_str(), note.pitch.as_u8(), orig_start);

    let max_start = (clip_dur - 1).max(0);
    let new_start =
        ((blended_start + h_t * cfg.humanize_tick as f64).round() as i64).clamp(0, max_start);
    let max_dur = (clip_dur - new_start).max(1);

    let new_dur = if cfg.quantize_end {
        let blended_end = quantize_position(orig_end, cfg.grid_ticks, cfg.strength, cfg.swing);
        let quantized_end = blended_end.round() as i64;
        (quantized_end - new_start).clamp(1, max_dur)
    } else {
        orig_dur.clamp(1, max_dur)
    };

    note.start = Tick(new_start);
    note.duration = Tick(new_dur);
    if cfg.humanize_velocity > 0.0 {
        let shifted =
            (note.velocity.as_f32() + (h_v * cfg.humanize_velocity) as f32).clamp(0.01, 1.0);
        note.velocity = Velocity::new(shifted);
    }
}

fn quantize_position(raw_tick: i64, grid_ticks: i64, strength: f64, swing: f64) -> f64 {
    let grid = grid_ticks as f64;
    let raw = raw_tick as f64;
    let step = (raw / grid).round() as i64;
    let swing_ticks = if step.rem_euclid(2) == 1 {
        swing * 0.5 * grid
    } else {
        0.0
    };
    let target = (step as f64) * grid + swing_ticks;
    raw + (target - raw) * strength
}

fn humanize_pair(note_id: &str, pitch: u8, start_tick: i64) -> (f64, f64) {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in note_id.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash ^= u64::from(pitch);
    hash = hash.wrapping_mul(0x0100_0000_01b3);
    for byte in start_tick.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }

    let a = splitmix64(hash);
    let b = splitmix64(hash.wrapping_add(0x9e37_79b9_7f4a_7c15));
    (u64_to_bipolar(a), u64_to_bipolar(b))
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn u64_to_bipolar(bits: u64) -> f64 {
    let unit = (bits >> 11) as f64 / ((1_u64 << 53) - 1) as f64;
    (unit * 2.0 - 1.0).clamp(-1.0, 1.0)
}

fn sort_notes(notes: &mut [Note]) {
    notes.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.pitch.cmp(&b.pitch))
            .then_with(|| a.id.cmp(&b.id))
    });
}
