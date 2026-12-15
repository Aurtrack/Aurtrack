//! CLAP 插件原生 GUI 宿主窗口开关 Tauri + Specta 异步命令。

use std::sync::atomic::Ordering;

use aurtrack_core::NodeId;
use aurtrack_doc::DeviceSlot;
use tauri::{AppHandle, State};

use crate::commands::{lock_session, run_blocking};
use crate::plugin_gui::emit_gui_state_changed_with_revision;
use crate::snapshot::find_device_slot;
use crate::state::DesktopState;

/// 打开（或唤醒聚焦已打开的）指定 CLAP 设备槽的原生嵌入式 GUI 宿主窗口。
#[allow(clippy::needless_pass_by_value)] // Tauri 命令宏要求按值注入 `AppHandle` 与 `State<'_, T>`。
#[tauri::command]
#[specta::specta]
pub async fn open_plugin_gui(
    app: AppHandle,
    state: State<'_, DesktopState>,
    node_id: String,
) -> Result<(), String> {
    let slot_id = NodeId::new(node_id).map_err(|err| format!("设备槽 ID 非法：{err}"))?;
    let session = state.session_arc();
    let plugin_gui = state.plugin_gui().clone();
    let last_revision = state.last_revision_atomic();

    run_blocking(move || {
        // 先在极短持锁窗口内克隆 GUI 句柄与标题，释放会话锁后再切往 OS 主线程建窗，避免锁序倒置。
        let (handle, title, revision) = lock_session(&session, |rt| {
            let project = rt
                .project()
                .ok_or_else(|| "当前运行时会话尚未加载工程".to_owned())?;
            let Some(slot) = find_device_slot(project, &slot_id) else {
                return Err(format!("设备槽 `{slot_id}` 不存在"));
            };
            let DeviceSlot::ClapPlugin { name, .. } = slot else {
                return Err(format!(
                    "设备槽 `{slot_id}` 不是 CLAP 插件，无法打开原生界面"
                ));
            };
            let title = name.clone();
            let handle = rt.resolve_clap_gui(&slot_id).ok_or_else(|| {
                format!("CLAP 插件 `{title}` 尚未实例化或未处于活跃状态，无法打开原生界面")
            })?;
            let rev = rt.revision();
            last_revision.store(rev, Ordering::Release);
            Ok((handle, title, rev as f64))
        })?;

        plugin_gui.open_for_slot(&app, slot_id, title, handle)?;
        emit_gui_state_changed_with_revision(&app, revision);
        Ok(())
    })
    .await
}

/// 幂等关闭指定 CLAP 设备槽的原生嵌入式 GUI 宿主窗口（先销毁插件界面，再销毁 OS 父窗口）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn close_plugin_gui(
    app: AppHandle,
    state: State<'_, DesktopState>,
    node_id: String,
) -> Result<(), String> {
    let slot_id = NodeId::new(node_id).map_err(|err| format!("设备槽 ID 非法：{err}"))?;
    let session = state.session_arc();
    let plugin_gui = state.plugin_gui().clone();
    let last_revision = state.last_revision_atomic();

    run_blocking(move || {
        let mut closed = plugin_gui.close_for_slot(&app, &slot_id)?;
        let (handle_opt, revision) = lock_session(&session, |rt| {
            let rev = rt.revision();
            last_revision.store(rev, Ordering::Release);
            Ok((rt.resolve_clap_gui(&slot_id), rev as f64))
        })?;
        if !closed
            && let Some(handle) = handle_opt
            && handle.is_open()
        {
            handle.close();
            closed = true;
        }
        if closed {
            emit_gui_state_changed_with_revision(&app, revision);
        }
        Ok(())
    })
    .await
}
