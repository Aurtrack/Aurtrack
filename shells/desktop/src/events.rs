//! 运行时事件转发与 60Hz 低噪声遥测推送线程。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use aurtrack_core::{Frame, SampleRate, Tempo, Tick};
use aurtrack_runtime::{
    ClapGuiRegistry, LiveMeterSnapshot, RecordingPhase, RuntimeEvent, RuntimeSession,
};
use tauri::AppHandle;
use tauri_specta::Event;

use crate::dto::{ProjectChangedEvent, TelemetryEvent, TransportChangedEvent};
use crate::dto_recording::recording_phase_to_str;
use crate::plugin_gui::PluginGuiManager;

/// 遥测线程采样周期（约 60Hz），平衡电平表流畅度与 CPU 占用。
const TELEMETRY_INTERVAL: Duration = Duration::from_millis(16);

/// 事件转发线程轮询关闭标志的超时窗口，确保退出时迅速收敛。
const EVENT_POLL_TIMEOUT: Duration = Duration::from_millis(50);

/// 低于该阈值的残余峰值视为静音，避免停播空闲期因极小浮点噪声持续广播事件。
pub(crate) const PEAK_SILENCE_EPSILON: f32 = 0.0001;

/// 遥测事件组装所需的轻量录音状态与输入峰值切片。
#[derive(Debug, Clone, Copy)]
pub(crate) struct RecordingTelemetry {
    pub(crate) phase: RecordingPhase,
    pub(crate) count_in_remaining_beats: u32,
    pub(crate) input_peak: (f32, f32),
}

