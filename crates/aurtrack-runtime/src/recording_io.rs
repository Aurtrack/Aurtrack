use std::fmt;
use std::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use aurtrack_core::{MidiPitch, SampleRate, TrackId, Velocity};
use aurtrack_doc::TrackKind;
use aurtrack_engine::{DEFAULT_METRONOME_GAIN, EngineControl};
use aurtrack_io::{AudioInputHandle, InputConfig, MidiInputHandle, MidiMessage, spawn_audio_input};
use rtrb::Consumer;

use crate::RuntimeError;
use crate::RuntimeSession;
use crate::recording::RecordingPhase;
use crate::recording_commit::{MidiCaptureState, record_midi_message};

/// 音频采集抽干线程单次从无锁环缓冲读取的最大立体声帧数。
const DRAIN_CHUNK_FRAMES: usize = 4_096;

/// 音频采集抽干线程在环缓冲为空时的短暂休眠间隔。
const DRAIN_IDLE_SLEEP: Duration = Duration::from_millis(5);

/// 录前预备拍非阻塞倒计时状态。
#[derive(Debug, Clone, Copy)]
pub(crate) struct CountInState {
    pub(crate) next_beat_at: Instant,
    pub(crate) beat_duration: Duration,
    pub(crate) remaining_beats: u32,
    pub(crate) beat_index_in_bar: u32,
    pub(crate) beats_per_bar: u32,
}

