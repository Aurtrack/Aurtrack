use std::sync::Arc;
use std::time::{Duration, Instant};

use aurtrack_core::{Frame, Tempo, Tick, TimeSignature, TrackId, safe_clamp_f32};
use aurtrack_doc::TrackKind;
use aurtrack_engine::EngineControl;
use aurtrack_io::{
    InputDeviceInfo, MidiInputPortInfo, list_input_devices, list_midi_input_ports, spawn_midi_input,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::recording_commit::{StopRecordingOutcome, empty_outcome};
use crate::recording_io::{ActiveAudioCapture, CountInState, handle_external_midi_message};
use crate::{RuntimeError, RuntimeEvent, RuntimeSession};

/// 录前预备拍允许的最大小节数。
pub(crate) const MAX_COUNT_IN_BARS: u32 = 4;

/// 实时录音状态机阶段。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingPhase {
    Idle,
    CountingIn,
    Recording,
}

/// 面向桌面端、CLI 与 MCP 暴露的实时录音与节拍器状态快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordingStatus {
    pub phase: RecordingPhase,
    pub track_id: Option<TrackId>,
    pub count_in_remaining_beats: u32,
    pub elapsed_frames: i64,
    pub metronome_enabled: bool,
    pub metronome_gain: f32,
    pub selected_input_device: Option<String>,
    pub selected_midi_port: Option<String>,
    pub armed_track_id: Option<TrackId>,
    pub input_peak_left: f32,
    pub input_peak_right: f32,
}

impl RuntimeSession {
    /// 枚举当前主机可用音频输入设备列表（不打开设备，不提前申请麦克风权限）。
    #[allow(clippy::unused_self)]
    pub fn list_audio_input_devices(&self) -> Result<Vec<InputDeviceInfo>, RuntimeError> {
        Ok(list_input_devices()?)
    }

    /// 记录音频输入设备偏好；采集流在启动音频轨录音时惰性打开。
    pub fn select_audio_input_device(&mut self, name: Option<String>) -> Result<(), RuntimeError> {
        if self.recording.phase != RecordingPhase::Idle
            && self.recording.target_track_kind == Some(TrackKind::Audio)
        {
            return Err(RuntimeError::InvalidState(
                "正在录制音频期间无法切换输入设备，请先停止录音".to_owned(),
            ));
        }
        self.recording.selected_input_device = name;
        Ok(())
    }

    /// 枚举当前系统可用外部 MIDI 输入端口列表。
    #[allow(clippy::unused_self)]
    pub fn list_midi_input_ports(&self) -> Result<Vec<MidiInputPortInfo>, RuntimeError> {
        Ok(list_midi_input_ports()?)
    }

    /// 连接或断开外部 MIDI 输入端口；传入 `None` 断开既有连接，打开失败时保持既有连接不变。
    pub fn select_midi_input_port(
        &mut self,
        port_name: Option<String>,
    ) -> Result<Option<String>, RuntimeError> {
        let Some(wanted) = port_name else {
            self.recording.midi_input = None;
            self.recording.selected_midi_port = None;
            return Ok(None);
        };
        if self.recording.selected_midi_port.as_deref() == Some(wanted.as_str())
            && self.recording.midi_input.is_some()
        {
            return Ok(Some(wanted));
        }

        let control = Arc::clone(&self.engine_control);
        let armed = Arc::clone(&self.recording.armed_track_id);
        let capture = Arc::clone(&self.recording.midi_capture);
        let handle = spawn_midi_input(Some(&wanted), move |msg| {
            handle_external_midi_message(&control, &armed, &capture, msg);
        })?;

        let resolved = handle.port_name().to_owned();
        self.recording.midi_input = Some(handle);
        self.recording.selected_midi_port = Some(resolved.clone());
        Ok(Some(resolved))
    }

    /// 设置当前预备录音/实时 MIDI 试听目标轨道（传入 `None` 取消预备）。
    pub fn set_armed_track(&mut self, track_id: Option<TrackId>) -> Result<(), RuntimeError> {
        if let Some(ref tid) = track_id {
            let project = self.require_project()?;
            let Some(track) = project.find_track(tid) else {
                return Err(RuntimeError::NotFound(format!("轨道 `{tid}` 不存在")));
            };
            if track.is_frozen() {
                return Err(RuntimeError::InvalidState(format!(
                    "轨道「{}」已冻结，请先解冻后再录音",
                    track.name
                )));
            }
        }
        self.recording.set_armed(track_id);
        Ok(())
    }

    /// 局部更新内置节拍器开关与增益（增益自动钳位到 `0.0..=1.0`，非有限值归零）。
    pub fn set_metronome(
        &mut self,
        enabled: Option<bool>,
        gain: Option<f32>,
    ) -> Result<(bool, f32), RuntimeError> {
        let (next_enabled, next_gain) = self.preview_metronome(enabled, gain);
        self.with_engine_control(|control| control.set_metronome(next_enabled, next_gain))?;
        self.recording.metronome_enabled = next_enabled;
        self.recording.metronome_gain = next_gain;
        Ok((next_enabled, next_gain))
    }

