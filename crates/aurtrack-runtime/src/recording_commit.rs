use std::collections::BTreeMap;
use std::mem;
use std::path::Path;

use aurtrack_command::cmd_ids;
use aurtrack_core::{
    AssetId, ClipId, Frame, MidiExpressionId, MidiPitch, NoteId, SampleRate, TempoMap, Tick,
    TrackId, Velocity,
};
use aurtrack_doc::{
    Clip, ClipContent, MidiExpressionKind, MidiExpressionPoint, Note, Project, TrackKind,
};
use aurtrack_engine::LoadedMediaBank;
use aurtrack_io::MidiMessage;
use aurtrack_media::{
    DecodedAudio, WaveformPeaks, encode_wav_f32_bytes, hash_bytes, resample_stereo,
};
use serde_json::{Value, json};

use crate::engine_sync::compile_tempo_map_for_rate;
use crate::{RuntimeError, RuntimeEvent, RuntimeSession, media};

/// 录制 MIDI 音符的最小安全时值（960 PPQ 下的十六分之一拍，避免极短敲击生成零时长音符）。
pub(crate) const MIN_RECORDED_NOTE_TICKS: i64 = 60;

/// 录制片段（音频与 MIDI）的最小安全时值（960 PPQ 下的四分之一拍）。
pub(crate) const MIN_RECORDED_CLIP_TICKS: i64 = 240;

/// 录制期间已完成配对（收到 `NoteOn` 与对应 `NoteOff`）的单个 MIDI 音符记录。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CapturedMidiNote {
    pub(crate) pitch: MidiPitch,
    pub(crate) start_frame: i64,
    pub(crate) end_frame: i64,
    pub(crate) velocity: Velocity,
}

/// 录制期间捕获的单个 MIDI CC / 弯音表情事件记录。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CapturedMidiExpression {
    pub(crate) frame: i64,
    pub(crate) kind: MidiExpressionKind,
    pub(crate) value: f32,
}

/// 跨控制线程与外部 MIDI 回调线程共享的实时 MIDI 录制缓冲状态。
#[derive(Debug, Default)]
pub(crate) struct MidiCaptureState {
    pub(crate) active: bool,
    pub(crate) armed_track_id: Option<TrackId>,
    pub(crate) start_frame: i64,
    pub(crate) open_notes: BTreeMap<u8, (i64, Velocity)>,
    pub(crate) completed_notes: Vec<CapturedMidiNote>,
    pub(crate) cc_events: Vec<CapturedMidiExpression>,
}

impl MidiCaptureState {
    /// 清空历史音符与表情缓冲并重置为待录状态（不改变 `armed_track_id`）。
    pub(crate) fn reset(&mut self) {
        self.active = false;
        self.start_frame = 0;
        self.open_notes.clear();
        self.completed_notes.clear();
        self.cc_events.clear();
    }
}

/// 停止录音内部返回载荷，携带 JSON 响应体与可选文档撤销令牌及引擎同步警告。
pub(crate) struct StopRecordingOutcome {
    pub(crate) data: Value,
    pub(crate) undo_token: Option<String>,
    pub(crate) warnings: Vec<String>,
}

/// 将一条强类型 MIDI 消息写入录制缓冲（纯状态转移，调用方负责检查 `active`）。
///
/// - `NoteOn`：若同一音高仍在按住，先在当前帧关闭旧音符再开启新音符，防止挂死音。
/// - `NoteOff`：关闭对应音高的在按音符。
/// - `AllNotesOff`：在当前帧一次性关闭全部在按音符。
pub(crate) fn record_midi_message(state: &mut MidiCaptureState, frame: i64, msg: MidiMessage) {
    match msg {
        MidiMessage::NoteOn {
            pitch, velocity, ..
        } => {
            if let Some((on_frame, prev_vel)) =
                state.open_notes.insert(pitch.as_u8(), (frame, velocity))
            {
                push_completed_note(&mut state.completed_notes, pitch, on_frame, frame, prev_vel);
            }
        },
        MidiMessage::NoteOff { pitch, .. } => {
            if let Some((on_frame, velocity)) = state.open_notes.remove(&pitch.as_u8()) {
                push_completed_note(&mut state.completed_notes, pitch, on_frame, frame, velocity);
            }
        },
        MidiMessage::AllNotesOff { .. } => {
            close_all_open_notes(state, frame);
        },
        MidiMessage::ControlChange {
            controller, value, ..
        } => {
            let clean = if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            };
            state.cc_events.push(CapturedMidiExpression {
                frame,
                kind: MidiExpressionKind::Cc {
                    controller: controller & 0x7F,
                },
                value: clean,
            });
        },
        MidiMessage::PitchBend { value, .. } => {
            let clean = if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            state.cc_events.push(CapturedMidiExpression {
                frame,
                kind: MidiExpressionKind::PitchBend,
                value: clean,
            });
        },
        _ => {},
    }
}