/// 活跃音频输入采集句柄及其后台解交错抽干线程；析构时自动停止并回收线程。
pub(crate) struct ActiveAudioCapture {
    handle: Option<AudioInputHandle>,
    sample_rate: SampleRate,
    recording_active: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    buffer: Arc<Mutex<(Vec<f32>, Vec<f32>)>>,
    drain_thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for ActiveAudioCapture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ActiveAudioCapture")
            .field("sample_rate", &self.sample_rate)
            .field(
                "recording_active",
                &self.recording_active.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl ActiveAudioCapture {
    pub(crate) fn start(device_name: Option<String>) -> Result<Self, RuntimeError> {
        let config = match device_name {
            Some(name) => InputConfig::default_device().with_device_name(name),
            None => InputConfig::default_device(),
        };
        let (handle, consumer) = spawn_audio_input(config)?;
        let sample_rate = handle.sample_rate();
        let recording_active = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let buffer = Arc::new(Mutex::new((Vec::new(), Vec::new())));

        let thread_active = Arc::clone(&recording_active);
        let thread_stop = Arc::clone(&stop_flag);
        let thread_buffer = Arc::clone(&buffer);
        let drain_thread = match thread::Builder::new()
            .name("aurtrack-rec-drain".to_owned())
            .spawn(move || {
                audio_drain_loop(consumer, &thread_active, &thread_stop, &thread_buffer);
            }) {
            Ok(thread) => thread,
            Err(err) => {
                handle.stop();
                return Err(RuntimeError::InvalidState(format!(
                    "启动音频录制抽干线程失败：{err}"
                )));
            },
        };

        Ok(Self {
            handle: Some(handle),
            sample_rate,
            recording_active,
            stop_flag,
            buffer,
            drain_thread: Some(drain_thread),
        })
    }

    pub(crate) fn take_peaks(&self) -> (f32, f32) {
        self.handle
            .as_ref()
            .map_or((0.0, 0.0), AudioInputHandle::take_peaks)
    }

    pub(crate) fn set_recording(&self, active: bool) {
        self.recording_active.store(active, Ordering::Release);
    }

    /// 停止音频采集流并等待抽干线程退出；`flush_samples` 为 `true` 时先冲刷环缓冲尾部样本。
    pub(crate) fn finish(mut self, flush_samples: bool) -> (Vec<f32>, Vec<f32>, SampleRate, u64) {
        if !flush_samples {
            self.recording_active.store(false, Ordering::Release);
        }
        let dropped = self
            .handle
            .as_ref()
            .map_or(0, AudioInputHandle::dropped_frames);
        if let Some(handle) = self.handle.take() {
            handle.stop();
        }
        self.stop_flag.store(true, Ordering::Release);
        if let Some(thread) = self.drain_thread.take() {
            let _ = thread.join();
        }
        self.recording_active.store(false, Ordering::Release);

        let (left, right) = if flush_samples {
            self.buffer.lock().map_or_else(
                |_| (Vec::new(), Vec::new()),
                |mut guard| mem::take(&mut *guard),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        (left, right, self.sample_rate, dropped)
    }
}

impl Drop for ActiveAudioCapture {
    fn drop(&mut self) {
        self.recording_active.store(false, Ordering::Release);
        self.handle.take();
        self.stop_flag.store(true, Ordering::Release);
        if let Some(thread) = self.drain_thread.take() {
            let _ = thread.join();
        }
    }
}

/// `RuntimeSession` 内部持有的录音状态机、输入句柄与节拍器配置。
pub(crate) struct RecordingController {
    pub(crate) phase: RecordingPhase,
    pub(crate) target_track_id: Option<TrackId>,
    pub(crate) target_track_kind: Option<TrackKind>,
    pub(crate) count_in: Option<CountInState>,
    pub(crate) start_frame: i64,
    pub(crate) metronome_enabled: bool,
    pub(crate) metronome_gain: f32,
    pub(crate) selected_input_device: Option<String>,
    pub(crate) selected_midi_port: Option<String>,
    pub(crate) armed_track_id: Arc<Mutex<Option<TrackId>>>,
    pub(crate) midi_capture: Arc<Mutex<MidiCaptureState>>,
    pub(crate) midi_input: Option<MidiInputHandle>,
    pub(crate) active_audio: Option<ActiveAudioCapture>,
    pub(crate) input_peak: (f32, f32),
}

impl Default for RecordingController {
    fn default() -> Self {
        Self {
            phase: RecordingPhase::Idle,
            target_track_id: None,
            target_track_kind: None,
            count_in: None,
            start_frame: 0,
            metronome_enabled: false,
            metronome_gain: DEFAULT_METRONOME_GAIN,
            selected_input_device: None,
            selected_midi_port: None,
            armed_track_id: Arc::new(Mutex::new(None)),
            midi_capture: Arc::new(Mutex::new(MidiCaptureState::default())),
            midi_input: None,
            active_audio: None,
            input_peak: (0.0, 0.0),
        }
    }
}

impl fmt::Debug for RecordingController {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecordingController")
            .field("phase", &self.phase)
            .field("target_track_id", &self.target_track_id)
            .field("metronome_enabled", &self.metronome_enabled)
            .field("metronome_gain", &self.metronome_gain)
            .field("selected_input_device", &self.selected_input_device)
            .field("selected_midi_port", &self.selected_midi_port)
            .field("midi_input_connected", &self.midi_input.is_some())
            .finish_non_exhaustive()
    }
}

impl RecordingController {
    pub(crate) fn armed_track(&self) -> Option<TrackId> {
        self.armed_track_id
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub(crate) fn set_armed(&self, track_id: Option<TrackId>) {
        if let Ok(mut guard) = self.armed_track_id.lock() {
            guard.clone_from(&track_id);
        }
        if let Ok(mut capture) = self.midi_capture.lock() {
            capture.armed_track_id = track_id;
        }
    }
}

impl RuntimeSession {
    pub(crate) fn cancel_recording(&mut self) {
        if let Some(audio) = self.recording.active_audio.take() {
            let _ = audio.finish(false);
        }
        if let Ok(mut capture) = self.recording.midi_capture.lock() {
            capture.reset();
        }
        self.recording.phase = RecordingPhase::Idle;
        self.recording.target_track_id = None;
        self.recording.target_track_kind = None;
        self.recording.count_in = None;
        self.recording.start_frame = 0;
        self.recording.input_peak = (0.0, 0.0);
    }

    pub(crate) fn cancel_recording_and_disarm(&mut self) {
        self.cancel_recording();
        self.recording.set_armed(None);
    }

    pub(crate) fn capture_audition_note_if_recording(
        &self,
        track_id: &TrackId,
        pitch: MidiPitch,
        velocity: Velocity,
        on: bool,
    ) {
        let msg = if on {
            MidiMessage::NoteOn {
                channel: 0,
                pitch,
                velocity,
            }
        } else {
            MidiMessage::NoteOff { channel: 0, pitch }
        };
        self.capture_audition_midi_message_if_recording(track_id, msg);
    }

    pub(crate) fn capture_audition_midi_message_if_recording(
        &self,
        track_id: &TrackId,
        msg: MidiMessage,
    ) {
        if self.recording.phase != RecordingPhase::Recording
            || self.recording.target_track_id.as_ref() != Some(track_id)
        {
            return;
        }
        let frame = self.current_transport_frame().as_i64();
        if let Ok(mut capture) = self.recording.midi_capture.lock()
            && capture.active
            && capture.armed_track_id.as_ref() == Some(track_id)
        {
            record_midi_message(&mut capture, frame, msg);
        }
    }
}

/// 处理来自外部 MIDI 输入端口线程的消息：先触发低延迟实时试听，若正在录 MIDI 再写入录制缓冲。
pub(crate) fn handle_external_midi_message(
    engine_control: &Mutex<EngineControl>,
    armed_track_id: &Mutex<Option<TrackId>>,
    midi_capture: &Mutex<MidiCaptureState>,
    msg: MidiMessage,
) {
    let armed = armed_track_id.lock().ok().and_then(|guard| guard.clone());
    let frame = if let Ok(mut control) = engine_control.lock() {
        let current = control.current_frame_relaxed().as_i64();
        if let Some(ref track_id) = armed {
            match msg {
                MidiMessage::NoteOn {
                    pitch, velocity, ..
                } => {
                    let _ = control.audition_note(track_id, pitch, velocity, true);
                },
                MidiMessage::NoteOff { pitch, .. } => {
                    let _ = control.audition_note(track_id, pitch, Velocity::new(0.0), false);
                },
                MidiMessage::ControlChange {
                    controller, value, ..
                } => {
                    let _ = control.audition_midi_cc(track_id, controller, value);
                },
                MidiMessage::PitchBend { value, .. } => {
                    let _ = control.audition_pitch_bend(track_id, value);
                },
                _ => {},
            }
        }
        current
    } else {
        return;
    };

    if let Ok(mut capture) = midi_capture.lock()
        && capture.active
    {
        record_midi_message(&mut capture, frame, msg);
    }
}

/// 音频采集后台抽干循环：将无锁环缓冲中的交错立体声持续解交错写入共享缓冲。
///
/// 当 `recording_active` 为 `false`（如预备拍期间）时主动丢弃旧样本，避免溢出并在正式开录时对齐实时输入；
/// 停止时由调用方先关闭生产者句柄再置位 `stop_flag`，确保剩余样本全部冲刷完毕。
pub(crate) fn audio_drain_loop(
    mut consumer: Consumer<f32>,
    recording_active: &Arc<AtomicBool>,
    stop_flag: &Arc<AtomicBool>,
    buffer: &Arc<Mutex<(Vec<f32>, Vec<f32>)>>,
) {
    let mut temp_left = Vec::with_capacity(DRAIN_CHUNK_FRAMES);
    let mut temp_right = Vec::with_capacity(DRAIN_CHUNK_FRAMES);

    loop {
        let stopping = stop_flag.load(Ordering::Acquire);
        let active = recording_active.load(Ordering::Acquire);
        let available_pairs = consumer.slots() / 2;
        if available_pairs == 0 {
            if stopping {
                break;
            }
            thread::sleep(DRAIN_IDLE_SLEEP);
            continue;
        }

        let pairs = available_pairs.min(DRAIN_CHUNK_FRAMES);
        if active {
            temp_left.clear();
            temp_right.clear();
            if let Ok(chunk) = consumer.read_chunk(pairs * 2) {
                let (first, second) = chunk.as_slices();
                deinterleave_ring_slices(first, second, &mut temp_left, &mut temp_right);
                chunk.commit_all();
            }
            if !temp_left.is_empty()
                && let Ok(mut guard) = buffer.lock()
            {
                guard.0.extend_from_slice(&temp_left);
                guard.1.extend_from_slice(&temp_right);
            }
        } else if let Ok(chunk) = consumer.read_chunk(pairs * 2) {
            chunk.commit_all();
        }
    }
}

/// 跨环形缓冲回绕边界安全解交错立体声样本对（兼容首段切片长度为奇数的情况）。
pub(crate) fn deinterleave_ring_slices(
    first: &[f32],
    second: &[f32],
    out_left: &mut Vec<f32>,
    out_right: &mut Vec<f32>,
) {
    let mut iter = first.iter().chain(second.iter()).copied();
    while let (Some(sample_l), Some(sample_r)) = (iter.next(), iter.next()) {
        out_left.push(sample_l);
        out_right.push(sample_r);
    }
}
