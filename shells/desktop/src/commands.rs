//! Tauri + Specta 核心异步命令集合：所有命令均卸载到阻塞线程池执行，绝不阻塞 WebView2 主界面线程。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use aurtrack_command::CommandRequest;
use aurtrack_core::{AssetId, BusId, Gain, MidiPitch, NodeId, Pan, TrackId, Velocity};
use aurtrack_host::{
    ScannerConfig, default_plugin_directory, inspect_plugin_in_process, scan_directory_with_config,
};
use aurtrack_runtime::RuntimeSession;
use serde_json::{Value, json};
use tauri::State;

use crate::dto::{
    AudioDeviceDto, DesktopBootstrapDto, DeviceParamDto, PluginScanResultDto, PluginSummaryDto,
    WaveformTileDto,
};
use crate::recovery::{
    discard_autosave_blocking, recover_autosave_blocking, snapshot_pending_recovery,
    sync_recovery_after_command,
};
use crate::snapshot::{
    audio_device_to_dto, built_in_preset_summaries, device_params_to_dto, history_to_dto,
    plugin_kind_to_str, project_to_dto_with_gui_state, waveform_tile_to_dto,
};
use crate::state::{DEFAULT_PROJECT_ID, DesktopState};

pub(crate) async fn run_blocking<T, F>(task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|err| format!("桌面后台命令任务异常中断：{err}"))?
}

pub(crate) fn lock_session<T>(
    session: &Arc<Mutex<RuntimeSession>>,
    action: impl FnOnce(&mut RuntimeSession) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = session
        .lock()
        .map_err(|_| "桌面运行时会话互斥锁异常中断".to_owned())?;
    action(&mut guard)
}

/// 拉取完整桌面前端引导快照（工程文档、修订号、撤销状态、音频输出状态与内置预设目录）。
#[allow(clippy::needless_pass_by_value)] // Tauri 命令宏要求注入 `State<'_, T>` 按值传递。
#[tauri::command]
#[specta::specta]
pub async fn get_bootstrap(state: State<'_, DesktopState>) -> Result<DesktopBootstrapDto, String> {
    let session = state.session_arc();
    let ipc_session_file = state.ipc_session_file_owned();
    let pending_recovery = state.pending_recovery_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            let project = rt
                .project()
                .ok_or_else(|| "当前运行时会话尚未加载工程".to_owned())?;
            let project_dir = rt
                .project_dir()
                .map(|dir| dir.to_string_lossy().into_owned());
            let history = history_to_dto(&rt.history_status());

            Ok(DesktopBootstrapDto {
                project: project_to_dto_with_gui_state(project, DEFAULT_PROJECT_ID, &|id| {
                    rt.clap_slot_gui_state(id)
                }),
                revision: rt.revision() as f64,
                project_dir,
                history,
                audio_output_active: rt.is_audio_output_active(),
                active_audio_device: rt.active_audio_device().map(ToOwned::to_owned),
                last_audio_error: rt.last_audio_error().map(ToOwned::to_owned),
                ipc_session_file,
                built_in_presets: built_in_preset_summaries(),
                recovery_snapshot: snapshot_pending_recovery(&pending_recovery),
            })
        })
    })
    .await
}

/// 经由统一命令总线执行文档或运行时命令，返回序列化后的标准 JSON 信封字符串。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn execute_command(
    state: State<'_, DesktopState>,
    cmd: String,
    args_json: String,
    dry_run: Option<bool>,
    gesture_id: Option<String>,
) -> Result<String, String> {
    let session = state.session_arc();
    let sample_rate_atomic = state.active_sample_rate_atomic();
    let last_revision = state.last_revision_atomic();
    let recovery_path = state.recovery_path_owned();
    let last_saved_revision = state.last_saved_revision_atomic();
    let last_autosaved_revision = state.last_autosaved_revision_atomic();
    let pending_recovery = state.pending_recovery_arc();
    run_blocking(move || {
        let args: Value = if args_json.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&args_json)
                .map_err(|err| format!("命令参数 JSON 解析失败：{err}"))?
        };
        let is_dry_run = dry_run.unwrap_or(false);
        let cmd_name = cmd.clone();
        let mut request = CommandRequest::new(cmd, args).with_dry_run(is_dry_run);
        if let Some(gesture) = gesture_id {
            request = request.with_gesture_id(gesture);
        }
        let (envelope, rev) = lock_session(&session, |rt| {
            let response = rt.dispatch_to_json(request);
            sample_rate_atomic.store(rt.active_sample_rate().as_u32(), Ordering::Release);
            let rev = rt.revision();
            last_revision.store(rev, Ordering::Release);
            Ok((response, rev))
        })?;
        sync_recovery_after_command(
            &cmd_name,
            is_dry_run,
            &envelope,
            rev,
            recovery_path.as_deref(),
            &last_saved_revision,
            &last_autosaved_revision,
            &pending_recovery,
        );
        serde_json::to_string(&envelope).map_err(|err| format!("序列化命令响应失败：{err}"))
    })
    .await
}

