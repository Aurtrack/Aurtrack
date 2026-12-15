use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use clack_extensions::gui::{GuiConfiguration, GuiSize, PluginGui, Window};
use clack_extensions::timer::PluginTimer;
use raw_window_handle::WindowHandle;

use crate::clap_handlers::{HostShared, lock_unpoisoned};
use crate::error::HostError;
use crate::gui_host::{
    build_gui_info, destroy_plugin_gui, flush_inactive_params, negotiate_default_config,
    open_gui_on_main_thread, take_shutdown_closed_event, validate_scale,
};
use crate::main_thread::MainThreadHandle;

/// 插件原生 GUI 的尺寸、缩放语义与窗口 API 摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiInfo {
    pub width: u32,
    pub height: u32,
    pub can_resize: bool,
    pub uses_logical_size: bool,
    pub api_name: String,
}

/// 插件通过 `HostGui` 回调发往宿主的界面事件。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiEvent {
    ResizeRequested { width: u32, height: u32 },
    ShowRequested,
    HideRequested,
    Closed { was_destroyed: bool },
}

/// 插件回传的参数反馈事件类别。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamFeedbackKind {
    Value,
    GestureBegin,
    GestureEnd,
}

/// 插件在音频处理或停机刷新期间回传的参数变更事件。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamFeedbackEvent {
    pub param_id: u32,
    pub value: Option<f64>,
    pub kind: ParamFeedbackKind,
}

pub(crate) struct ClapGuiInner {
    main_thread: MainThreadHandle,
    has_gui: bool,
    feedback_consumer: Mutex<rtrb::Consumer<ParamFeedbackEvent>>,
    main_thread_feedback: Arc<Mutex<Vec<ParamFeedbackEvent>>>,
}

impl ClapGuiInner {
    pub(crate) fn is_shut_down(&self) -> bool {
        self.main_thread.is_shut_down()
    }
}

impl std::fmt::Debug for ClapGuiInner {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ClapGuiInner")
            .field("instance_id", &self.main_thread.instance_id())
            .field("has_gui", &self.has_gui)
            .field("is_open", &self.main_thread.is_gui_open())
            .field("is_shut_down", &self.main_thread.is_shut_down())
            .finish_non_exhaustive()
    }
}

/// 线程安全的 CLAP 插件原生 GUI 控制器与参数反馈接收句柄。
#[derive(Clone, Debug)]
pub struct ClapGuiHandle {
    inner: Arc<ClapGuiInner>,
}

impl ClapGuiHandle {
    pub(crate) fn new(
        main_thread: MainThreadHandle,
        has_gui: bool,
        feedback_consumer: rtrb::Consumer<ParamFeedbackEvent>,
    ) -> Self {
        Self {
            inner: Arc::new(ClapGuiInner {
                main_thread,
                has_gui,
                feedback_consumer: Mutex::new(feedback_consumer),
                main_thread_feedback: Arc::new(Mutex::new(Vec::new())),
            }),
        }
    }

    pub(crate) fn downgrade(&self) -> Weak<ClapGuiInner> {
        Arc::downgrade(&self.inner)
    }

    pub(crate) fn from_inner(inner: Arc<ClapGuiInner>) -> Self {
        Self { inner }
    }

    pub fn instance_id(&self) -> u64 {
        self.inner.main_thread.instance_id()
    }

    pub fn has_gui(&self) -> bool {
        self.inner.has_gui
    }

    pub fn is_open(&self) -> bool {
        self.inner.main_thread.is_gui_open()
    }

    /// 探测插件首选 GUI API 与当前可用尺寸信息，不会残留已创建的 GUI 资源。
    pub fn probe_gui(&self) -> Result<Option<GuiInfo>, HostError> {
        if self.inner.is_shut_down() {
            return Err(HostError::MainThreadClosed);
        }
        if !self.inner.has_gui {
            return Ok(None);
        }
        self.inner.main_thread.exec(|instance| {
            let handle = instance.plugin_handle();
            let plugin_gui = handle.get_extension::<PluginGui>()?;
            let config = negotiate_default_config(&plugin_gui, handle)?;
            let size = plugin_gui.get_size(&handle).unwrap_or(GuiSize {
                width: 0,
                height: 0,
            });
            Some(build_gui_info(
                size,
                plugin_gui.can_resize(&handle),
                config.api_type,
            ))
        })
    }

    /// 将插件原生 GUI 嵌入宿主提供的父窗口句柄并显示（必须在外部 OS 主线程调用）。
    ///
    /// 调用方必须保证 `parent` 对应的底层原生窗口在 [`Self::close`] 返回
    /// （或关联的 `ClapPluginProcessor` 完成析构）之前始终保持有效。
    pub fn open_embedded(
        &self,
        parent: WindowHandle<'_>,
        scale: f64,
    ) -> Result<GuiInfo, HostError> {
        validate_scale(scale)?;
        let clack_window = Window::from_window_handle(parent)
            .ok_or_else(|| HostError::Gui("当前平台窗口句柄不支持 CLAP 嵌入式 GUI".to_string()))?;
        let api_type = clack_window.api_type();
        if !api_type.supports_embedding() {
            return Err(HostError::Gui(format!(
                "GUI API `{}` 不支持嵌入式窗口",
                api_type.0.to_string_lossy()
            )));
        }

        let main_thread = self.inner.main_thread.clone();
        self.inner.main_thread.with_instance_inline(|instance| {
            let config = GuiConfiguration {
                api_type,
                is_floating: false,
            };
            open_gui_on_main_thread(instance, &main_thread, Some((config, clack_window)), scale)
        })?
    }

