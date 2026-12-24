//! 职责：
//! - 作为 Aurtrack v1 的 Tauri 2 桌面宿主后端，装配实时 `RuntimeSession` 与本机鉴权 IPC 服务
//! - 通过 `tauri-specta` 暴露全部桌面命令、原生文件对话框与 3 类强类型推送事件，自动导出前端 TypeScript 绑定
//! - 启动开箱可弹奏的透明多泛音钢琴默认工程，并由专用事件转发线程与低噪声 60Hz 遥测线程驱动前端实时更新
//! - 在应用退出时优雅关闭后台线程与 IPC 监听（清理 `session.json`），杜绝资源与句柄泄漏
//!
//! 禁止：
//! - 引入任何 `unsafe` 代码或生产路径 `unwrap()` / `expect()`
//! - 在桌面壳中复制 DSP 音频渲染、工程校验或撤销历史逻辑（统一复用 `aurtrack-runtime`）
//! - 在 UI 主线程执行 CLAP 隔离扫描或阻塞式系统文件对话框

#![forbid(unsafe_code)]

pub mod commands;
pub mod commands_nodes;
pub mod commands_plugin_gui;
pub mod commands_recording;
pub mod dialogs;
pub mod dto;
pub mod dto_nodes;
pub mod dto_recording;
mod events;
pub mod plugin_gui;
mod plugin_gui_helpers;
mod recovery;
pub mod snapshot;
pub mod snapshot_automation;
pub mod snapshot_nodes;
mod snapshot_presets;
pub mod state;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_automation;
#[cfg(test)]
mod tests_m7;
#[cfg(test)]
mod tests_m8;
#[cfg(test)]
mod tests_m9;
#[cfg(test)]
mod tests_nodes;
#[cfg(test)]
mod tests_plugin_gui;

use std::path::Path;
use std::sync::Arc;

use specta_typescript::{Typescript, semantic};
use tauri::Manager;
use tauri_specta::{Builder, ErrorHandlingMode, collect_commands, collect_events};

use crate::commands::{
    audition_note, discard_autosave, execute_command, get_bootstrap, get_device_parameters,
    get_waveform_tile, list_audio_devices, preview_bus_mixer, preview_device_param,
    preview_master_mixer, preview_track_mixer, recover_autosave, reset_loudness_meter,
    scan_plugins, select_audio_device,
};
use crate::commands_nodes::{
    get_group_graph, get_node_catalog, get_preset_directory, list_user_presets, load_ui_layout,
    save_ui_layout,
};
use crate::commands_plugin_gui::{close_plugin_gui, open_plugin_gui};
use crate::commands_recording::{
    get_recording_status, list_audio_input_devices, list_midi_inputs, select_audio_input_device,
    select_midi_input, set_armed_track,
};
use crate::dialogs::{
    pick_archive_path, pick_audio_file, pick_export_directory, pick_midi_file, pick_plugin_folder,
    pick_preset_path, pick_project_folder, pick_save_wav_path,
};
use crate::dto::{ProjectChangedEvent, TelemetryEvent, TransportChangedEvent};
use crate::events::{spawn_event_forwarder, spawn_telemetry_loop};
use crate::plugin_gui::TauriMainThreadDispatcher;
use crate::recovery::spawn_autosave_loop;
use crate::state::DesktopState;