/// 恢复启动时探测到的崩溃自动保存快照，装入运行时会话并返回最新桌面引导快照。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn recover_autosave(
    state: State<'_, DesktopState>,
) -> Result<DesktopBootstrapDto, String> {
    let session = state.session_arc();
    let recovery_path = state.recovery_path_owned();
    let pending_recovery = state.pending_recovery_arc();
    let active_sr = state.active_sample_rate_atomic();
    let last_revision = state.last_revision_atomic();
    let last_saved = state.last_saved_revision_atomic();
    let last_autosaved = state.last_autosaved_revision_atomic();
    let ipc_session_file = state.ipc_session_file_owned();
    run_blocking(move || {
        recover_autosave_blocking(
            &session,
            recovery_path.as_deref(),
            &pending_recovery,
            &active_sr,
            &last_revision,
            &last_saved,
            &last_autosaved,
            ipc_session_file,
        )
    })
    .await
}

/// 放弃并删除启动时探测到的崩溃自动保存快照。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn discard_autosave(state: State<'_, DesktopState>) -> Result<(), String> {
    let recovery_path = state.recovery_path_owned();
    let pending_recovery = state.pending_recovery_arc();
    run_blocking(move || discard_autosave_blocking(recovery_path.as_deref(), &pending_recovery))
        .await
}

/// 轨道混音推子/声像/静音/独奏实时预览（直接写入无锁实时队列，不写入撤销栈）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn preview_track_mixer(
    state: State<'_, DesktopState>,
    track_id: String,
    gain: f32,
    pan: f32,
    muted: bool,
    solo: bool,
) -> Result<(), String> {
    let tid = TrackId::new(track_id).map_err(|err| format!("轨道 ID 非法：{err}"))?;
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.preview_track_mixer(&tid, Gain::new(gain), Pan::new(pan), muted, solo)
                .map_err(|err| err.to_string())
        })
    })
    .await
}

/// 总线混音实时预览（支持 `"bus-master"` 与自定义总线，不写入撤销栈）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn preview_bus_mixer(
    state: State<'_, DesktopState>,
    bus_id: String,
    gain: f32,
    pan: f32,
    muted: bool,
    solo: bool,
) -> Result<(), String> {
    let bid = BusId::new(bus_id).map_err(|err| format!("总线 ID 非法：{err}"))?;
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.preview_bus_mixer(&bid, Gain::new(gain), Pan::new(pan), muted, solo)
                .map_err(|err| err.to_string())
        })
    })
    .await
}

/// 主总线混音推子/声像/静音实时预览。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn preview_master_mixer(
    state: State<'_, DesktopState>,
    gain: f32,
    pan: f32,
    muted: bool,
) -> Result<(), String> {
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.preview_master_mixer(Gain::new(gain), Pan::new(pan), muted)
                .map_err(|err| err.to_string())
        })
    })
    .await
}

/// 旋钮拖拽期间实时推送单个设备参数事件，避免高频重建音频会话。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn preview_device_param(
    state: State<'_, DesktopState>,
    node_id: String,
    param_id: u32,
    value: f64,
) -> Result<(), String> {
    let nid = NodeId::new(node_id).map_err(|err| format!("设备槽 ID 非法：{err}"))?;
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.preview_device_param(&nid, param_id, value)
                .map_err(|err| err.to_string())
        })
    })
    .await
}

/// 钢琴窗点按或电脑键盘弹奏即时试听音符（支持按下触发与松开释音）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn audition_note(
    state: State<'_, DesktopState>,
    track_id: String,
    pitch: u32,
    velocity: f32,
    on: bool,
) -> Result<(), String> {
    let tid = TrackId::new(track_id).map_err(|err| format!("轨道 ID 非法：{err}"))?;
    let pitch_u8 =
        u8::try_from(pitch).map_err(|_| format!("MIDI 音高超出范围：{pitch}（须为 0..=127）"))?;
    let midi_pitch = MidiPitch::new(pitch_u8).map_err(|err| format!("MIDI 音高非法：{err}"))?;
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.audition_note(&tid, midi_pitch, Velocity::new(velocity), on)
                .map_err(|err| err.to_string())
        })
    })
    .await
}

/// 查询指定设备槽（透明节点组或 CLAP 插件）的参数元数据与当前生效值。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn get_device_parameters(
    state: State<'_, DesktopState>,
    node_id: String,
) -> Result<Vec<DeviceParamDto>, String> {
    let nid = NodeId::new(node_id).map_err(|err| format!("设备槽 ID 非法：{err}"))?;
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            let descriptors = rt.device_parameters(&nid).map_err(|err| err.to_string())?;
            let project = rt
                .project()
                .ok_or_else(|| "当前尚未加载工程，无法读取设备参数".to_owned())?;
            Ok(device_params_to_dto(project, &nid, &descriptors))
        })
    })
    .await
}

