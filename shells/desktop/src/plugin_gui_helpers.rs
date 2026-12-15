//! CLAP 插件原生 GUI 宿主窗口的建窗、事件分发、尺寸换算、标签清洗、防重入守卫与状态广播辅助。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};

use aurtrack_core::NodeId;
use aurtrack_runtime::{ClapGuiHandle, GuiEvent, GuiInfo, MainThreadDispatcher};
use raw_window_handle::HasWindowHandle;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalSize, Size, Window};
use tauri_specta::Event;

use crate::dto::ProjectChangedEvent;
use crate::state::DesktopState;

/// 插件原生 GUI 打开/关闭状态变化时发往前端的 `ProjectChangedEvent.reason`。
pub(crate) const PLUGIN_GUI_EVENT_REASON: &str = "plugin_gui";

const DEFAULT_GUI_WIDTH: u32 = 640;
const DEFAULT_GUI_HEIGHT: u32 = 480;

#[derive(Debug)]
pub(crate) struct OpenPluginWindow {
    pub(crate) label: String,
    pub(crate) handle: ClapGuiHandle,
    pub(crate) uses_logical_size: bool,
    pub(crate) resizing_from_plugin: Arc<AtomicBool>,
}

/// 在作用域退出（含提前返回、panic 或任务未执行即被丢弃）时将原子标志复位为 `false` 的 RAII 守卫。
pub(crate) struct FlagGuard(Arc<AtomicBool>);

impl FlagGuard {
    pub(crate) fn acquire(flag: Arc<AtomicBool>) -> Self {
        flag.store(true, Ordering::Release);
        Self(flag)
    }

    pub(crate) const fn from_acquired(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }
}

impl Drop for FlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// 在 OS UI 主线程同步执行闭包并返回结果（若当前已在主线程则直接内联执行以避免死锁）。
pub(crate) fn run_on_main_sync<T: Send + 'static>(
    app: &AppHandle,
    dispatcher: Option<&Arc<dyn MainThreadDispatcher>>,
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if dispatcher.is_some_and(|d| d.is_main_thread()) {
        return task();
    }
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(task());
    })
    .map_err(|err| format!("向桌面主线程派发 CLAP GUI 任务失败：{err}"))?;
    rx.recv()
        .map_err(|_| "桌面主线程已关闭，无法完成 CLAP GUI 操作".to_owned())?
}

/// 在主线程创建无 WebView 的 Tauri 裸原生窗口并嵌入 CLAP 插件 GUI；失败时立即销毁临时窗口。
pub(crate) fn build_embedded_window(
    app: &AppHandle,
    label: &str,
    title: &str,
    handle: &ClapGuiHandle,
    (init_w, init_h, init_resizable, init_logical): (u32, u32, bool, bool),
) -> Result<(Window, GuiInfo, Arc<AtomicBool>), String> {
    let (w_logical, h_logical) = initial_logical_size(app, init_w, init_h, init_logical);
    let window = Window::builder(app, label)
        .title(title)
        .inner_size(w_logical, h_logical)
        .resizable(init_resizable)
        .visible(true)
        .build()
        .map_err(|err| format!("创建 CLAP 插件宿主窗口失败：{err}"))?;

    let scale = sanitize_scale(window.scale_factor().unwrap_or(1.0));
    let info = match window.window_handle() {
        Ok(raw) => handle.open_embedded(raw, scale).map_err(|e| e.to_string()),
        Err(err) => Err(format!("获取宿主窗口原生句柄失败：{err}")),
    };
    let info = match info {
        Ok(info) => info,
        Err(err) => {
            let _ = window.destroy();
            return Err(err);
        },
    };

    let resizing_from_plugin = Arc::new(AtomicBool::new(false));
    if info.width > 0 && info.height > 0 {
        let _guard = FlagGuard::acquire(Arc::clone(&resizing_from_plugin));
        apply_window_size(&window, info.width, info.height, info.uses_logical_size);
    }
    let _ = window.set_resizable(info.can_resize);
    Ok((window, info, resizing_from_plugin))
}

/// 处理单条来自插件 `HostGui` 回调的 [`GuiEvent`]；返回 `true` 表示 `gui_open` 状态发生变更。
pub(crate) fn apply_gui_event(
    app: &AppHandle,
    windows: &Mutex<BTreeMap<NodeId, OpenPluginWindow>>,
    slot_id: &NodeId,
    handle: &ClapGuiHandle,
    event: GuiEvent,
) -> bool {
    let instance_id = handle.instance_id();
    match event {
        GuiEvent::ResizeRequested { width, height } if width > 0 && height > 0 => {
            let target = lock_map(windows)
                .get(slot_id)
                .filter(|e| e.handle.instance_id() == instance_id)
                .map(|e| {
                    (
                        e.label.clone(),
                        e.uses_logical_size,
                        Arc::clone(&e.resizing_from_plugin),
                    )
                });
            if let Some((label, logical, flag)) = target
                && let Some(win) = app.get_window(&label)
            {
                let _guard = FlagGuard::acquire(flag);
                apply_window_size(&win, width, height, logical);
            }
            false
        },
        GuiEvent::ShowRequested => {
            if let Some(win) = window_for_instance(app, windows, slot_id, instance_id) {
                let _ = win.unminimize();
                let _ = win.show();
            }
            false
        },
        GuiEvent::HideRequested => {
            if let Some(win) = window_for_instance(app, windows, slot_id, instance_id) {
                let _ = win.hide();
            }
            false
        },
        GuiEvent::Closed { .. } => {
            handle.close();
            if let Some(entry) = remove_if_instance(windows, slot_id, instance_id) {
                if let Some(win) = app.get_window(&entry.label) {
                    let _ = win.destroy();
                }
                true
            } else {
                false
            }
        },
        _ => false,
    }
}

