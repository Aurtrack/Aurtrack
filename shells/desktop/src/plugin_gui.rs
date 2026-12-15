//! CLAP 插件原生嵌入式 GUI 宿主窗口管理与 Tauri OS 主线程派发器。
//!
//! 使用 Tauri 2 的裸原生 `Window`（无 WebView 子控件）与 `raw_window_handle::HasWindowHandle`，
//! 全程零 `unsafe`；所有关闭与退出路径均先销毁 CLAP 插件 GUI 再销毁底层 OS 父窗口。

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use aurtrack_core::NodeId;
use aurtrack_runtime::{ClapGuiHandle, ClapGuiRegistry, MainThreadDispatcher};
use tauri::{AppHandle, Manager, Window, WindowEvent};

pub(crate) use crate::plugin_gui_helpers::emit_gui_state_changed_with_revision;
use crate::plugin_gui_helpers::{
    FlagGuard, OpenPluginWindow, apply_gui_event, build_embedded_window, close_entry_window,
    drain_stale_entries, emit_gui_state_changed, focus_window, lock_map, physical_to_plugin_size,
    remove_if_instance, resolve_initial_size, run_on_main_sync, sanitize_label,
};

/// 基于 Tauri `AppHandle::run_on_main_thread` 的宿主 OS UI 主线程派发器。
#[derive(Clone)]
pub struct TauriMainThreadDispatcher {
    app: AppHandle,
    main_thread_id: ThreadId,
}

impl fmt::Debug for TauriMainThreadDispatcher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TauriMainThreadDispatcher")
            .field("main_thread_id", &self.main_thread_id)
            .finish_non_exhaustive()
    }
}

impl TauriMainThreadDispatcher {
    /// 使用 Tauri 应用句柄及其 OS UI 主线程 ID 构造派发器。
    pub fn new(app: AppHandle, main_thread_id: ThreadId) -> Self {
        Self {
            app,
            main_thread_id,
        }
    }
}

impl MainThreadDispatcher for TauriMainThreadDispatcher {
    fn is_main_thread(&self) -> bool {
        std::thread::current().id() == self.main_thread_id
    }

    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) {
        let _ = self.app.run_on_main_thread(task);
    }
}

#[derive(Debug, Default)]
struct PluginGuiInner {
    open_windows: Mutex<BTreeMap<NodeId, OpenPluginWindow>>,
    dispatcher: Option<Arc<dyn MainThreadDispatcher>>,
    pump_in_flight: Arc<AtomicBool>,
}

/// 线程安全的 CLAP 插件原生宿主窗口管理器。
#[derive(Clone, Default, Debug)]
pub struct PluginGuiManager {
    inner: Arc<PluginGuiInner>,
}

impl PluginGuiManager {
    /// 构造绑定了指定 OS 主线程派发器的窗口管理器，以便主线程同步调度直接内联执行。
    pub fn with_dispatcher(dispatcher: Arc<dyn MainThreadDispatcher>) -> Self {
        Self {
            inner: Arc::new(PluginGuiInner {
                open_windows: Mutex::new(BTreeMap::new()),
                dispatcher: Some(dispatcher),
                pump_in_flight: Arc::new(AtomicBool::new(false)),
            }),
        }
    }

    /// 返回指定设备槽位对应的 Tauri 裸原生窗口标签（仅含 `[A-Za-z0-9-_/:]`）。
    pub fn window_label(slot_id: &NodeId) -> String {
        format!("clap-gui-{}", sanitize_label(slot_id.as_str()))
    }

    /// 打开指定 CLAP 设备槽位的嵌入式原生 GUI 窗口；若同实例窗口已存在则直接唤醒聚焦。
    pub fn open_for_slot(
        &self,
        app: &AppHandle,
        slot_id: NodeId,
        title: String,
        handle: ClapGuiHandle,
    ) -> Result<(), String> {
        if let Some(existing_label) = self.live_open_label(&slot_id, handle.instance_id())
            && app.get_window(&existing_label).is_some()
        {
            let app_handle = app.clone();
            return run_on_main_sync(app, self.inner.dispatcher.as_ref(), move || {
                if let Some(win) = app_handle.get_window(&existing_label) {
                    focus_window(&win);
                }
                Ok(())
            });
        }
        if !handle.has_gui() {
            return Err("该 CLAP 插件未提供原生 GUI 界面".to_owned());
        }
        let probed = handle
            .probe_gui()
            .map_err(|err| format!("探测 CLAP 插件 GUI 能力失败：{err}"))?;
        let initial = resolve_initial_size(probed.as_ref());
        let label = Self::window_label(&slot_id);
        let manager = self.clone();
        let app_handle = app.clone();
        run_on_main_sync(app, self.inner.dispatcher.as_ref(), move || {
            manager.open_on_main_thread(&app_handle, slot_id, &label, &title, handle, initial)
        })
    }