/// 派生专用事件转发线程：将 `RuntimeSession` 的文档与走带变更即时推送给前端 WebView。
pub(crate) fn spawn_event_forwarder(
    app_handle: AppHandle,
    rx: mpsc::Receiver<RuntimeEvent>,
    session: Arc<Mutex<RuntimeSession>>,
    last_revision: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("aurtrack-desktop-events".to_owned())
        .spawn(move || {
            while !shutdown.load(Ordering::Acquire) {
                match rx.recv_timeout(EVENT_POLL_TIMEOUT) {
                    Ok(event) => {
                        forward_runtime_event(&app_handle, &session, &last_revision, event);
                    },
                    Err(mpsc::RecvTimeoutError::Timeout) => {},
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        })
        .map_err(|err| format!("启动桌面事件转发线程失败：{err}"))
}

/// 派生单个 60Hz 遥测推送线程：仅在播放中、存在有效电平或状态变化时发射遥测，并驱动活跃 CLAP GUI 泵。
pub(crate) fn spawn_telemetry_loop(
    app_handle: AppHandle,
    session: Arc<Mutex<RuntimeSession>>,
    active_sample_rate_hz: Arc<AtomicU32>,
    plugin_gui: PluginGuiManager,
    gui_registry: ClapGuiRegistry,
    shutdown: Arc<AtomicBool>,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("aurtrack-desktop-telemetry".to_owned())
        .spawn(move || {
            let mut last_emitted: Option<TelemetryEvent> = None;
            while !shutdown.load(Ordering::Acquire) {
                if let Some(event) = sample_telemetry_snapshot(&session, &active_sample_rate_hz)
                    && should_emit_telemetry(&event, last_emitted.as_ref())
                {
                    let _ = event.emit(&app_handle);
                    last_emitted = Some(event);
                }
                if !shutdown.load(Ordering::Acquire) {
                    plugin_gui.pump_active(&app_handle, &gui_registry);
                }
                thread::sleep(TELEMETRY_INTERVAL);
            }
        })
        .map_err(|err| format!("启动桌面 60Hz 遥测线程失败：{err}"))
}

/// 将底层峰值、播放头帧、录音状态与主总线实时响度/频谱组装为前端 `TelemetryEvent`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_telemetry_event(
    transport_frame: Frame,
    is_playing: bool,
    master_peak: (f32, f32),
    raw_track_peaks: &[(f32, f32)],
    raw_bus_peaks: &[(f32, f32)],
    tempo: Tempo,
    sample_rate: SampleRate,
    recording: RecordingTelemetry,
    meter: &LiveMeterSnapshot,
) -> TelemetryEvent {
    let tick = Tick::from_frame(transport_frame, tempo, sample_rate);
    let clean_master = [sanitize_peak(master_peak.0), sanitize_peak(master_peak.1)];
    let clean_tracks = raw_track_peaks
        .iter()
        .map(|&(left, right)| [sanitize_peak(left), sanitize_peak(right)])
        .collect();
    let clean_buses = raw_bus_peaks
        .iter()
        .map(|&(left, right)| [sanitize_peak(left), sanitize_peak(right)])
        .collect();
    let spectrum_bands = meter
        .spectrum_bands
        .iter()
        .map(|&v| {
            if v.is_finite() && v > 0.001 {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .collect();

    TelemetryEvent {
        transport_frame: transport_frame.as_i64() as f64,
        transport_tick: tick.as_i64() as f64,
        is_playing,
        master_peak: clean_master,
        track_peaks: clean_tracks,
        bus_peaks: clean_buses,
        recording_phase: recording_phase_to_str(recording.phase).to_owned(),
        count_in_remaining_beats: recording.count_in_remaining_beats,
        input_peak_left: sanitize_peak(recording.input_peak.0),
        input_peak_right: sanitize_peak(recording.input_peak.1),
        lufs_momentary: sanitize_lufs(meter.momentary_lufs),
        lufs_short_term: sanitize_lufs(meter.short_term_lufs),
        lufs_integrated: sanitize_lufs(meter.integrated_lufs),
        stereo_correlation: if meter.stereo_correlation.is_finite() {
            meter.stereo_correlation.clamp(-1.0, 1.0)
        } else {
            0.0
        },
        spectrum_bands,
    }
}

/// 决定本帧遥测是否需要向前端发射，在空闲静音期保持零 IPC 噪声，并在预备拍/录音/输入有信号时持续放行。
pub(crate) fn should_emit_telemetry(
    current: &TelemetryEvent,
    last_emitted: Option<&TelemetryEvent>,
) -> bool {
    if current.is_playing
        || current.recording_phase != "idle"
        || has_audible_peak(
            current.master_peak,
            &current.track_peaks,
            &current.bus_peaks,
            [current.input_peak_left, current.input_peak_right],
        )
    {
        return true;
    }
    last_emitted != Some(current)
}

fn forward_runtime_event(
    app_handle: &AppHandle,
    session: &Arc<Mutex<RuntimeSession>>,
    last_revision: &AtomicU64,
    event: RuntimeEvent,
) {
    match event {
        RuntimeEvent::ProjectChanged { revision, reason } => {
            last_revision.store(revision, Ordering::Release);
            let payload = ProjectChangedEvent {
                revision: revision as f64,
                reason,
            };
            let _ = payload.emit(app_handle);
        },
        RuntimeEvent::TransportChanged {
            is_playing,
            frame,
            tick,
        } => {
            let payload = TransportChangedEvent {
                is_playing,
                frame: frame.as_i64() as f64,
                tick: tick.as_i64() as f64,
            };
            let _ = payload.emit(app_handle);
        },
        RuntimeEvent::AudioDeviceChanged { .. } => {
            let revision = session.lock().map_or(0.0, |guard| guard.revision() as f64);
            let payload = ProjectChangedEvent {
                revision,
                reason: "audio.device_changed".to_owned(),
            };
            let _ = payload.emit(app_handle);
        },
        _ => {},
    }
}

fn sample_telemetry_snapshot(
    session: &Arc<Mutex<RuntimeSession>>,
    active_sample_rate_hz: &AtomicU32,
) -> Option<TelemetryEvent> {
    // 使用 try_lock 避免慢速命令（如离线导出或素材导入）阻塞遥测周期的优雅退出检查。
    let mut guard = session.try_lock().ok()?;
    let frame = guard.poll_telemetry();
    let meter = guard.poll_live_meter();
    let rec_status = guard.recording_status();
    let recording = RecordingTelemetry {
        phase: rec_status.phase,
        count_in_remaining_beats: rec_status.count_in_remaining_beats,
        input_peak: (rec_status.input_peak_left, rec_status.input_peak_right),
    };
    let tempo = guard
        .project()
        .map_or(Tempo::DEFAULT, |project| project.tempo);
    let cached_hz = active_sample_rate_hz.load(Ordering::Acquire);
    let sample_rate = SampleRate::new(cached_hz).unwrap_or_else(|_| {
        guard
            .project()
            .map_or(SampleRate::DEFAULT, |project| project.sample_rate)
    });

    let raw_tracks: Vec<(f32, f32)> = (0..frame.track_count)
        .filter_map(|idx| frame.track_peak(idx))
        .collect();
    let raw_buses: Vec<(f32, f32)> = (0..frame.bus_count)
        .filter_map(|idx| frame.bus_peak(idx))
        .collect();
    Some(build_telemetry_event(
        frame.transport_frame,
        frame.is_playing,
        frame.master_peak,
        &raw_tracks,
        &raw_buses,
        tempo,
        sample_rate,
        recording,
        &meter,
    ))
}

fn sanitize_lufs(value: f32) -> f32 {
    if !value.is_finite() || value <= -120.0 {
        -120.0
    } else {
        value.min(12.0)
    }
}

fn sanitize_peak(value: f32) -> f32 {
    if !value.is_finite() || value <= PEAK_SILENCE_EPSILON {
        0.0
    } else {
        value
    }
}

fn has_audible_peak(
    master: [f32; 2],
    tracks: &[[f32; 2]],
    buses: &[[f32; 2]],
    input: [f32; 2],
) -> bool {
    master[0] > PEAK_SILENCE_EPSILON
        || master[1] > PEAK_SILENCE_EPSILON
        || input[0] > PEAK_SILENCE_EPSILON
        || input[1] > PEAK_SILENCE_EPSILON
        || tracks
            .iter()
            .chain(buses.iter())
            .any(|pair| pair[0] > PEAK_SILENCE_EPSILON || pair[1] > PEAK_SILENCE_EPSILON)
}
