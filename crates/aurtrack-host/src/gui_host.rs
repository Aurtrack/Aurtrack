use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use clack_extensions::gui::{
    GuiApiType, GuiConfiguration, GuiSize, HostGuiImpl, PluginGui, Window,
};
use clack_extensions::params::PluginParams;
use clack_extensions::timer::{HostTimerImpl, TimerId};
use clack_host::events::io::EventBuffer as ClapEventBuffer;
use clack_host::host::HostError as ClackHostError;
use clack_host::prelude::*;

use crate::clap_handlers::{ClapHost, HostMainThread, HostShared, lock_unpoisoned};
use crate::error::HostError;
use crate::events::extract_param_feedback;
use crate::gui::{GuiEvent, GuiInfo, ParamFeedbackEvent};
use crate::main_thread::MainThreadHandle;

/// 单调递增定时器 ID 起始值（避开 `0` 与 CLAP `CLAP_INVALID_ID = u32::MAX`）。
const FIRST_TIMER_ID: u32 = 1;
const MIN_TIMER_PERIOD_MS: u32 = 1;
const INACTIVE_FLUSH_CAPACITY: usize = 64;

#[derive(Debug, Clone, Copy)]
struct TimerEntry {
    period: Duration,
    next_fire: Instant,
}

/// 单个插件实例的宿主定时器注册表，由 `ClapGuiHandle::pump()` 在主线程驱动到期回调。
#[derive(Debug)]
pub(crate) struct TimerRegistry {
    next_id: u32,
    entries: BTreeMap<TimerId, TimerEntry>,
}

impl TimerRegistry {
    pub(crate) const fn new() -> Self {
        Self {
            next_id: FIRST_TIMER_ID,
            entries: BTreeMap::new(),
        }
    }

    pub(crate) fn register(&mut self, period_ms: u32, now: Instant) -> Result<TimerId, ()> {
        let period = Duration::from_millis(u64::from(period_ms.max(MIN_TIMER_PERIOD_MS)));
        let id = self.allocate_id().ok_or(())?;
        self.entries.insert(
            id,
            TimerEntry {
                period,
                next_fire: now + period,
            },
        );
        Ok(id)
    }

    pub(crate) fn unregister(&mut self, id: TimerId) -> bool {
        self.entries.remove(&id).is_some()
    }

    pub(crate) fn take_due_timers(&mut self, now: Instant) -> Vec<TimerId> {
        let mut due = Vec::new();
        for (&id, entry) in &mut self.entries {
            if entry.next_fire <= now {
                due.push(id);
                // 按当前时刻重排下一次触发时间，避免宿主暂停或掉帧后产生补发风暴。
                entry.next_fire = now + entry.period;
            }
        }
        due
    }

    fn allocate_id(&mut self) -> Option<TimerId> {
        // 最多探测当前已注册条目数 + 1 次，即可在非满表情况下找到未占用 ID。
        let max_attempts = self.entries.len().saturating_add(1);
        for _ in 0..max_attempts {
            let candidate = self.next_id;
            self.next_id = if candidate >= u32::MAX - 1 {
                FIRST_TIMER_ID
            } else {
                candidate + 1
            };
            let timer_id = TimerId(candidate);
            if !self.entries.contains_key(&timer_id) {
                return Some(timer_id);
            }
        }
        None
    }
}

impl HostGuiImpl for HostShared {
    fn resize_hints_changed(&self) {}

    fn request_resize(&self, new_size: GuiSize) -> Result<(), ClackHostError> {
        if new_size.width == 0 || new_size.height == 0 {
            return Err(ClackHostError::Message("插件请求的 GUI 尺寸必须大于 0"));
        }
        self.push_gui_event(GuiEvent::ResizeRequested {
            width: new_size.width,
            height: new_size.height,
        });
        Ok(())
    }

    fn request_show(&self) -> Result<(), ClackHostError> {
        self.push_gui_event(GuiEvent::ShowRequested);
        Ok(())
    }