/// 构造注册了全部桌面命令与推送事件的 `tauri-specta` 构建器（前后端契约单一真相源）。
pub fn specta_builder() -> Builder<tauri::Wry> {
    // 禁用 serde 双相位拆分、扁平化有限浮点并启用 Result 返回包装，与前端 `api.ts` 契约完全对齐。
    Builder::<tauri::Wry>::new()
        .disable_serde_phases()
        .error_handling(ErrorHandlingMode::Result)
        .semantic_types(semantic::Configuration::empty().enable_lossless_floats())
        .commands(collect_commands![
            get_bootstrap,
            execute_command,
            recover_autosave,
            discard_autosave,
            preview_track_mixer,
            preview_bus_mixer,
            preview_master_mixer,
            preview_device_param,
            audition_note,
            get_device_parameters,
            get_waveform_tile,
            get_node_catalog,
            get_group_graph,
            load_ui_layout,
            save_ui_layout,
            list_user_presets,
            get_preset_directory,
            list_audio_devices,
            select_audio_device,
            list_audio_input_devices,
            select_audio_input_device,
            list_midi_inputs,
            select_midi_input,
            set_armed_track,
            get_recording_status,
            reset_loudness_meter,
            scan_plugins,
            open_plugin_gui,
            close_plugin_gui,
            pick_project_folder,
            pick_audio_file,
            pick_midi_file,
            pick_save_wav_path,
            pick_archive_path,
            pick_preset_path,
            pick_plugin_folder,
            pick_export_directory,
        ])
        .events(collect_events![
            ProjectChangedEvent,
            TransportChangedEvent,
            TelemetryEvent,
        ])
}

/// 将强类型命令与事件契约导出为 TypeScript 绑定文件，供 Svelte 前端直接导入使用。
pub fn export_typescript_bindings(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|err| {
            format!(
                "创建 TypeScript 绑定目录 `{}` 失败：{err}",
                parent.display()
            )
        })?;
    }

    let exporter = Typescript::default().with_raw(
        "export type Result<T, E> = { status: \"ok\"; data: T } | { status: \"error\"; error: E };",
    );

    specta_builder()
        .export(exporter, path)
        .map_err(|err| format!("导出 TypeScript 绑定到 `{}` 失败：{err}", path.display()))
}

/// 启动 Aurtrack 桌面应用程序：挂载状态、事件桥接与 60Hz 遥测循环，并在退出时有序回收资源。
pub fn run() -> Result<(), String> {
    let builder = specta_builder();

    let app = tauri::Builder::default()
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            // 在 Tauri `setup` 钩子内绑定 OS UI 主线程派发器，确保 CLAP 插件与原生 GUI 严格同线程运行。
            let dispatcher = Arc::new(TauriMainThreadDispatcher::new(
                app.handle().clone(),
                std::thread::current().id(),
            ));
            let (desktop_state, event_rx) = DesktopState::new_desktop_with_dispatcher(dispatcher)
                .map_err(std::io::Error::other)?;
            app.manage(desktop_state);

            builder.mount_events(app);

            let state = app.state::<DesktopState>();
            let forwarder = spawn_event_forwarder(
                app.handle().clone(),
                event_rx,
                state.session_arc(),
                state.last_revision_atomic(),
                state.shutdown_flag(),
            )
            .map_err(std::io::Error::other)?;
            state.register_background_thread(forwarder);

            let telemetry = spawn_telemetry_loop(
                app.handle().clone(),
                state.session_arc(),
                state.active_sample_rate_atomic(),
                state.plugin_gui().clone(),
                state.clap_gui_registry(),
                state.shutdown_flag(),
            )
            .map_err(std::io::Error::other)?;
            state.register_background_thread(telemetry);

            if let Some(recovery_path) = state.recovery_path_owned() {
                let autosave = spawn_autosave_loop(
                    state.session_arc(),
                    recovery_path,
                    state.last_saved_revision_atomic(),
                    state.last_autosaved_revision_atomic(),
                    state.pending_recovery_arc(),
                    state.shutdown_flag(),
                )
                .map_err(std::io::Error::other)?;
                state.register_background_thread(autosave);
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .map_err(|err| format!("构建 Tauri 桌面应用失败：{err}"))?;

    app.run(|app_handle, event| match event {
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::CloseRequested { .. },
            ..
        } if label == "main" => {
            if let Some(state) = app_handle.try_state::<DesktopState>() {
                state.plugin_gui().close_all(app_handle);
            }
        },
        tauri::RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<DesktopState>() {
                state.plugin_gui().close_all(app_handle);
                state.clap_gui_registry().close_all();
                state.shutdown();
            }
        },
        _ => {},
    });

    Ok(())
}