    /// 关闭指定 CLAP 设备槽位的宿主窗口；返回 `true` 表示确实关闭了一个已追踪窗口。
    pub fn close_for_slot(&self, app: &AppHandle, slot_id: &NodeId) -> Result<bool, String> {
        let Some(entry) = lock_map(&self.inner.open_windows).remove(slot_id) else {
            return Ok(false);
        };
        let app_handle = app.clone();
        run_on_main_sync(app, self.inner.dispatcher.as_ref(), move || {
            close_entry_window(&app_handle, &entry);
            Ok(())
        })?;
        Ok(true)
    }

    /// 在存在活跃 CLAP 实例或已打开窗口时向主线程排入一次防重入 `pump()`；空闲时零开销返回。
    pub fn pump_active(&self, app: &AppHandle, registry: &ClapGuiRegistry) {
        if registry.active_slots().is_empty() && lock_map(&self.inner.open_windows).is_empty() {
            return;
        }
        if self
            .inner
            .pump_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let guard = FlagGuard::from_acquired(Arc::clone(&self.inner.pump_in_flight));
        let manager = self.clone();
        let app_handle = app.clone();
        let registry = registry.clone();
        let _ = app.run_on_main_thread(move || {
            let _guard = guard;
            manager.pump_on_main_thread(&app_handle, &registry);
        });
    }

    /// 幂等关闭全部已打开的 CLAP 插件宿主窗口（严格先关闭插件 GUI 再销毁 OS 窗口）。
    pub fn close_all(&self, app: &AppHandle) {
        let entries: Vec<OpenPluginWindow> = {
            let mut map = lock_map(&self.inner.open_windows);
            if map.is_empty() {
                return;
            }
            std::mem::take(&mut *map).into_values().collect()
        };
        let app_handle = app.clone();
        let _ = run_on_main_sync(app, self.inner.dispatcher.as_ref(), move || {
            for entry in &entries {
                close_entry_window(&app_handle, entry);
            }
            Ok(())
        });
    }

    fn open_on_main_thread(
        &self,
        app: &AppHandle,
        slot_id: NodeId,
        label: &str,
        title: &str,
        handle: ClapGuiHandle,
        initial: (u32, u32, bool, bool),
    ) -> Result<(), String> {
        if let Some(existing_label) = self.live_open_label(&slot_id, handle.instance_id())
            && let Some(win) = app.get_window(&existing_label)
        {
            focus_window(&win);
            return Ok(());
        }
        if let Some(stale) = lock_map(&self.inner.open_windows).remove(&slot_id) {
            close_entry_window(app, &stale);
        }
        if let Some(stale_window) = app.get_window(label) {
            let _ = stale_window.destroy();
        }

        let (window, info, resizing_from_plugin) =
            build_embedded_window(app, label, title, &handle, initial)?;
        self.attach_window_events(
            app,
            &window,
            slot_id.clone(),
            handle.clone(),
            info.uses_logical_size,
            Arc::clone(&resizing_from_plugin),
        );
        lock_map(&self.inner.open_windows).insert(
            slot_id,
            OpenPluginWindow {
                label: label.to_owned(),
                handle,
                uses_logical_size: info.uses_logical_size,
                resizing_from_plugin,
            },
        );
        Ok(())
    }

    fn attach_window_events(
        &self,
        app: &AppHandle,
        window: &Window,
        slot_id: NodeId,
        handle: ClapGuiHandle,
        uses_logical_size: bool,
        resizing_from_plugin: Arc<AtomicBool>,
    ) {
        let inner = Arc::clone(&self.inner);
        let app_handle = app.clone();
        let window_ref = window.clone();
        let instance_id = handle.instance_id();
        window.on_window_event(move |event| match event {
            WindowEvent::Resized(phys)
                if !resizing_from_plugin.load(Ordering::Acquire)
                    && phys.width > 0
                    && phys.height > 0 =>
            {
                let scale = window_ref.scale_factor().unwrap_or(1.0);
                let (w, h) = physical_to_plugin_size(*phys, uses_logical_size, scale);
                let _ = handle.resize(w, h);
            },
            WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => {
                // 必须在 OS 销毁原生父窗口之前同步销毁 CLAP 插件 GUI。
                handle.close();
                if remove_if_instance(&inner.open_windows, &slot_id, instance_id).is_some() {
                    emit_gui_state_changed(&app_handle);
                }
            },
            _ => {},
        });
    }

    fn pump_on_main_thread(&self, app: &AppHandle, registry: &ClapGuiRegistry) {
        // 在主线程读取最新活跃快照，避免与并发 `open_for_slot` 交错误删新窗口。
        let active = registry.active_slots();
        let mut changed = false;
        for (slot_id, handle) in &active {
            for event in handle.pump() {
                changed |= apply_gui_event(app, &self.inner.open_windows, slot_id, handle, event);
            }
        }
        for entry in &drain_stale_entries(&self.inner.open_windows, &active) {
            close_entry_window(app, entry);
            changed = true;
        }
        if changed {
            emit_gui_state_changed(app);
        }
    }

    fn live_open_label(&self, slot_id: &NodeId, instance_id: u64) -> Option<String> {
        lock_map(&self.inner.open_windows)
            .get(slot_id)
            .filter(|e| e.handle.instance_id() == instance_id && e.handle.is_open())
            .map(|e| e.label.clone())
    }
}