    fn request_hide(&self) -> Result<(), ClackHostError> {
        self.push_gui_event(GuiEvent::HideRequested);
        Ok(())
    }

    fn closed(&self, was_destroyed: bool) {
        self.push_gui_event(GuiEvent::Closed { was_destroyed });
    }
}

impl HostTimerImpl for HostMainThread<'_> {
    fn register_timer(&self, period_ms: u32) -> Result<TimerId, ClackHostError> {
        self.register_shared_timer(period_ms)
    }

    fn unregister_timer(&self, timer_id: TimerId) -> Result<(), ClackHostError> {
        self.unregister_shared_timer(timer_id)
    }
}

pub(crate) fn destroy_plugin_gui(instance: &mut PluginInstance<ClapHost>) {
    let handle = instance.plugin_handle();
    if let Some(plugin_gui) = handle.get_extension::<PluginGui>() {
        let _ = plugin_gui.hide(&handle);
        plugin_gui.destroy(&handle);
    }
}

pub(crate) fn validate_scale(scale: f64) -> Result<(), HostError> {
    if !scale.is_finite() || scale <= 0.0 {
        return Err(HostError::Gui("GUI 缩放比例必须为有限正数".to_string()));
    }
    Ok(())
}

pub(crate) fn build_gui_info(size: GuiSize, can_resize: bool, api_type: GuiApiType<'_>) -> GuiInfo {
    GuiInfo {
        width: size.width,
        height: size.height,
        can_resize,
        uses_logical_size: api_type.uses_logical_size(),
        api_name: api_type.0.to_string_lossy().into_owned(),
    }
}

