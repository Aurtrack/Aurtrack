use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use aurtrack_core::{Latency, ParameterDescriptor, ParameterUnit};
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfoBuffer, AudioPortRescanFlags, HostAudioPorts, HostAudioPortsImpl,
    PluginAudioPorts,
};
use clack_extensions::gui::{HostGui, PluginGui};
use clack_extensions::latency::{HostLatency, HostLatencyImpl, PluginLatency};
use clack_extensions::note_ports::{
    HostNotePorts, HostNotePortsImpl, NoteDialect, NoteDialects, NotePortInfoBuffer,
    NotePortRescanFlags, PluginNotePorts,
};
use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamInfoBuffer,
    ParamInfoFlags, ParamRescanFlags, PluginParams,
};
use clack_extensions::state::{HostState, HostStateImpl, PluginState};
use clack_extensions::timer::{HostTimer, TimerId};
use clack_host::host::HostError as ClackHostError;
use clack_host::prelude::*;

use crate::descriptor::{AudioPortSummary, NotePortSummary, PluginCapabilities};
use crate::error::HostError;
use crate::gui::GuiEvent;
use crate::gui_host::TimerRegistry;

pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct HostShared {
    restart_requested: AtomicBool,
    process_requested: AtomicBool,
    callback_requested: AtomicBool,
    flush_requested: AtomicBool,
    params_rescan_requested: AtomicBool,
    latency_changed: AtomicBool,
    state_dirty: AtomicBool,
    gui_events: Mutex<Vec<GuiEvent>>,
    timers: Mutex<TimerRegistry>,
}

impl HostShared {
    pub(crate) fn new() -> Self {
        Self {
            restart_requested: AtomicBool::new(false),
            process_requested: AtomicBool::new(false),
            callback_requested: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            params_rescan_requested: AtomicBool::new(false),
            latency_changed: AtomicBool::new(false),
            state_dirty: AtomicBool::new(false),
            gui_events: Mutex::new(Vec::new()),
            timers: Mutex::new(TimerRegistry::new()),
        }
    }

    pub(crate) fn take_restart_requested(&self) -> bool {
        self.restart_requested.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn take_callback_requested(&self) -> bool {
        self.callback_requested.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn take_flush_requested(&self) -> bool {
        self.flush_requested.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn clear_flush_requested_if_set(&self) {
        if self.flush_requested.load(Ordering::Acquire) {
            self.flush_requested.store(false, Ordering::Release);
        }
    }

    pub(crate) fn push_gui_event(&self, event: GuiEvent) {
        lock_unpoisoned(&self.gui_events).push(event);
    }

    pub(crate) fn drain_gui_events(&self) -> Vec<GuiEvent> {
        std::mem::take(&mut *lock_unpoisoned(&self.gui_events))
    }

    pub(crate) fn take_due_timers(&self, now: Instant) -> Vec<TimerId> {
        lock_unpoisoned(&self.timers).take_due_timers(now)
    }
}

impl SharedHandler<'_> for HostShared {
    fn request_restart(&self) {
        self.restart_requested.store(true, Ordering::Release);
    }

    fn request_process(&self) {
        self.process_requested.store(true, Ordering::Release);
    }

    fn request_callback(&self) {
        self.callback_requested.store(true, Ordering::Release);
    }
}

impl HostParamsImplShared for HostShared {
    fn request_flush(&self) {
        self.flush_requested.store(true, Ordering::Release);
    }
}

pub(crate) struct HostMainThread<'a> {
    shared: &'a HostShared,
}

impl<'a> HostMainThread<'a> {
    pub(crate) fn new(shared: &'a HostShared) -> Self {
        Self { shared }
    }

    pub(crate) fn register_shared_timer(&self, period_ms: u32) -> Result<TimerId, ClackHostError> {
        lock_unpoisoned(&self.shared.timers)
            .register(period_ms, Instant::now())
            .map_err(|()| ClackHostError::Message("CLAP 定时器 ID 空间已耗尽"))
    }

    pub(crate) fn unregister_shared_timer(&self, timer_id: TimerId) -> Result<(), ClackHostError> {
        if lock_unpoisoned(&self.shared.timers).unregister(timer_id) {
            Ok(())
        } else {
            Err(ClackHostError::Message("未找到指定的 CLAP 定时器"))
        }
    }
}

impl<'a> MainThreadHandler<'a> for HostMainThread<'a> {}

impl HostParamsImplMainThread for HostMainThread<'_> {
    fn rescan(&self, _flags: ParamRescanFlags) {
        self.shared
            .params_rescan_requested
            .store(true, Ordering::Release);
    }

    fn clear(&self, _param_id: ClapId, _flags: ParamClearFlags) {}
}