    /// 以无父窗口模式创建并显示插件 GUI（适用于无头测试或 Wayland 等非嵌入 API）。
    pub fn open_unparented(&self, scale: f64) -> Result<GuiInfo, HostError> {
        validate_scale(scale)?;
        let main_thread = self.inner.main_thread.clone();
        self.inner
            .main_thread
            .exec(move |instance| open_gui_on_main_thread(instance, &main_thread, None, scale))?
    }

    /// 协商并调整已打开插件 GUI 的尺寸，返回插件接受的 `(width, height)`。
    pub fn resize(&self, width: u32, height: u32) -> Result<(u32, u32), HostError> {
        if width == 0 || height == 0 {
            return Err(HostError::Gui("GUI 目标尺寸必须大于 0".to_string()));
        }
        let main_thread = self.inner.main_thread.clone();
        self.inner.main_thread.exec(move |instance| {
            if !main_thread.is_gui_open() {
                return Err(HostError::Gui("插件 GUI 尚未打开".to_string()));
            }
            let handle = instance.plugin_handle();
            let plugin_gui = handle
                .get_extension::<PluginGui>()
                .ok_or_else(|| HostError::Gui("该 CLAP 插件不支持 GUI 扩展".to_string()))?;
            if !plugin_gui.can_resize(&handle) {
                return Err(HostError::Gui("该插件 GUI 不支持调整尺寸".to_string()));
            }
            let requested = GuiSize { width, height };
            let target = plugin_gui
                .adjust_size(&handle, requested)
                .unwrap_or(requested);
            plugin_gui
                .set_size(&handle, target)
                .map_err(|error| HostError::Gui(format!("设置插件 GUI 尺寸失败：{error}")))?;
            Ok((target.width, target.height))
        })?
    }

    /// 幂等关闭并销毁当前已打开的插件 GUI 资源。
    pub fn close(&self) {
        if !self.inner.main_thread.is_gui_open() {
            self.inner.main_thread.clear_pending_shutdown_closed();
            return;
        }
        let main_thread = self.inner.main_thread.clone();
        let _ = self.inner.main_thread.exec(move |instance| {
            if main_thread.take_gui_open() {
                destroy_plugin_gui(instance);
            }
        });
        self.inner.main_thread.clear_pending_shutdown_closed();
    }

    /// 在主线程驱动插件挂起回调、到期定时器、停机参数刷新并取出待处理 [`GuiEvent`]。
    ///
    /// 若插件实例在 GUI 打开期间已被关闭或析构，首次调用将返回
    /// `[GuiEvent::Closed { was_destroyed: true }]`。
    pub fn pump(&self) -> Vec<GuiEvent> {
        if self.inner.is_shut_down() {
            return take_shutdown_closed_event(&self.inner.main_thread);
        }
        let main_thread = self.inner.main_thread.clone();
        let feedback_sink = Arc::clone(&self.inner.main_thread_feedback);
        let outcome = self.inner.main_thread.exec(move |instance| {
            if instance.access_shared_handler(HostShared::take_callback_requested) {
                instance.call_on_main_thread_callback();
            }
            let due_timers =
                instance.access_shared_handler(|shared| shared.take_due_timers(Instant::now()));
            if !due_timers.is_empty() {
                let handle = instance.plugin_handle();
                if let Some(plugin_timer) = handle.get_extension::<PluginTimer>() {
                    for timer_id in due_timers {
                        plugin_timer.on_timer(&handle, timer_id);
                    }
                }
            }
            // CLAP 规范规定 `params.flush` 仅在插件未激活时允许于主线程调用；
            // 激活态下参数变更由音频线程 `process()` 直接交换并清除 `flush_requested`。
            if !instance.is_active()
                && instance.access_shared_handler(HostShared::take_flush_requested)
            {
                flush_inactive_params(instance, &feedback_sink);
            }
            let events = instance.access_shared_handler(HostShared::drain_gui_events);
            for event in &events {
                if matches!(
                    event,
                    GuiEvent::Closed {
                        was_destroyed: true
                    }
                ) && main_thread.take_gui_open()
                {
                    let handle = instance.plugin_handle();
                    if let Some(plugin_gui) = handle.get_extension::<PluginGui>() {
                        plugin_gui.destroy(&handle);
                    }
                }
            }
            events
        });

        match outcome {
            Ok(mut events) => {
                if self.inner.main_thread.take_pending_shutdown_closed() {
                    events.push(GuiEvent::Closed {
                        was_destroyed: true,
                    });
                }
                events
            },
            Err(HostError::MainThreadClosed) => take_shutdown_closed_event(&self.inner.main_thread),
            Err(_) => Vec::new(),
        }
    }

    /// 排空无锁环形队列与停机主线程刷新缓冲中累积的全部参数反馈事件。
    pub fn drain_param_feedback(&self) -> Vec<ParamFeedbackEvent> {
        let mut drained = std::mem::take(&mut *lock_unpoisoned(&self.inner.main_thread_feedback));
        let mut consumer = lock_unpoisoned(&self.inner.feedback_consumer);
        while let Ok(event) = consumer.pop() {
            drained.push(event);
        }
        drained
    }
}