    /// 在指定轨道启动录音（可选 `0..=4` 小节预备拍与输入设备覆盖）。
    pub fn start_recording(
        &mut self,
        track_id: TrackId,
        count_in_bars: u32,
        input_device: Option<String>,
    ) -> Result<RecordingStatus, RuntimeError> {
        let (track_kind, tempo, time_sig) =
            self.validate_start_recording(&track_id, count_in_bars)?;

        let active_audio = match track_kind {
            TrackKind::Audio => {
                let device = input_device.or_else(|| self.recording.selected_input_device.clone());
                Some(ActiveAudioCapture::start(device)?)
            },
            TrackKind::Midi => {
                self.recording.set_armed(Some(track_id.clone()));
                if let Ok(mut capture) = self.recording.midi_capture.lock() {
                    capture.reset();
                    capture.armed_track_id = Some(track_id.clone());
                }
                None
            },
            _ => {
                return Err(RuntimeError::InvalidState(
                    "检测到尚未支持的轨道类型，无法启动录音".to_owned(),
                ));
            },
        };

        self.recording.active_audio = active_audio;
        self.recording.target_track_id = Some(track_id);
        self.recording.target_track_kind = Some(track_kind);
        self.recording.input_peak = (0.0, 0.0);

        if count_in_bars > 0 {
            self.begin_count_in(count_in_bars, tempo, time_sig);
        } else if let Err(err) = self.enter_recording_phase() {
            self.cancel_recording();
            return Err(err);
        }

        Ok(self.recording_status())
    }

    /// 停止当前录音（或取消预备拍）；若采集到有效内容则原子提交为单条可撤销片段。
    pub fn stop_recording(&mut self) -> Result<Value, RuntimeError> {
        Ok(self.stop_recording_detailed()?.data)
    }

    /// 读取当前录音状态机、节拍器与输入峰值快照。
    pub fn recording_status(&self) -> RecordingStatus {
        let elapsed_frames = if self.recording.phase == RecordingPhase::Recording {
            self.current_transport_frame()
                .as_i64()
                .saturating_sub(self.recording.start_frame)
                .max(0)
        } else {
            0
        };
        RecordingStatus {
            phase: self.recording.phase,
            track_id: self.recording.target_track_id.clone(),
            count_in_remaining_beats: self
                .recording
                .count_in
                .as_ref()
                .map_or(0, |ci| ci.remaining_beats),
            elapsed_frames,
            metronome_enabled: self.recording.metronome_enabled,
            metronome_gain: self.recording.metronome_gain,
            selected_input_device: self.recording.selected_input_device.clone(),
            selected_midi_port: self.recording.selected_midi_port.clone(),
            armed_track_id: self.recording.armed_track(),
            input_peak_left: self.recording.input_peak.0,
            input_peak_right: self.recording.input_peak.1,
        }
    }

    /// 非阻塞推进输入表头峰值与录前预备拍倒计时（由 `poll_telemetry()` 自动驱动）。
    pub fn tick_recording(&mut self) {
        self.recording.input_peak = self
            .recording
            .active_audio
            .as_ref()
            .map_or((0.0, 0.0), ActiveAudioCapture::take_peaks);

        if self.recording.phase != RecordingPhase::CountingIn {
            return;
        }
        let Some(count_in) = self.recording.count_in.as_mut() else {
            self.cancel_recording();
            return;
        };
        if Instant::now() < count_in.next_beat_at {
            return;
        }

        if count_in.remaining_beats > 1 {
            count_in.remaining_beats -= 1;
            count_in.beat_index_in_bar =
                (count_in.beat_index_in_bar + 1) % count_in.beats_per_bar.max(1);
            let accent = count_in.beat_index_in_bar == 0;
            count_in.next_beat_at += count_in.beat_duration;
            let _ = self.with_engine_control(|control| control.trigger_metronome_click(accent));
        } else if self.enter_recording_phase().is_err() {
            self.cancel_recording();
        }
    }

    pub(crate) fn preview_metronome(
        &self,
        enabled: Option<bool>,
        gain: Option<f32>,
    ) -> (bool, f32) {
        let next_enabled = enabled.unwrap_or(self.recording.metronome_enabled);
        let next_gain = gain.map_or(self.recording.metronome_gain, |val| {
            safe_clamp_f32(val, 0.0, 1.0)
        });
        (next_enabled, next_gain)
    }

    pub(crate) fn validate_start_recording(
        &self,
        track_id: &TrackId,
        count_in_bars: u32,
    ) -> Result<(TrackKind, Tempo, TimeSignature), RuntimeError> {
        if count_in_bars > MAX_COUNT_IN_BARS {
            return Err(RuntimeError::InvalidArgs(format!(
                "预备拍小节数超出允许范围（0..={MAX_COUNT_IN_BARS}）：{count_in_bars}"
            )));
        }
        if self.recording.phase != RecordingPhase::Idle {
            return Err(RuntimeError::InvalidState(
                "当前已处于录音或预备拍状态，请先停止当前录音".to_owned(),
            ));
        }
        let project = self.require_project()?;
        let Some(track) = project.find_track(track_id) else {
            return Err(RuntimeError::NotFound(format!("轨道 `{track_id}` 不存在")));
        };
        if track.is_frozen() {
            return Err(RuntimeError::InvalidState(format!(
                "轨道「{}」已冻结，请先解冻后再录音",
                track.name
            )));
        }
        Ok((track.kind, project.tempo, project.time_signature))
    }