impl HostStateImpl for HostMainThread<'_> {
    fn mark_dirty(&self) {
        self.shared.state_dirty.store(true, Ordering::Release);
    }
}

impl HostLatencyImpl for HostMainThread<'_> {
    fn changed(&self) {
        self.shared.latency_changed.store(true, Ordering::Release);
    }
}

impl HostAudioPortsImpl for HostMainThread<'_> {
    fn is_rescan_flag_supported(&self, _flag: AudioPortRescanFlags) -> bool {
        false
    }

    fn rescan(&self, _flags: AudioPortRescanFlags) {}
}

impl HostNotePortsImpl for HostMainThread<'_> {
    fn supported_dialects(&self) -> NoteDialects {
        NoteDialects::CLAP
    }

    fn rescan(&self, _flags: NotePortRescanFlags) {}
}

pub(crate) struct HostAudioProcessor;

impl AudioProcessorHandler<'_> for HostAudioProcessor {}

pub(crate) struct ClapHost;

impl HostHandlers for ClapHost {
    type Shared<'a> = HostShared;
    type MainThread<'a> = HostMainThread<'a>;
    type AudioProcessor<'a> = HostAudioProcessor;

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder
            .register::<HostParams>()
            .register::<HostState>()
            .register::<HostLatency>()
            .register::<HostAudioPorts>()
            .register::<HostNotePorts>()
            .register::<HostGui>()
            .register::<HostTimer>();
    }
}

pub(crate) fn aurtrack_host_info() -> Result<HostInfo, HostError> {
    HostInfo::new(
        "Aurtrack",
        "Aurtrack contributors",
        "https://github.com/Aurtrack/Aurtrack",
        env!("CARGO_PKG_VERSION"),
    )
    .map_err(|error| HostError::Load(format!("构造 CLAP 宿主信息失败：{error}")))
}

/// 集中封装加载外部 CLAP 动态库的 `unsafe` 边界。
pub(crate) fn load_clap_entry(path: &Path) -> Result<PluginEntry, HostError> {
    // SAFETY: 加载外部 `.clap` 动态库会执行库初始化代码（`clap_entry.init`）。
    // 发现阶段由独立子进程 `aurtrack-plugin-scanner` 隔离调用以防崩溃拖垮宿主；
    // 实例化阶段仅加载用户显式选择或测试夹具提供的受信任插件路径，且严格遵守 CLAP ABI 契约。
    unsafe { PluginEntry::load(path) }.map_err(|error| {
        HostError::Load(format!(
            "无法加载 CLAP 动态库 `{}`：{error}",
            path.display()
        ))
    })
}

pub(crate) fn instantiate_plugin(
    path: &Path,
    plugin_id: &str,
) -> Result<PluginInstance<ClapHost>, HostError> {
    let id =
        CString::new(plugin_id).map_err(|_| HostError::InvalidPluginId(plugin_id.to_string()))?;
    let entry = load_clap_entry(path)?;
    let host_info = aurtrack_host_info()?;
    PluginInstance::<ClapHost>::new(
        |()| HostShared::new(),
        |shared| HostMainThread::new(shared),
        &entry,
        id.as_c_str(),
        &host_info,
    )
    .map_err(|error| HostError::Load(format!("实例化插件 `{plugin_id}` 失败：{error}")))
}

pub(crate) fn query_parameters(handle: PluginMainThreadHandle<'_>) -> Vec<ParameterDescriptor> {
    let Some(params) = handle.get_extension::<PluginParams>() else {
        return Vec::new();
    };
    let count = params.count(&handle);
    let mut descriptors = Vec::with_capacity(count as usize);
    let mut used_keys = HashSet::with_capacity(count as usize);

    for index in 0..count {
        let mut buffer = ParamInfoBuffer::new();
        let Some(info) = params.get_info(&handle, index, &mut buffer) else {
            continue;
        };
        let id = info.id.get();
        let name = String::from_utf8_lossy(info.name).into_owned();
        let module = String::from_utf8_lossy(info.module).into_owned();
        let base_key = build_param_key(&module, &name, id);
        let key = if used_keys.insert(base_key.clone()) {
            base_key
        } else {
            let disambiguated = format!("{base_key}_{id}");
            used_keys.insert(disambiguated.clone());
            disambiguated
        };
        let unit = infer_param_unit(info.flags, info.min_value, info.max_value);
        descriptors.push(ParameterDescriptor::new(
            id,
            key,
            name,
            info.min_value,
            info.max_value,
            info.default_value,
            unit,
        ));
    }
    descriptors
}

