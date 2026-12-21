use std::collections::BTreeMap;

use aurtrack_command::{CommandRequest, cmd_ids};
use aurtrack_core::{ClipId, NodeId, NoteId, TICKS_PER_QUARTER, TrackId};
use serde_json::{Value, json};

use crate::builtins::{ACTION_GENERATE_CHORDS, EXT_CHORD_PROGRESSION, param_str};
use crate::error::ExtensionError;
use crate::manifest::{
    DiscoveredExtension, ExtensionAction, ExtensionActionKind, ExtensionManifest,
    ExtensionParamKind, ExtensionParamSpec, ExtensionPermission, ExtensionSource,
};
use crate::runner::{ExtensionContext, ExtensionPlan};

const PRESET_PIANO_TRANSPARENT: &str = "preset.piano.transparent";

const MAJOR_TRIAD: [i16; 3] = [0, 4, 7];
const MINOR_TRIAD: [i16; 3] = [0, 3, 7];
const DIM_TRIAD: [i16; 3] = [0, 3, 6];

#[derive(Clone, Copy)]
struct ChordStep {
    degree_semitones: i16,
    intervals: [i16; 3],
}

pub(crate) fn chord_progression_extension() -> DiscoveredExtension {
    let action = ExtensionAction::new(
        ACTION_GENERATE_CHORDS,
        "生成和弦进行",
        ExtensionActionKind::Builtin,
    )
    .with_description("在选中 MIDI 轨道或新建 Chords 钢琴轨道写入四组低音+三和弦音符")
    .with_params(chord_progression_params());

    let manifest = ExtensionManifest::new(
        EXT_CHORD_PROGRESSION,
        "和弦进行生成器",
        "1.0.0",
        ExtensionPermission::EditDocument,
        vec![action],
    )
    .with_description("按调性、调式与常见进行快速生成透明钢琴 MIDI 和弦片段")
    .with_author("Aurtrack");

    DiscoveredExtension::new(manifest, ExtensionSource::Builtin, None)
}

fn chord_progression_params() -> Vec<ExtensionParamSpec> {
    let pitch_classes = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();

    vec![
        ExtensionParamSpec::new(
            "root",
            "主音调性",
            ExtensionParamKind::Enum {
                options: pitch_classes,
                default: "C".to_owned(),
            },
        )
        .with_description("和弦进行的主音音名（12 半音）"),
        ExtensionParamSpec::new(
            "mode",
            "调式",
            ExtensionParamKind::Enum {
                options: vec!["major".to_owned(), "minor".to_owned()],
                default: "major".to_owned(),
            },
        )
        .with_description("大调或小调调式"),
        ExtensionParamSpec::new(
            "progression",
            "和弦进行",
            ExtensionParamKind::Enum {
                options: vec![
                    "I-V-vi-IV".to_owned(),
                    "ii-V-I".to_owned(),
                    "i-VI-III-VII".to_owned(),
                    "I-vi-IV-V".to_owned(),
                ],
                default: "I-V-vi-IV".to_owned(),
            },
        )
        .with_description("常用四段式和弦进行模板"),
        ExtensionParamSpec::new(
            "beats_per_chord",
            "每和弦拍数",
            ExtensionParamKind::Integer {
                min: Some(1),
                max: Some(8),
                default: 4,
            },
        )
        .with_description("每个和弦持续的四分音符拍数"),
        ExtensionParamSpec::new(
            "velocity",
            "演奏力度",
            ExtensionParamKind::Number {
                min: Some(0.1),
                max: Some(1.0),
                step: Some(0.05),
                default: 0.78,
            },
        )
        .with_description("生成音符的 MIDI 力度（0.1..=1.0）"),
        ExtensionParamSpec::new(
            "start_bar",
            "起始小节",
            ExtensionParamKind::Integer {
                min: Some(1),
                max: Some(64),
                default: 1,
            },
        )
        .with_description("新 MIDI 片段在时间线上的起始小节（从 1 计数）"),
    ]
}

pub(crate) fn plan_chord_progression(
    params: &BTreeMap<String, Value>,
    ctx: &ExtensionContext,
) -> Result<ExtensionPlan, ExtensionError> {
    let root = param_str(params, "root")?;
    let mode = param_str(params, "mode")?;
    let progression = param_str(params, "progression")?;
    let beats_per_chord = param_i64(params, "beats_per_chord")?;
    let velocity = param_f64(params, "velocity")?;
    let start_bar = param_i64(params, "start_bar")?;

    let root_pc = pitch_class_offset(root)?;
    let steps = progression_steps(progression, mode)?;
    let ticks_per_bar = compute_ticks_per_bar(ctx.time_sig_num, ctx.time_sig_den);
    let chord_ticks = beats_per_chord.saturating_mul(TICKS_PER_QUARTER);
    let clip_start = start_bar.saturating_sub(1).saturating_mul(ticks_per_bar);
    let clip_duration = chord_ticks.saturating_mul(4);

    let (track_id, reused_track) = match ctx.selected_track_id.as_deref() {
        Some(tid) if ctx.selected_track_is_midi && !tid.trim().is_empty() => (tid.to_owned(), true),
        _ => (TrackId::generate().as_str().to_owned(), false),
    };

    let mut commands = Vec::with_capacity(if reused_track { 2 } else { 4 });
    if !reused_track {
        commands.push(CommandRequest::new(
            cmd_ids::TRACK_CREATE,
            json!({ "id": track_id, "name": "Chords", "kind": "midi" }),
        ));
        commands.push(CommandRequest::new(
            cmd_ids::DEVICE_ADD_GROUP,
            json!({
                "id": NodeId::generate().as_str(),
                "track_id": track_id,
                "group_id": PRESET_PIANO_TRANSPARENT,
            }),
        ));
    }

    let clip_id = ClipId::generate();
    commands.push(CommandRequest::new(
        cmd_ids::CLIP_CREATE,
        json!({
            "id": clip_id.as_str(),
            "track_id": track_id,
            "name": format!("{root} {mode} ({progression})"),
            "start": clip_start,
            "duration": clip_duration,
        }),
    ));

    let notes = build_chord_notes(root_pc, steps, chord_ticks, velocity);
    commands.push(CommandRequest::new(
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": track_id,
            "clip_id": clip_id.as_str(),
            "notes": notes,
        }),
    ));

    Ok(ExtensionPlan::new(
        commands,
        format!("已规划 {root} {mode} 的 `{progression}` 和弦进行（共 4 组和弦 / 16 个音符）"),
    ))
}

