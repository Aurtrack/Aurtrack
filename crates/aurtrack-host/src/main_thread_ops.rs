use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};

use aurtrack_core::{Latency, ParameterDescriptor, SampleRate};
use clack_extensions::params::PluginParams;
use clack_extensions::state::PluginState;
use clack_host::prelude::*;

use crate::clap_handlers::{
    ClapHost, HostAudioProcessor, HostShared, inspect_handle, instantiate_plugin, query_latency,
    query_parameters,
};
use crate::config::ClapPluginConfig;
use crate::descriptor::PluginCapabilities;
use crate::error::HostError;

pub(crate) struct LoadedSnapshot {
    pub(crate) processor: StoppedPluginAudioProcessor<ClapHost>,
    pub(crate) capabilities: PluginCapabilities,
    pub(crate) has_audio_input: bool,
    pub(crate) has_note_input: bool,
}

pub(crate) struct StateReloadResult {
    pub(crate) stopped: Option<StoppedPluginAudioProcessor<ClapHost>>,
    pub(crate) outcome: Result<(Latency, Vec<ParameterDescriptor>), HostError>,
}

pub(crate) fn initialize_instance(
    config: &ClapPluginConfig,
) -> Result<(PluginInstance<ClapHost>, LoadedSnapshot), HostError> {
    let mut instance = instantiate_plugin(&config.path, &config.plugin_id)?;
    if let Some(initial_state) = config.initial_state.as_deref() {
        apply_state_bytes(&mut instance, initial_state)?;
    }

    let pre_caps = inspect_handle(instance.plugin_handle());
    let (has_audio_input, has_note_input) = validate_stereo_ports(&pre_caps)?;
    let stopped = activate_instance(&mut instance, config.sample_rate, config.max_block_frames)?;

    // 激活后再采集一次能力快照，保证仅在激活后确定的延迟与参数值准确反映。
    let capabilities = inspect_handle(instance.plugin_handle());
    Ok((
        instance,
        LoadedSnapshot {
            processor: stopped,
            capabilities,
            has_audio_input,
            has_note_input,
        },
    ))
}

pub(crate) fn reconfigure_instance(
    instance: &mut PluginInstance<ClapHost>,
    stopped: StoppedPluginAudioProcessor<ClapHost>,
    sample_rate: SampleRate,
    max_block_frames: usize,
) -> Result<(StoppedPluginAudioProcessor<ClapHost>, PluginCapabilities), HostError> {
    instance.deactivate(stopped);
    activate_instance(instance, sample_rate, max_block_frames).map(|new_stopped| {
        let caps = inspect_handle(instance.plugin_handle());
        (new_stopped, caps)
    })
}

pub(crate) fn query_param_value(
    instance: &mut PluginInstance<ClapHost>,
    param_id: u32,
) -> Option<f64> {
    let handle = instance.plugin_handle();
    ClapId::from_raw(param_id).and_then(|id| {
        handle
            .get_extension::<PluginParams>()
            .and_then(|params| params.get_value(&handle, id))
    })
}

pub(crate) fn save_state_bytes(
    instance: &mut PluginInstance<ClapHost>,
) -> Result<Option<Vec<u8>>, HostError> {
    let handle = instance.plugin_handle();
    let Some(state_ext) = handle.get_extension::<PluginState>() else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    state_ext
        .save(&handle, &mut bytes)
        .map(|()| Some(bytes))
        .map_err(|error| HostError::State(format!("保存插件状态失败：{error}")))
}

pub(crate) fn handle_load_state(
    instance: &mut PluginInstance<ClapHost>,
    data: &[u8],
    stopped: StoppedPluginAudioProcessor<ClapHost>,
    sample_rate: SampleRate,
    max_block_frames: usize,
) -> StateReloadResult {
    let load_res = apply_state_bytes(instance, data);
    if instance.access_shared_handler(HostShared::take_callback_requested) {
        instance.call_on_main_thread_callback();
    }

    if let Err(error) = load_res {
        return StateReloadResult {
            stopped: Some(stopped),
            outcome: Err(error),
        };
    }

    if instance.access_shared_handler(HostShared::take_restart_requested) {
        instance.deactivate(stopped);
        match activate_instance(instance, sample_rate, max_block_frames) {
            Ok(restarted) => {
                let handle = instance.plugin_handle();
                let updated = (query_latency(handle), query_parameters(handle));
                StateReloadResult {
                    stopped: Some(restarted),
                    outcome: Ok(updated),
                }
            },
            Err(error) => StateReloadResult {
                stopped: None,
                outcome: Err(error),
            },
        }
    } else {
        let handle = instance.plugin_handle();
        let updated = (query_latency(handle), query_parameters(handle));
        StateReloadResult {
            stopped: Some(stopped),
            outcome: Ok(updated),
        }
    }
}

