//! Tauri + Specta 核心命令集合：桥接统一命令总线、桌面实时交互平面、波形瓦片与插件隔离扫描。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aurtrack_core::{AssetId, BusId, Gain, MidiPitch, NodeId, Pan, TrackId, Velocity};
use aurtrack_host::{
    ScannerConfig, default_plugin_directory, inspect_plugin_in_process, scan_directory_with_config,
};
use tauri::State;

use crate::dto::{
    AudioDeviceDto, DesktopBootstrapDto, DeviceParamDto, PluginScanResultDto, PluginSummaryDto,
    WaveformTileDto,
};
use crate::snapshot::{
    audio_device_to_dto, device_params_to_dto, plugin_kind_to_str, waveform_tile_to_dto,
};
use crate::state::DesktopState;

/// 拉取完整桌面前端引导快照（工程文档、修订号、撤销状态、音频输出状态与内置预设目录）。
#[allow(clippy::needless_pass_by_value)] // Tauri 命令宏要求注入 `State<'_, T>` 按值传递。
#[tauri::command]
#[specta::specta]
pub fn get_bootstrap(state: State<'_, DesktopState>) -> Result<DesktopBootstrapDto, String> {
    state.bootstrap_dto()
}

/// 经由统一命令总线执行文档或运行时命令，返回序列化后的标准 JSON 信封字符串。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn execute_command(
    state: State<'_, DesktopState>,
    cmd: String,
    args_json: String,
    dry_run: Option<bool>,
    gesture_id: Option<String>,
) -> Result<String, String> {
    state.execute_command_json(cmd, &args_json, dry_run, gesture_id)
}

/// 轨道混音推子/声像/静音/独奏实时预览（直接写入无锁实时队列，不写入撤销栈）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn preview_track_mixer(
    state: State<'_, DesktopState>,
    track_id: String,
    gain: f32,
    pan: f32,
    muted: bool,
    solo: bool,
) -> Result<(), String> {
    let tid = TrackId::new(track_id).map_err(|err| format!("轨道 ID 非法：{err}"))?;
    state.with_session(|session| {
        session
            .preview_track_mixer(&tid, Gain::new(gain), Pan::new(pan), muted, solo)
            .map_err(|err| err.to_string())
    })
}

/// 总线混音实时预览（支持 `"bus-master"` 与自定义总线，不写入撤销栈）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn preview_bus_mixer(
    state: State<'_, DesktopState>,
    bus_id: String,
    gain: f32,
    pan: f32,
    muted: bool,
    solo: bool,
) -> Result<(), String> {
    let bid = BusId::new(bus_id).map_err(|err| format!("总线 ID 非法：{err}"))?;
    state.with_session(|session| {
        session
            .preview_bus_mixer(&bid, Gain::new(gain), Pan::new(pan), muted, solo)
            .map_err(|err| err.to_string())
    })
}

/// 主总线混音推子/声像/静音实时预览。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn preview_master_mixer(
    state: State<'_, DesktopState>,
    gain: f32,
    pan: f32,
    muted: bool,
) -> Result<(), String> {
    state.with_session(|session| {
        session
            .preview_master_mixer(Gain::new(gain), Pan::new(pan), muted)
            .map_err(|err| err.to_string())
    })
}

/// 旋钮拖拽期间实时推送单个设备参数事件，避免高频重建音频会话。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn preview_device_param(
    state: State<'_, DesktopState>,
    node_id: String,
    param_id: u32,
    value: f64,
) -> Result<(), String> {
    let nid = NodeId::new(node_id).map_err(|err| format!("设备槽 ID 非法：{err}"))?;
    state.with_session(|session| {
        session
            .preview_device_param(&nid, param_id, value)
            .map_err(|err| err.to_string())
    })
}

/// 钢琴窗点按或电脑键盘弹奏即时试听音符（支持按下触发与松开释音）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn audition_note(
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
    state.with_session(|session| {
        session
            .audition_note(&tid, midi_pitch, Velocity::new(velocity), on)
            .map_err(|err| err.to_string())
    })
}

/// 查询指定设备槽（透明节点组或 CLAP 插件）的参数元数据与当前生效值。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn get_device_parameters(
    state: State<'_, DesktopState>,
    node_id: String,
) -> Result<Vec<DeviceParamDto>, String> {
    let nid = NodeId::new(node_id).map_err(|err| format!("设备槽 ID 非法：{err}"))?;
    state.with_session(|session| {
        let descriptors = session
            .device_parameters(&nid)
            .map_err(|err| err.to_string())?;
        let project = session
            .project()
            .ok_or_else(|| "当前尚未加载工程，无法读取设备参数".to_owned())?;
        Ok(device_params_to_dto(project, &nid, &descriptors))
    })
}

/// 按缩放层级与桶切片区间查询音频素材的立体声波形峰值瓦片。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn get_waveform_tile(
    state: State<'_, DesktopState>,
    asset_id: String,
    level_index: u32,
    start_bin: u32,
    count: u32,
) -> Result<WaveformTileDto, String> {
    let aid = AssetId::new(asset_id).map_err(|err| format!("媒体素材 ID 非法：{err}"))?;
    state.with_session(|session| {
        let tile = session
            .waveform_peaks(
                &aid,
                level_index as usize,
                start_bin as usize,
                count as usize,
            )
            .map_err(|err| err.to_string())?;
        Ok(waveform_tile_to_dto(&tile))
    })
}

/// 枚举本机可用的立体声音频输出设备列表。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn list_audio_devices(state: State<'_, DesktopState>) -> Result<Vec<AudioDeviceDto>, String> {
    state.with_session(|session| {
        let devices = session
            .list_audio_devices()
            .map_err(|err| err.to_string())?;
        Ok(devices.iter().map(audio_device_to_dto).collect())
    })
}

/// 切换或启用系统实时音频输出设备，`None` 表示使用系统默认输出设备。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub fn select_audio_device(
    state: State<'_, DesktopState>,
    device_name: Option<String>,
) -> Result<String, String> {
    state.with_session(|session| {
        let active = session
            .select_audio_device(device_name.as_deref())
            .map_err(|err| err.to_string())?;
        state.refresh_active_sample_rate(session);
        Ok(active)
    })
}

/// 在后台阻塞线程池中执行隔离 CLAP 插件扫描，绝不阻塞 UI 主线程与音频会话锁。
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
            let (latency_frames, has_state, parameter_count) =
                match inspect_plugin_in_process(Path::new(&info.path), &info.id) {
                    Ok(caps) => (
                        caps.latency.frames(),
                        caps.has_state,
                        caps.parameters.len() as u32,
                    ),
                    Err(_) => (0, false, 0),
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