/// 按缩放层级与桶切片区间查询音频素材的立体声波形峰值瓦片。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn get_waveform_tile(
    state: State<'_, DesktopState>,
    asset_id: String,
    level_index: u32,
    start_bin: u32,
    count: u32,
) -> Result<WaveformTileDto, String> {
    let aid = AssetId::new(asset_id).map_err(|err| format!("媒体素材 ID 非法：{err}"))?;
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            let tile = rt
                .waveform_peaks(
                    &aid,
                    level_index as usize,
                    start_bin as usize,
                    count as usize,
                )
                .map_err(|err| err.to_string())?;
            Ok(waveform_tile_to_dto(&tile))
        })
    })
    .await
}

/// 枚举本机可用的立体声音频输出设备列表（在后台阻塞线程池执行，绝不卡死主窗口）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn list_audio_devices(
    state: State<'_, DesktopState>,
) -> Result<Vec<AudioDeviceDto>, String> {
    let _ = state;
    run_blocking(|| {
        let devices = aurtrack_io::list_output_devices().map_err(|err| err.to_string())?;
        Ok(devices.iter().map(audio_device_to_dto).collect())
    })
    .await
}

/// 切换或启用系统实时音频输出设备，`None` 表示使用系统默认输出设备。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn select_audio_device(
    state: State<'_, DesktopState>,
    device_name: Option<String>,
) -> Result<String, String> {
    let session = state.session_arc();
    let sample_rate_atomic = state.active_sample_rate_atomic();
    run_blocking(move || {
        lock_session(&session, |rt| {
            let active = rt
                .select_audio_device(device_name.as_deref())
                .map_err(|err| err.to_string())?;
            sample_rate_atomic.store(rt.active_sample_rate().as_u32(), Ordering::Release);
            Ok(active)
        })
    })
    .await
}

/// 在后台阻塞线程池中执行隔离 CLAP 插件扫描，绝不阻塞 UI 主线程与音频会话锁。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn scan_plugins(
    state: State<'_, DesktopState>,
    search_paths: Vec<String>,
) -> Result<PluginScanResultDto, String> {
    let scanner_config = state.scanner_config();
    tauri::async_runtime::spawn_blocking(move || {
        scan_plugins_blocking(search_paths, &scanner_config)
    })
    .await
    .map_err(|err| format!("CLAP 插件扫描后台任务异常中断：{err}"))
}

fn scan_plugins_blocking(search_paths: Vec<String>, config: &ScannerConfig) -> PluginScanResultDto {
    let dirs: Vec<PathBuf> = if search_paths.is_empty() {
        default_plugin_directory()
            .filter(|dir| dir.exists())
            .into_iter()
            .collect()
    } else {
        search_paths
            .into_iter()
            .map(|raw| raw.trim().to_owned())
            .filter(|raw| !raw.is_empty())
            .map(PathBuf::from)
            .collect()
    };

    let mut seen = BTreeSet::new();
    let mut plugins = Vec::new();
    let mut failures = Vec::new();

    for dir in &dirs {
        let report = match scan_directory_with_config(dir, config) {
            Ok(report) => report,
            Err(err) => {
                failures.push(format!("{}：{err}", dir.display()));
                continue;
            },
        };

        for info in report.plugins {
            let key = (info.path.clone(), info.id.clone());
            if !seen.insert(key) {
                continue;
            }
            let (latency_frames, has_state, has_gui, parameter_count) =
                match inspect_plugin_in_process(Path::new(&info.path), &info.id) {
                    Ok(caps) => (
                        caps.latency.frames(),
                        caps.has_state,
                        info.has_gui || caps.has_gui,
                        caps.parameters.len() as u32,
                    ),
                    Err(_) => (0, false, info.has_gui, 0),
                };

            plugins.push(PluginSummaryDto {
                plugin_id: info.id,
                name: info.name,
                vendor: info.vendor,
                version: info.version,
                path: info.path,
                kind: plugin_kind_to_str(info.kind).to_owned(),
                latency_frames,
                has_state,
                has_gui,
                parameter_count,
            });
        }

        for failure in report.failures {
            failures.push(format!("{}：{}", failure.path, failure.reason));
        }
    }

    plugins
        .sort_by(|left, right| (&left.name, &left.plugin_id).cmp(&(&right.name, &right.plugin_id)));
    failures.sort();

    PluginScanResultDto { plugins, failures }
}

/// 重置主总线实时综合响度（Integrated LUFS）与频谱保持状态。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn reset_loudness_meter(state: State<'_, DesktopState>) -> Result<(), String> {
    let session = state.session_arc();
    run_blocking(move || {
        lock_session(&session, |rt| {
            rt.reset_loudness_meter();
            Ok(())
        })
    })
    .await
}