/// 结束 MIDI 录制并将缓冲转换为可提交的 `Clip`；若既无音符又无表情事件则返回 `None`。
///
/// 停止时仍未释放的音符会自动在 `stop_frame.max(on_frame + 1)` 处收尾，
/// 所有音符与 CC/弯音时间刻均换算为相对片段起点的非负 `Tick`，且音符最小时值钳位至 `>= 60` ticks。
pub(crate) fn finalize_midi_capture(
    state: &mut MidiCaptureState,
    stop_frame: i64,
    tempo_map: &TempoMap,
) -> Option<Clip> {
    state.active = false;
    close_all_open_notes(state, stop_frame);
    let captured = mem::take(&mut state.completed_notes);
    let captured_cc = mem::take(&mut state.cc_events);
    if captured.is_empty() && captured_cc.is_empty() {
        return None;
    }

    let clip_start_frame = state.start_frame.max(0);
    let clip_start_tick = tempo_map.frame_to_tick(Frame(clip_start_frame));
    let mut notes: Vec<Note> = captured
        .into_iter()
        .map(|item| {
            let safe_start = item.start_frame.max(0);
            let safe_end = item.end_frame.max(safe_start.saturating_add(1));
            let abs_start = tempo_map.frame_to_tick(Frame(safe_start));
            let abs_end = tempo_map.frame_to_tick(Frame(safe_end));
            let rel_start = Tick(
                abs_start
                    .as_i64()
                    .saturating_sub(clip_start_tick.as_i64())
                    .max(0),
            );
            let rel_end = Tick(abs_end.as_i64().saturating_sub(clip_start_tick.as_i64()));
            let duration = Tick(
                rel_end
                    .as_i64()
                    .saturating_sub(rel_start.as_i64())
                    .max(MIN_RECORDED_NOTE_TICKS),
            );
            Note::new(NoteId::generate(), item.pitch, rel_start, duration)
                .with_velocity(Velocity::new(item.velocity.as_f32()))
        })
        .collect();
    notes.sort_by_key(|note| (note.start, note.pitch, note.duration));

    let cc_events = convert_captured_cc(captured_cc, clip_start_tick, tempo_map);

    let max_note_end = notes.iter().map(Note::end).max().unwrap_or(Tick::ZERO);
    let max_cc_end = cc_events
        .iter()
        .map(|ev| ev.tick.as_i64().saturating_add(1))
        .max()
        .unwrap_or(0);
    let stop_tick = tempo_map.frame_to_tick(Frame(stop_frame.max(clip_start_frame)));
    let span_ticks = stop_tick.as_i64().saturating_sub(clip_start_tick.as_i64());
    let clip_duration = Tick(
        max_note_end
            .as_i64()
            .max(max_cc_end)
            .max(span_ticks)
            .max(MIN_RECORDED_CLIP_TICKS),
    );

    let content = ClipContent::midi(notes).with_cc_events(cc_events);
    Some(Clip::new(
        ClipId::generate(),
        "MIDI 录制",
        clip_start_tick,
        clip_duration,
        content,
    ))
}