    pub(crate) fn stop_recording_detailed(&mut self) -> Result<StopRecordingOutcome, RuntimeError> {
        match self.recording.phase {
            RecordingPhase::Idle => Ok(empty_outcome(None, 0)),
            RecordingPhase::CountingIn => {
                let track_id = self.recording.target_track_id.clone();
                self.cancel_recording();
                Ok(empty_outcome(track_id.as_ref(), 0))
            },
            RecordingPhase::Recording => self.finish_active_recording(),
        }
    }

    fn begin_count_in(&mut self, count_in_bars: u32, tempo: Tempo, time_sig: TimeSignature) {
        if self.cached_is_playing {
            let _ = self.with_engine_control(EngineControl::stop);
            self.cached_is_playing = false;
            self.cached_telemetry.is_playing = false;
            let frame = self.current_transport_frame();
            let (cur_tempo, sr) = self.transport_clock();
            self.events.emit(&RuntimeEvent::TransportChanged {
                is_playing: false,
                frame,
                tick: Tick::from_frame(frame, cur_tempo, sr),
            });
        }

        let beats_per_bar = u32::from(time_sig.numerator.max(1));
        let total_beats = count_in_bars.saturating_mul(beats_per_bar);
        let denom = f64::from(time_sig.denominator.max(1));
        let beat_secs = ((4.0 / denom) * (60.0 / tempo.as_f64().max(1.0))).clamp(0.05, 10.0);
        let beat_duration = Duration::from_secs_f64(beat_secs);

        self.recording.count_in = Some(CountInState {
            next_beat_at: Instant::now() + beat_duration,
            beat_duration,
            remaining_beats: total_beats,
            beat_index_in_bar: 0,
            beats_per_bar,
        });
        self.recording.phase = RecordingPhase::CountingIn;
        let _ = self.with_engine_control(|control| control.trigger_metronome_click(true));
    }

    fn enter_recording_phase(&mut self) -> Result<(), RuntimeError> {
        let start_frame = self.current_transport_frame().as_i64().max(0);
        self.recording.start_frame = start_frame;
        self.recording.count_in = None;
        self.recording.phase = RecordingPhase::Recording;

        if let Some(audio) = self.recording.active_audio.as_ref() {
            audio.set_recording(true);
        }
        if self.recording.target_track_kind == Some(TrackKind::Midi)
            && let Ok(mut capture) = self.recording.midi_capture.lock()
        {
            capture.start_frame = start_frame;
            capture.open_notes.clear();
            capture.completed_notes.clear();
            capture.active = true;
        }

        self.with_engine_control(EngineControl::play)?;
        let (tempo, sr) = self.transport_clock();
        self.cached_frame = Frame(start_frame);
        self.cached_is_playing = true;
        self.cached_telemetry.transport_frame = Frame(start_frame);
        self.cached_telemetry.is_playing = true;
        self.events.emit(&RuntimeEvent::TransportChanged {
            is_playing: true,
            frame: Frame(start_frame),
            tick: Tick::from_frame(Frame(start_frame), tempo, sr),
        });
        Ok(())
    }

    fn finish_active_recording(&mut self) -> Result<StopRecordingOutcome, RuntimeError> {
        let stop_frame = self.current_transport_frame().as_i64().max(0);
        let track_id = self.recording.target_track_id.take();
        let track_kind = self.recording.target_track_kind.take();
        let start_frame = self.recording.start_frame;
        self.recording.phase = RecordingPhase::Idle;
        self.recording.count_in = None;
        self.recording.start_frame = 0;
        self.recording.input_peak = (0.0, 0.0);

        self.audition_scheduler.cancel_all();
        let _ = self.with_engine_control(EngineControl::stop);
        let (tempo, active_sr) = self.transport_clock();
        self.cached_is_playing = false;
        self.cached_frame = Frame(stop_frame);
        self.cached_telemetry.is_playing = false;
        self.cached_telemetry.transport_frame = Frame(stop_frame);
        self.events.emit(&RuntimeEvent::TransportChanged {
            is_playing: false,
            frame: Frame(stop_frame),
            tick: Tick::from_frame(Frame(stop_frame), tempo, active_sr),
        });

        let Some(track_id) = track_id else {
            self.cancel_recording();
            return Ok(empty_outcome(None, 0));
        };

        match track_kind {
            Some(TrackKind::Audio) => self.commit_audio_take(&track_id, start_frame, active_sr),
            Some(TrackKind::Midi) => {
                self.commit_midi_take(&track_id, start_frame, stop_frame, tempo, active_sr)
            },
            _ => Ok(empty_outcome(Some(&track_id), 0)),
        }
    }
}