pub(crate) fn negotiate_default_config<'a>(
    plugin_gui: &'a PluginGui,
    handle: PluginMainThreadHandle<'_>,
) -> Option<GuiConfiguration<'a>> {
    if let Some(preferred) = plugin_gui.get_preferred_api(&handle)
        && plugin_gui.is_api_supported(&handle, preferred)
    {
        return Some(preferred);
    }
    let default_api = GuiApiType::default_for_current_platform()?;
    for is_floating in [false, true] {
        let candidate = GuiConfiguration {
            api_type: default_api,
            is_floating,
        };
        if plugin_gui.is_api_supported(&handle, candidate) {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn open_gui_on_main_thread(
    instance: &mut PluginInstance<ClapHost>,
    main_thread: &MainThreadHandle,
    embedded: Option<(GuiConfiguration<'_>, Window<'_, '_>)>,
    scale: f64,
) -> Result<GuiInfo, HostError> {
    if main_thread.is_gui_open() {
        return Err(HostError::Gui("插件 GUI 窗口已处于打开状态".to_string()));
    }
    let handle = instance.plugin_handle();
    let plugin_gui = handle
        .get_extension::<PluginGui>()
        .ok_or_else(|| HostError::Gui("该 CLAP 插件不支持 GUI 扩展".to_string()))?;

    let (config, parent_window) = if let Some((config, window)) = embedded {
        if !plugin_gui.is_api_supported(&handle, config) {
            return Err(HostError::Gui(format!(
                "插件不支持 `{}` 嵌入式 GUI API",
                config.api_type.0.to_string_lossy()
            )));
        }
        (config, Some(window))
    } else {
        let config = negotiate_default_config(&plugin_gui, handle)
            .ok_or_else(|| HostError::Gui("插件未提供当前平台支持的 GUI API".to_string()))?;
        (config, None)
    };

    plugin_gui
        .create(&handle, config)
        .map_err(|error| HostError::Gui(format!("创建插件 GUI 失败：{error}")))?;

    match setup_and_show_gui(&plugin_gui, handle, config.api_type, parent_window, scale) {
        Ok(info) => {
            main_thread.set_gui_open(true);
            main_thread.clear_pending_shutdown_closed();
            Ok(info)
        },
        Err(error) => {
            plugin_gui.destroy(&handle);
            Err(error)
        },
    }
}

fn setup_and_show_gui(
    plugin_gui: &PluginGui,
    handle: PluginMainThreadHandle<'_>,
    api_type: GuiApiType<'_>,
    parent_window: Option<Window<'_, '_>>,
    scale: f64,
) -> Result<GuiInfo, HostError> {
    if !api_type.uses_logical_size() {
        // CLAP 规范允许插件自行读取系统 DPI 并忽略 `set_scale`，因此不将此错误视为致命失败。
        let _ = plugin_gui.set_scale(&handle, scale);
    }
    let size = plugin_gui.get_size(&handle).unwrap_or(GuiSize {
        width: 0,
        height: 0,
    });
    let can_resize = plugin_gui.can_resize(&handle);

    if let Some(window) = parent_window {
        // SAFETY: `window` 来自宿主 UI 层在主线程传入的 `raw_window_handle::WindowHandle<'_>`；
        // 调用方依据 `open_embedded` 契约保证底层原生窗口在 `ClapGuiHandle::close()` 返回
        // 或 `ClapPluginProcessor` 析构（触发 `plugin_gui.destroy()`）之前始终保持有效。
        unsafe { plugin_gui.set_parent(&handle, window) }
            .map_err(|error| HostError::Gui(format!("绑定插件 GUI 父窗口失败：{error}")))?;
    }

    plugin_gui
        .show(&handle)
        .map_err(|error| HostError::Gui(format!("显示插件 GUI 失败：{error}")))?;
    Ok(build_gui_info(size, can_resize, api_type))
}

pub(crate) fn flush_inactive_params(
    instance: &mut PluginInstance<ClapHost>,
    feedback_sink: &Mutex<Vec<ParamFeedbackEvent>>,
) {
    let Some(params) = instance.plugin_handle().get_extension::<PluginParams>() else {
        return;
    };
    let Some(mut inactive) = instance.inactive_plugin_handle() else {
        return;
    };
    let mut output_buffer = ClapEventBuffer::with_capacity(INACTIVE_FLUSH_CAPACITY);
    let mut output_events = OutputEvents::from_buffer(&mut output_buffer);
    params.flush(&mut inactive, &InputEvents::empty(), &mut output_events);
    if !output_buffer.is_empty() {
        let mut sink = lock_unpoisoned(feedback_sink);
        for event in &output_buffer {
            if let Some(feedback) = extract_param_feedback(event) {
                sink.push(feedback);
            }
        }
    }
}

pub(crate) fn take_shutdown_closed_event(main_thread: &MainThreadHandle) -> Vec<GuiEvent> {
    if main_thread.take_pending_shutdown_closed() {
        vec![GuiEvent::Closed {
            was_destroyed: true,
        }]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_registry_registers_fires_due_and_unregisters() {
        let mut registry = TimerRegistry::new();
        let t0 = Instant::now();
        let Ok(id_a) = registry.register(20, t0) else {
            panic!("注册定时器 A 失败");
        };
        let Ok(id_b) = registry.register(0, t0) else {
            panic!("注册定时器 B 失败");
        };
        assert_eq!(id_a, TimerId(1));
        assert_eq!(id_b, TimerId(2));

        assert_eq!(registry.take_due_timers(t0), Vec::<TimerId>::new());
        // `period_ms = 0` 被钳制为 1 ms。
        assert_eq!(
            registry.take_due_timers(t0 + Duration::from_millis(1)),
            vec![id_b]
        );
        assert_eq!(
            registry.take_due_timers(t0 + Duration::from_millis(20)),
            vec![id_a, id_b]
        );
        // 同一时刻重复轮询不会重复触发。
        assert_eq!(
            registry.take_due_timers(t0 + Duration::from_millis(20)),
            Vec::<TimerId>::new()
        );

        assert!(registry.unregister(id_a));
        assert!(!registry.unregister(id_a));
        assert_eq!(
            registry.take_due_timers(t0 + Duration::from_millis(50)),
            vec![id_b]
        );
    }
}