/// 将录制的立体声 PCM 重采样至工程采样率、编码为 32-bit Float WAV、登记素材并追加音频片段。
///
/// 若 `left` 为空则返回 `Ok(None)`；在发生编码或入库错误前不会修改传入的 `project`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn finalize_audio_capture(
    project: &mut Project,
    project_dir: Option<&Path>,
    pending_media_bytes: &mut BTreeMap<String, Vec<u8>>,
    media_bank: &mut LoadedMediaBank,
    waveform_cache: &mut BTreeMap<AssetId, WaveformPeaks>,
    track_id: &TrackId,
    start_frame: i64,
    left: Vec<f32>,
    right: Vec<f32>,
    input_sample_rate: SampleRate,
    active_output_sr: SampleRate,
) -> Result<Option<(AssetId, ClipId, u64)>, RuntimeError> {
    if left.is_empty() && right.is_empty() {
        return Ok(None);
    }

    let (track_kind, next_clip_index) = {
        let Some(track) = project.find_track(track_id) else {
            return Err(RuntimeError::NotFound(format!("轨道 `{track_id}` 不存在")));
        };
        (track.kind, track.clips.len() + 1)
    };
    if track_kind != TrackKind::Audio {
        return Err(RuntimeError::InvalidArgs(format!(
            "轨道 `{track_id}` 不是音频轨道，无法提交录制音频片段"
        )));
    }

    let raw_audio = DecodedAudio::new(
        input_sample_rate,
        left,
        right,
        hash_bytes(b"aurtrack-recording-capture"),
    )?;
    let (final_left, final_right) = if input_sample_rate == project.sample_rate {
        (raw_audio.left, raw_audio.right)
    } else {
        let resampled = resample_stereo(&raw_audio, project.sample_rate)?;
        (resampled.left, resampled.right)
    };

    let frames = final_left.len() as u64;
    if frames == 0 {
        return Ok(None);
    }

    let wav_bytes = encode_wav_f32_bytes(project.sample_rate, &final_left, &final_right)?;
    let content_hash = hash_bytes(&wav_bytes);
    let decoded = DecodedAudio::new(project.sample_rate, final_left, final_right, content_hash)?;
    let peaks = WaveformPeaks::from_audio(&decoded)?;

    let prepared = media::DecodedImport {
        raw_bytes: wav_bytes,
        ext: "wav".to_owned(),
        display_name: format!("recording-{next_clip_index}.wav"),
        decoded,
        peaks,
    };
    let mut staged = media::stage_media_import(project, project_dir, prepared)?;

    let output_tempo_map = compile_tempo_map_for_rate(project, active_output_sr);
    let start_tick = output_tempo_map.frame_to_tick(Frame(start_frame.max(0)));
    let project_tempo_map = project.compile_tempo_map();
    let start_proj_frame = project_tempo_map.tick_to_frame(start_tick).as_i64();
    let end_tick =
        project_tempo_map.frame_to_tick(Frame(start_proj_frame.saturating_add(frames as i64)));
    let raw_duration = end_tick.as_i64().saturating_sub(start_tick.as_i64());
    let duration_tick = Tick(raw_duration.max(MIN_RECORDED_CLIP_TICKS));
    let clip_id = ClipId::generate();
    let asset_id = staged.asset.id.clone();
    let clip = Clip::new_audio(
        clip_id.clone(),
        format!("音频录制 {next_clip_index}"),
        start_tick,
        duration_tick,
        asset_id.clone(),
    );

    let Some(target_track) = staged.next_project.find_track_mut(track_id) else {
        return Err(RuntimeError::NotFound(format!("轨道 `{track_id}` 不存在")));
    };
    target_track.clips.push(clip);

    media_bank.insert_decoded(asset_id.clone(), staged.decoded)?;
    if let Some((rel_path, bytes)) = staged.pending_bytes {
        pending_media_bytes.insert(rel_path, bytes);
    }
    waveform_cache.insert(asset_id.clone(), staged.peaks);
    *project = staged.next_project;

    Ok(Some((asset_id, clip_id, frames)))
}

/// 构造未生成新片段时的标准 `record.stop` 返回体。
pub(crate) fn empty_stop_result(track_id: Option<&TrackId>, dropped_frames: u64) -> Value {
    json!({
        "recorded": false,
        "track_id": track_id,
        "clip_id": Value::Null,
        "asset_id": Value::Null,
        "note_count": 0_u64,
        "frames": 0_u64,
        "dropped_frames": dropped_frames,
    })
}