pub(crate) fn lock_map(
    windows: &Mutex<BTreeMap<NodeId, OpenPluginWindow>>,
) -> MutexGuard<'_, BTreeMap<NodeId, OpenPluginWindow>> {
    windows.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn remove_if_instance(
    windows: &Mutex<BTreeMap<NodeId, OpenPluginWindow>>,
    slot_id: &NodeId,
    instance_id: u64,
) -> Option<OpenPluginWindow> {
    let mut map = lock_map(windows);
    let matches = map
        .get(slot_id)
        .is_some_and(|e| e.handle.instance_id() == instance_id);
    matches.then(|| map.remove(slot_id)).flatten()
}

pub(crate) fn drain_stale_entries(
    windows: &Mutex<BTreeMap<NodeId, OpenPluginWindow>>,
    active: &[(NodeId, ClapGuiHandle)],
) -> Vec<OpenPluginWindow> {
    let mut map = lock_map(windows);
    let stale_ids: Vec<NodeId> = map
        .iter()
        .filter(|(id, e)| {
            !active
                .iter()
                .any(|(aid, h)| aid == *id && h.instance_id() == e.handle.instance_id())
        })
        .map(|(id, _)| id.clone())
        .collect();
    stale_ids
        .into_iter()
        .filter_map(|id| map.remove(&id))
        .collect()
}

fn window_for_instance(
    app: &AppHandle,
    windows: &Mutex<BTreeMap<NodeId, OpenPluginWindow>>,
    slot_id: &NodeId,
    instance_id: u64,
) -> Option<Window> {
    let label = lock_map(windows)
        .get(slot_id)
        .filter(|e| e.handle.instance_id() == instance_id)
        .map(|e| e.label.clone())?;
    app.get_window(&label)
}

/// 读取当前工程修订号（仅使用无阻塞 `try_lock`）并向前端广播插件 GUI 状态变更事件。
pub(crate) fn emit_gui_state_changed(app: &AppHandle) {
    let revision = app
        .try_state::<DesktopState>()
        .map_or(0.0, |state| state.current_revision());
    emit_gui_state_changed_with_revision(app, revision);
}

/// 使用已知工程修订号向前端广播插件 GUI 状态变更事件。
pub(crate) fn emit_gui_state_changed_with_revision(app: &AppHandle, revision: f64) {
    let payload = ProjectChangedEvent {
        revision,
        reason: PLUGIN_GUI_EVENT_REASON.to_owned(),
    };
    let _ = payload.emit(app);
}

/// 严格先调用 `ClapGuiHandle::close()` 销毁插件 GUI，再销毁底层 OS 宿主父窗口。
pub(crate) fn close_entry_window(app: &AppHandle, entry: &OpenPluginWindow) {
    entry.handle.close();
    if let Some(win) = app.get_window(&entry.label) {
        let _ = win.destroy();
    }
}

pub(crate) fn focus_window(window: &Window) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

fn apply_window_size(window: &Window, width: u32, height: u32, uses_logical_size: bool) {
    let size: Size = if uses_logical_size {
        LogicalSize::new(f64::from(width), f64::from(height)).into()
    } else {
        PhysicalSize::new(width, height).into()
    };
    let _ = window.set_size(size);
}

fn initial_logical_size(
    app: &AppHandle,
    width: u32,
    height: u32,
    uses_logical_size: bool,
) -> (f64, f64) {
    if uses_logical_size {
        return (f64::from(width), f64::from(height));
    }
    let scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map_or(1.0, |monitor| sanitize_scale(monitor.scale_factor()));
    (
        (f64::from(width) / scale).max(1.0),
        (f64::from(height) / scale).max(1.0),
    )
}

pub(crate) fn resolve_initial_size(info: Option<&GuiInfo>) -> (u32, u32, bool, bool) {
    match info {
        Some(info) if info.width > 0 && info.height > 0 => (
            info.width,
            info.height,
            info.can_resize,
            info.uses_logical_size,
        ),
        _ => (DEFAULT_GUI_WIDTH, DEFAULT_GUI_HEIGHT, true, false),
    }
}

pub(crate) fn physical_to_plugin_size(
    size: PhysicalSize<u32>,
    uses_logical_size: bool,
    scale: f64,
) -> (u32, u32) {
    if !uses_logical_size {
        return (size.width, size.height);
    }
    let factor = sanitize_scale(scale);
    let width = (f64::from(size.width) / factor).round().max(1.0) as u32;
    let height = (f64::from(size.height) / factor).round().max(1.0) as u32;
    (width, height)
}

fn sanitize_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// 将节点 ID 清洗为合法 Tauri 窗口标签片段（仅允许 `[A-Za-z0-9-_/:]`），遇替换时附加 FNV-1a 哈希防碰撞。
pub(crate) fn sanitize_label(raw: &str) -> String {
    let is_valid =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'/' | b':');
    if !raw.is_empty() && raw.bytes().all(is_valid) {
        return raw.to_owned();
    }
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        cleaned.push(if ch.is_ascii() && is_valid(ch as u8) {
            ch
        } else {
            '_'
        });
    }
    if cleaned.is_empty() {
        cleaned.push_str("slot");
    }
    let mut hash: u32 = 0x811c_9dc5;
    for byte in raw.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{cleaned}-{hash:08x}")
}