fn build_chord_notes(
    root_pc: i16,
    steps: [ChordStep; 4],
    chord_ticks: i64,
    velocity: f64,
) -> Vec<Value> {
    let mut notes = Vec::with_capacity(16);
    for (idx, step) in steps.into_iter().enumerate() {
        let start = (idx as i64).saturating_mul(chord_ticks);
        let chord_pc = (root_pc + step.degree_semitones).rem_euclid(12);
        let bass_pitch = (48 + chord_pc).clamp(0, 127) as u8;
        notes.push(json!({
            "id": NoteId::generate().as_str(),
            "pitch": bass_pitch,
            "start": start,
            "duration": chord_ticks,
            "velocity": velocity,
        }));
        for interval in step.intervals {
            let triad_pitch = (60 + chord_pc + interval).clamp(0, 127) as u8;
            notes.push(json!({
                "id": NoteId::generate().as_str(),
                "pitch": triad_pitch,
                "start": start,
                "duration": chord_ticks,
                "velocity": velocity,
            }));
        }
    }
    notes
}

fn compute_ticks_per_bar(num: u16, den: u16) -> i64 {
    if num == 0 || den == 0 {
        return TICKS_PER_QUARTER * 4;
    }
    (TICKS_PER_QUARTER * i64::from(num) * 4 / i64::from(den)).max(TICKS_PER_QUARTER)
}

fn pitch_class_offset(root: &str) -> Result<i16, ExtensionError> {
    match root {
        "C" => Ok(0),
        "C#" => Ok(1),
        "D" => Ok(2),
        "D#" => Ok(3),
        "E" => Ok(4),
        "F" => Ok(5),
        "F#" => Ok(6),
        "G" => Ok(7),
        "G#" => Ok(8),
        "A" => Ok(9),
        "A#" => Ok(10),
        "B" => Ok(11),
        other => Err(ExtensionError::InvalidParam(format!(
            "不支持的主音调性 `{other}`"
        ))),
    }
}

fn progression_steps(progression: &str, mode: &str) -> Result<[ChordStep; 4], ExtensionError> {
    let step = |degree_semitones, intervals| ChordStep {
        degree_semitones,
        intervals,
    };
    let is_minor = mode == "minor";
    match progression {
        "I-V-vi-IV" if is_minor => Ok([
            step(0, MINOR_TRIAD),
            step(7, MINOR_TRIAD),
            step(8, MAJOR_TRIAD),
            step(5, MINOR_TRIAD),
        ]),
        "I-V-vi-IV" => Ok([
            step(0, MAJOR_TRIAD),
            step(7, MAJOR_TRIAD),
            step(9, MINOR_TRIAD),
            step(5, MAJOR_TRIAD),
        ]),
        "ii-V-I" if is_minor => Ok([
            step(2, DIM_TRIAD),
            step(7, MAJOR_TRIAD),
            step(0, MINOR_TRIAD),
            step(0, MINOR_TRIAD),
        ]),
        "ii-V-I" => Ok([
            step(2, MINOR_TRIAD),
            step(7, MAJOR_TRIAD),
            step(0, MAJOR_TRIAD),
            step(0, MAJOR_TRIAD),
        ]),
        "i-VI-III-VII" => Ok([
            step(0, MINOR_TRIAD),
            step(8, MAJOR_TRIAD),
            step(3, MAJOR_TRIAD),
            step(10, MAJOR_TRIAD),
        ]),
        "I-vi-IV-V" if is_minor => Ok([
            step(0, MINOR_TRIAD),
            step(8, MAJOR_TRIAD),
            step(5, MINOR_TRIAD),
            step(7, MAJOR_TRIAD),
        ]),
        "I-vi-IV-V" => Ok([
            step(0, MAJOR_TRIAD),
            step(9, MINOR_TRIAD),
            step(5, MAJOR_TRIAD),
            step(7, MAJOR_TRIAD),
        ]),
        other => Err(ExtensionError::InvalidParam(format!(
            "不支持的和弦进行 `{other}`"
        ))),
    }
}

fn param_i64(params: &BTreeMap<String, Value>, key: &str) -> Result<i64, ExtensionError> {
    params
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| ExtensionError::InvalidParam(format!("缺少整数参数 `{key}`")))
}

fn param_f64(params: &BTreeMap<String, Value>, key: &str) -> Result<f64, ExtensionError> {
    params
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| ExtensionError::InvalidParam(format!("缺少数值参数 `{key}`")))
}