impl RuntimeSession {
    pub(crate) fn commit_audio_take(
        &mut self,
        track_id: &TrackId,
        start_frame: i64,
        active_sr: SampleRate,
    ) -> Result<StopRecordingOutcome, RuntimeError> {
        let Some(audio) = self.recording.active_audio.take() else {
            return Ok(empty_outcome(Some(track_id), 0));
        };
        let (left, right, input_sr, dropped_frames) = audio.finish(true);
        let Some(mut next_project) = self.doc.project().cloned() else {
            return Ok(empty_outcome(Some(track_id), dropped_frames));
        };

        let result = finalize_audio_capture(
            &mut next_project,
            self.doc.project_dir(),
            &mut self.pending_media_bytes,
            &mut self.media_bank,
            &mut self.waveform_cache,
            track_id,
            start_frame,
            left,
            right,
            input_sr,
            active_sr,
        )?;
        let Some((asset_id, clip_id, frames)) = result else {
            return Ok(empty_outcome(Some(track_id), dropped_frames));
        };

        let (_, undo_token) = self
            .doc
            .commit_external_mutation("录制音频片段", next_project)?;
        let revision = self.revision();
        let warnings = self.sync_engine_session_soft()?;
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: cmd_ids::RECORD_STOP.to_owned(),
        });
        Ok(StopRecordingOutcome {
            data: json!({
                "recorded": true,
                "track_id": track_id,
                "clip_id": clip_id,
                "asset_id": asset_id,
                "note_count": 0_u64,
                "frames": frames,
                "dropped_frames": dropped_frames,
            }),
            undo_token: Some(undo_token),
            warnings,
        })
    }

    pub(crate) fn commit_midi_take(
        &mut self,
        track_id: &TrackId,
        start_frame: i64,
        stop_frame: i64,
    ) -> Result<StopRecordingOutcome, RuntimeError> {
        let tempo_map = &self.cached_tempo_map;
        let maybe_clip = self
            .recording
            .midi_capture
            .lock()
            .ok()
            .and_then(|mut capture| finalize_midi_capture(&mut capture, stop_frame, tempo_map));
        let Some(clip) = maybe_clip else {
            return Ok(empty_outcome(Some(track_id), 0));
        };
        let Some(mut next_project) = self.doc.project().cloned() else {
            return Ok(empty_outcome(Some(track_id), 0));
        };

        let clip_id = clip.id.clone();
        let (note_count, cc_event_count) = match &clip.content {
            ClipContent::Midi { notes, cc_events } => (notes.len() as u64, cc_events.len() as u64),
            _ => (0, 0),
        };
        let Some(target_track) = next_project.find_track_mut(track_id) else {
            return Err(RuntimeError::NotFound(format!("轨道 `{track_id}` 不存在")));
        };
        target_track.clips.push(clip);

        let (_, undo_token) = self
            .doc
            .commit_external_mutation("录制 MIDI 片段", next_project)?;
        let revision = self.revision();
        let warnings = self.sync_engine_session_soft()?;
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: cmd_ids::RECORD_STOP.to_owned(),
        });
        Ok(StopRecordingOutcome {
            data: json!({
                "recorded": true,
                "track_id": track_id,
                "clip_id": clip_id,
                "asset_id": Value::Null,
                "note_count": note_count,
                "cc_event_count": cc_event_count,
                "frames": stop_frame.saturating_sub(start_frame).max(0) as u64,
                "dropped_frames": 0_u64,
            }),
            undo_token: Some(undo_token),
            warnings,
        })
    }
}

pub(crate) fn empty_outcome(
    track_id: Option<&TrackId>,
    dropped_frames: u64,
) -> StopRecordingOutcome {
    StopRecordingOutcome {
        data: empty_stop_result(track_id, dropped_frames),
        undo_token: None,
        warnings: Vec::new(),
    }
}

fn close_all_open_notes(state: &mut MidiCaptureState, frame: i64) {
    let open = mem::take(&mut state.open_notes);
    for (pitch_u8, (on_frame, velocity)) in open {
        if let Ok(pitch) = MidiPitch::new(pitch_u8) {
            push_completed_note(&mut state.completed_notes, pitch, on_frame, frame, velocity);
        }
    }
}

fn push_completed_note(
    completed: &mut Vec<CapturedMidiNote>,
    pitch: MidiPitch,
    on_frame: i64,
    off_frame: i64,
    velocity: Velocity,
) {
    completed.push(CapturedMidiNote {
        pitch,
        start_frame: on_frame,
        end_frame: off_frame.max(on_frame.saturating_add(1)),
        velocity,
    });
}

fn convert_captured_cc(
    captured_cc: Vec<CapturedMidiExpression>,
    clip_start_tick: Tick,
    tempo_map: &TempoMap,
) -> Vec<MidiExpressionPoint> {
    let mut events: Vec<MidiExpressionPoint> = captured_cc
        .into_iter()
        .filter_map(|item| {
            let abs_tick = tempo_map.frame_to_tick(Frame(item.frame.max(0)));
            let rel_tick = Tick(
                abs_tick
                    .as_i64()
                    .saturating_sub(clip_start_tick.as_i64())
                    .max(0),
            );
            match item.kind {
                MidiExpressionKind::Cc { controller } => Some(MidiExpressionPoint::cc(
                    MidiExpressionId::generate(),
                    rel_tick,
                    controller & 0x7F,
                    item.value,
                )),
                MidiExpressionKind::PitchBend => Some(MidiExpressionPoint::pitch_bend(
                    MidiExpressionId::generate(),
                    rel_tick,
                    item.value,
                )),
                _ => None,
            }
        })
        .collect();
    events.sort_by(|a, b| {
        a.tick
            .cmp(&b.tick)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });
    events
}