fn validate_stereo_ports(capabilities: &PluginCapabilities) -> Result<(bool, bool), HostError> {
    let Some(main_out) = capabilities.audio_outputs.first() else {
        return Err(HostError::UnsupportedPorts(
            "插件未声明任何音频输出端口".to_string(),
        ));
    };
    if main_out.channel_count != 2 {
        return Err(HostError::UnsupportedPorts(format!(
            "主音频输出端口通道数为 {}，当前宿主仅支持立体声（2 通道）",
            main_out.channel_count
        )));
    }

    let has_audio_input = match capabilities.audio_inputs.first() {
        None => false,
        Some(main_in) if main_in.channel_count == 2 => true,
        Some(main_in) => {
            return Err(HostError::UnsupportedPorts(format!(
                "主音频输入端口通道数为 {}，当前宿主仅支持立体声（2 通道）或无输入乐器",
                main_in.channel_count
            )));
        },
    };
    let has_note_input = !capabilities.note_inputs.is_empty();
    Ok((has_audio_input, has_note_input))
}

fn activate_instance(
    instance: &mut PluginInstance<ClapHost>,
    sample_rate: SampleRate,
    max_block_frames: usize,
) -> Result<StoppedPluginAudioProcessor<ClapHost>, HostError> {
    let audio_config = PluginAudioConfiguration {
        sample_rate: sample_rate.as_f64(),
        min_frames_count: 1,
        max_frames_count: max_block_frames as u32,
    };
    instance
        .activate(|_, _| HostAudioProcessor, audio_config)
        .map_err(|error| HostError::Load(format!("激活 CLAP 插件失败：{error}")))
}

fn apply_state_bytes(
    instance: &mut PluginInstance<ClapHost>,
    data: &[u8],
) -> Result<(), HostError> {
    let handle = instance.plugin_handle();
    let state_ext = handle
        .get_extension::<PluginState>()
        .ok_or_else(|| HostError::State("该 CLAP 插件不支持 state 扩展".to_string()))?;
    let mut reader = Cursor::new(data);
    state_ext
        .load(&handle, &mut reader)
        .map_err(|error| HostError::State(format!("插件加载状态失败：{error}")))
}

thread_local! {
    /// 外部 OS 主线程模式下的 `!Send` `PluginInstance` 驻留表，以单调递增 `instance_id` 索引。
    static MAIN_INSTANCES: RefCell<BTreeMap<u64, PluginInstance<ClapHost>>> =
        const { RefCell::new(BTreeMap::new()) };
}

pub(crate) fn insert_external_instance(
    instance_id: u64,
    instance: PluginInstance<ClapHost>,
) -> Result<(), (PluginInstance<ClapHost>, HostError)> {
    let mut slot = Some(instance);
    MAIN_INSTANCES
        .with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(inst) = slot.take() {
                    map.insert(instance_id, inst);
                }
                Ok(())
            } else {
                Err(HostError::Gui("插件主线程实例表正在被重入访问".to_string()))
            }
        })
        .map_err(|error| {
            let Some(inst) = slot.take() else {
                unreachable!("借用失败时实例未被移走");
            };
            (inst, error)
        })
}

pub(crate) fn remove_external_instance(instance_id: u64) -> Option<PluginInstance<ClapHost>> {
    MAIN_INSTANCES.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut map| map.remove(&instance_id))
    })
}

pub(crate) fn with_external_instance<R>(
    instance_id: u64,
    shutdown_started: &AtomicBool,
    f: impl FnOnce(&mut PluginInstance<ClapHost>) -> R,
) -> Result<R, HostError> {
    if shutdown_started.load(Ordering::Acquire) {
        return Err(HostError::MainThreadClosed);
    }
    // 临时移出 `PluginInstance` 后立刻释放 `RefCell` 借用，防止 OS 消息泵重入触发 `BorrowMutError`。
    let taken = MAIN_INSTANCES.with(|cell| {
        cell.try_borrow_mut()
            .map_err(|_| HostError::Gui("插件主线程实例表正在被重入访问".to_string()))
            .map(|mut map| map.remove(&instance_id))
    })?;
    let Some(instance) = taken else {
        return if shutdown_started.load(Ordering::Acquire) {
            Err(HostError::MainThreadClosed)
        } else {
            Err(HostError::Gui("插件主线程实例正在执行重入调用".to_string()))
        };
    };
    let mut guard = InstanceRestoreGuard {
        instance_id,
        instance: Some(instance),
    };
    let Some(inst_ref) = guard.instance.as_mut() else {
        return Err(HostError::MainThreadClosed);
    };
    Ok(f(inst_ref))
}

struct InstanceRestoreGuard {
    instance_id: u64,
    instance: Option<PluginInstance<ClapHost>>,
}

impl Drop for InstanceRestoreGuard {
    fn drop(&mut self) {
        if let Some(instance) = self.instance.take() {
            let _ = MAIN_INSTANCES.try_with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    map.insert(self.instance_id, instance);
                }
            });
        }
    }
}