fn build_param_key(module: &str, name: &str, id: u32) -> String {
    let combined = if module.trim().is_empty() {
        name.to_string()
    } else {
        format!("{module}.{name}")
    };
    let mut slug = String::with_capacity(combined.len());
    let mut last_sep = true;
    for ch in combined.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_sep = false;
        } else if ch == '/' || ch == '.' {
            if !last_sep && !slug.ends_with('.') {
                slug.push('.');
                last_sep = true;
            }
        } else if !last_sep {
            slug.push('_');
            last_sep = true;
        }
    }
    let trimmed = slug.trim_matches(|ch| ch == '_' || ch == '.');
    if trimmed.is_empty() {
        format!("param_{id}")
    } else {
        trimmed.to_string()
    }
}

fn infer_param_unit(flags: ParamInfoFlags, min: f64, max: f64) -> ParameterUnit {
    if flags.contains(ParamInfoFlags::IS_STEPPED) {
        if (min - 0.0).abs() < f64::EPSILON && (max - 1.0).abs() < f64::EPSILON {
            ParameterUnit::Boolean
        } else {
            ParameterUnit::Integer
        }
    } else {
        ParameterUnit::Generic
    }
}

pub(crate) fn query_audio_ports(
    handle: PluginMainThreadHandle<'_>,
) -> (Vec<AudioPortSummary>, Vec<AudioPortSummary>) {
    let Some(ports) = handle.get_extension::<PluginAudioPorts>() else {
        return (Vec::new(), Vec::new());
    };
    let inputs = collect_audio_ports(&ports, handle, true);
    let outputs = collect_audio_ports(&ports, handle, false);
    (inputs, outputs)
}

fn collect_audio_ports(
    ports: &PluginAudioPorts,
    handle: PluginMainThreadHandle<'_>,
    is_input: bool,
) -> Vec<AudioPortSummary> {
    let count = ports.count(&handle, is_input);
    let mut result = Vec::with_capacity(count as usize);
    for index in 0..count {
        let mut buffer = AudioPortInfoBuffer::new();
        let Some(info) = ports.get(&handle, index, is_input, &mut buffer) else {
            continue;
        };
        result.push(AudioPortSummary::new(
            info.id.get(),
            String::from_utf8_lossy(info.name).into_owned(),
            info.channel_count,
            info.flags.contains(AudioPortFlags::IS_MAIN),
        ));
    }
    result
}

pub(crate) fn query_note_ports(
    handle: PluginMainThreadHandle<'_>,
) -> (Vec<NotePortSummary>, Vec<NotePortSummary>) {
    let Some(ports) = handle.get_extension::<PluginNotePorts>() else {
        return (Vec::new(), Vec::new());
    };
    let inputs = collect_note_ports(&ports, handle, true);
    let outputs = collect_note_ports(&ports, handle, false);
    (inputs, outputs)
}

fn collect_note_ports(
    ports: &PluginNotePorts,
    handle: PluginMainThreadHandle<'_>,
    is_input: bool,
) -> Vec<NotePortSummary> {
    let count = ports.count(&handle, is_input);
    let mut result = Vec::with_capacity(count as usize);
    for index in 0..count {
        let mut buffer = NotePortInfoBuffer::new();
        let Some(info) = ports.get(&handle, index, is_input, &mut buffer) else {
            continue;
        };
        result.push(NotePortSummary::new(
            info.id.get(),
            String::from_utf8_lossy(info.name).into_owned(),
            info.supported_dialects.supports(NoteDialect::Clap),
            info.supported_dialects.supports(NoteDialect::Midi),
        ));
    }
    result
}

pub(crate) fn query_latency(handle: PluginMainThreadHandle<'_>) -> Latency {
    handle
        .get_extension::<PluginLatency>()
        .map_or(Latency::ZERO, |ext| Latency(ext.get(&handle)))
}

pub(crate) fn probe_plugin_has_gui(entry: &PluginEntry, plugin_id: &CStr) -> bool {
    let Ok(host_info) = aurtrack_host_info() else {
        return false;
    };
    let Ok(mut instance) = PluginInstance::<ClapHost>::new(
        |()| HostShared::new(),
        |shared| HostMainThread::new(shared),
        entry,
        plugin_id,
        &host_info,
    ) else {
        return false;
    };
    instance
        .plugin_handle()
        .get_extension::<PluginGui>()
        .is_some()
}

pub(crate) fn inspect_handle(handle: PluginMainThreadHandle<'_>) -> PluginCapabilities {
    let parameters = query_parameters(handle);
    let (audio_inputs, audio_outputs) = query_audio_ports(handle);
    let (note_inputs, note_outputs) = query_note_ports(handle);
    let has_state = handle.get_extension::<PluginState>().is_some();
    let has_gui = handle.get_extension::<PluginGui>().is_some();
    let latency = query_latency(handle);
    PluginCapabilities {
        parameters,
        audio_inputs,
        audio_outputs,
        note_inputs,
        note_outputs,
        has_state,
        has_gui,
        latency,
    }
}
