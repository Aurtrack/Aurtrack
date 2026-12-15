//! 音频输入设备、外部 MIDI 输入端口、轨道预备录音与录音状态查询异步命令集合。
//!
//! 全部命令均经 `run_blocking` 卸载到后台阻塞线程池执行，绝不阻塞 WebView2 主界面线程；
//! 纯设备枚举直接调用 `aurtrack-io` 而不持有 `RuntimeSession` 互斥锁，避免阻塞实时遥测与命令总线。

use aurtrack_core::TrackId;
use tauri::State;

use crate::commands::{lock_session, run_blocking};
use crate::dto_recording::{
    InputDeviceDto, MidiInputPortDto, RecordingStatusDto, input_device_to_dto,
    midi_input_port_to_dto, recording_status_to_dto,
};
use crate::state::DesktopState;

/// 枚举本机可用音频输入设备列表（不打开设备，不提前申请麦克风权限）。
#[allow(clippy::needless_pass_by_value)] // Tauri 命令宏要求注入 `State<'_, T>` 按值传递。
#[tauri::command]
#[specta::specta]
pub async fn list_audio_input_devices(
    state: State<'_, DesktopState>,
) -> Result<Vec<InputDeviceDto>, String> {
    let _ = state;
    run_blocking(|| {
        let devices = aurtrack_io::list_input_devices().map_err(|err| err.to_string())?;
        Ok(devices.iter().map(input_device_to_dto).collect())
    })
    .await
}

/// 选择或清除音频输入设备偏好（`None` 表示回退系统默认输入设备），返回最新录音状态快照。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn select_audio_input_device(
    state: State<'_, DesktopState>,
    device_name: Option<String>,
) -> Result<RecordingStatusDto, String> {
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.select_audio_input_device(device_name)
                .map_err(|err| err.to_string())?;
            Ok(recording_status_to_dto(&rt.recording_status()))
        })
    })
    .await
}

/// 枚举本机可用外部 MIDI 输入端口列表；无头或后端不可用时返回可读错误字符串而非 panic。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn list_midi_inputs(
    state: State<'_, DesktopState>,
) -> Result<Vec<MidiInputPortDto>, String> {
    let _ = state;
    run_blocking(|| {
        let ports = aurtrack_io::list_midi_input_ports().map_err(|err| err.to_string())?;
        Ok(ports.iter().map(midi_input_port_to_dto).collect())
    })
    .await
}

/// 连接或断开外部 MIDI 输入端口（`None` 表示断开当前连接），返回最新录音状态快照。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn select_midi_input(
    state: State<'_, DesktopState>,
    port_name: Option<String>,
) -> Result<RecordingStatusDto, String> {
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.select_midi_input_port(port_name)
                .map_err(|err| err.to_string())?;
            Ok(recording_status_to_dto(&rt.recording_status()))
        })
    })
    .await
}

/// 设置或取消当前预备录音/实时 MIDI 试听目标轨道（`None` 表示取消预备），返回最新录音状态快照。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn set_armed_track(
    state: State<'_, DesktopState>,
    track_id: Option<String>,
) -> Result<RecordingStatusDto, String> {
    let tid = track_id
        .map(TrackId::new)
        .transpose()
        .map_err(|err| format!("轨道 ID 非法：{err}"))?;
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.set_armed_track(tid).map_err(|err| err.to_string())?;
            Ok(recording_status_to_dto(&rt.recording_status()))
        })
    })
    .await
}

/// 读取当前实时录音状态机、节拍器、输入设备选择与输入峰值快照。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn get_recording_status(
    state: State<'_, DesktopState>,
) -> Result<RecordingStatusDto, String> {
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            Ok(recording_status_to_dto(&rt.recording_status()))
        })
    })
    .await
}
