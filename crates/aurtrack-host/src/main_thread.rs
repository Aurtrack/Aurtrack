use std::io::Cursor;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use aurtrack_core::{Latency, ParameterDescriptor, SampleRate};
use clack_extensions::params::PluginParams;
use clack_extensions::state::PluginState;
use clack_host::prelude::*;

use crate::clap_handlers::{
    ClapHost, HostAudioProcessor, HostShared, inspect_handle, instantiate_plugin, query_latency,
    query_parameters,
};
use crate::descriptor::PluginCapabilities;
use crate::error::HostError;
use crate::processor::ClapPluginConfig;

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

pub(crate) enum MainCommand {
    Reconfigure {
        stopped: StoppedPluginAudioProcessor<ClapHost>,
        sample_rate: SampleRate,
        max_block_frames: usize,
        reply:
            Sender<Result<(StoppedPluginAudioProcessor<ClapHost>, PluginCapabilities), HostError>>,
    },
    SaveState {
        reply: Sender<Result<Option<Vec<u8>>, HostError>>,
    },
    LoadState {
        data: Vec<u8>,
        stopped: StoppedPluginAudioProcessor<ClapHost>,
        sample_rate: SampleRate,
        max_block_frames: usize,
        reply: Sender<StateReloadResult>,
    },
    GetParamValue {
        param_id: u32,
        reply: Sender<Option<f64>>,
    },
    Shutdown {
        stopped: Option<StoppedPluginAudioProcessor<ClapHost>>,
        reply: Sender<()>,
    },
}

/// 严格驻留于固定主线程的 CLAP `PluginInstance` 控制器。
///
/// CLAP 规范要求 `[main-thread]` 回调始终在同一线程执行（`PluginInstance` 显式 `!Send`），
/// 而 `[audio-thread]` 的 `PluginAudioProcessor` 是 `Send`。通过该轻量控制线程持有
/// `PluginInstance`，音频线程得以零锁零分配同步直调 `StartedPluginAudioProcessor::process`，
/// 同时在 `prepare`/`save_state`/`load_state`/`drop` 时严格遵守 CLAP 线程模型。
pub(crate) struct MainThreadController {
    sender: Sender<MainCommand>,
    thread: Option<JoinHandle<()>>,
}

impl MainThreadController {
    pub(crate) fn spawn(config: &ClapPluginConfig) -> Result<(Self, LoadedSnapshot), HostError> {
        let (tx, rx) = mpsc::channel();
        let (init_tx, init_rx) = mpsc::channel();
        let owned_config = config.clone();

        let thread = thread::Builder::new()
            .name("aurtrack-clap-main".to_string())
            .spawn(move || {
                main_thread_loop(&owned_config, rx, &init_tx);
            })
            .map_err(HostError::Io)?;

        match init_rx.recv() {
            Ok(Ok(snapshot)) => Ok((
                Self {
                    sender: tx,
                    thread: Some(thread),
                },
                snapshot,
            )),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            },
            Err(_) => {
                let _ = thread.join();
                Err(HostError::MainThreadClosed)
            },
        }
    }

    pub(crate) fn send(&self, command: MainCommand) -> Result<(), HostError> {
        self.sender
            .send(command)
            .map_err(|_| HostError::MainThreadClosed)
    }

    pub(crate) fn shutdown(&mut self, stopped: Option<StoppedPluginAudioProcessor<ClapHost>>) {
        let (reply, done) = mpsc::channel();
        if self
            .sender
            .send(MainCommand::Shutdown { stopped, reply })
            .is_ok()
        {
            let _ = done.recv();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn main_thread_loop(
    config: &ClapPluginConfig,
    commands: Receiver<MainCommand>,
    init_reply: &Sender<Result<LoadedSnapshot, HostError>>,
) {
    let mut instance = match initialize_instance(config) {
        Ok((instance, snapshot)) => {
            if init_reply.send(Ok(snapshot)).is_err() {
                return;
            }
            instance
        },
        Err(error) => {
            let _ = init_reply.send(Err(error));
            return;
        },
    };

    for command in commands {
        if handle_main_command(&mut instance, command) {
            break;
        }
    }
}

fn initialize_instance(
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

fn handle_main_command(instance: &mut PluginInstance<ClapHost>, command: MainCommand) -> bool {
    match command {
        MainCommand::Reconfigure {
            stopped,
            sample_rate,
            max_block_frames,
            reply,
        } => {
            instance.deactivate(stopped);
            let result =
                activate_instance(instance, sample_rate, max_block_frames).map(|new_stopped| {
                    let caps = inspect_handle(instance.plugin_handle());
                    (new_stopped, caps)
                });
            let _ = reply.send(result);
            false
        },
        MainCommand::SaveState { reply } => {
            let result = save_state_bytes(instance);
            let _ = reply.send(result);
            false
        },
        MainCommand::LoadState {
            data,
            stopped,
            sample_rate,
            max_block_frames,
            reply,
        } => {
            let result = handle_load_state(instance, &data, stopped, sample_rate, max_block_frames);
            let _ = reply.send(result);
            false
        },
        MainCommand::GetParamValue { param_id, reply } => {
            let handle = instance.plugin_handle();
            let value = ClapId::from_raw(param_id).and_then(|id| {
                handle
                    .get_extension::<PluginParams>()
                    .and_then(|params| params.get_value(&handle, id))
            });
            let _ = reply.send(value);
            false
        },
        MainCommand::Shutdown { stopped, reply } => {
            if let Some(processor) = stopped {
                instance.deactivate(processor);
            }
            let _ = reply.send(());
            true
        },
    }
}

fn save_state_bytes(instance: &mut PluginInstance<ClapHost>) -> Result<Option<Vec<u8>>, HostError> {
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

fn handle_load_state(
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
