use std::path::{Path, PathBuf};
use std::sync::mpsc;

use aurtrack_core::{
    BlockProcessor, CoreError, DEFAULT_BLOCK_SIZE, EventBuffer, Latency, ParameterDescriptor,
    ProcessContext, SampleRate, StereoSlice, StereoSliceMut,
};
use clack_host::events::io::EventBuffer as ClapEventBuffer;
use clack_host::prelude::*;

use crate::clap_handlers::ClapHost;
use crate::descriptor::PluginCapabilities;
use crate::error::HostError;
use crate::events::{build_transport_event, populate_clap_events};
use crate::main_thread::{MainCommand, MainThreadController};
use crate::{decode_state, encode_state};

/// 单个音频块内预分配的 CLAP 输入事件容量上限，音频线程内超限静默截断以避免堆扩容。
const DEFAULT_EVENT_CAPACITY: usize = 512;

/// CLAP 插件加载配置。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct ClapPluginConfig {
    pub path: PathBuf,
    pub plugin_id: String,
    pub sample_rate: SampleRate,
    pub max_block_frames: usize,
    pub initial_state: Option<Vec<u8>>,
}

impl ClapPluginConfig {
    pub fn new(path: impl Into<PathBuf>, plugin_id: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            plugin_id: plugin_id.into(),
            sample_rate: SampleRate::DEFAULT,
            max_block_frames: DEFAULT_BLOCK_SIZE,
            initial_state: None,
        }
    }

    #[must_use]
    pub const fn with_sample_rate(mut self, sample_rate: SampleRate) -> Self {
        self.sample_rate = sample_rate;
        self
    }

    #[must_use]
    pub const fn with_max_block_frames(mut self, max_block_frames: usize) -> Self {
        self.max_block_frames = max_block_frames;
        self
    }

    #[must_use]
    pub fn with_initial_state(mut self, state: Vec<u8>) -> Self {
        self.initial_state = Some(state);
        self
    }
}

/// 同步按块执行的 CLAP 插件处理器，直接实现 [`aurtrack_core::BlockProcessor`]。
///
/// 实时音频线程与离线渲染共用同一条 `process()` 路径：无后台环形缓冲桥、无 `sleep`、
/// 无额外块延迟、零堆分配且逐位确定性一致；同时支持立体声效果器与立体声乐器。
pub struct ClapPluginProcessor {
    path: PathBuf,
    plugin_id: String,
    sample_rate: SampleRate,
    max_block_frames: usize,
    has_audio_input: bool,
    has_note_input: bool,
    capabilities: PluginCapabilities,
    processor: Option<PluginAudioProcessor<ClapHost>>,
    main_thread: Option<MainThreadController>,
    input_buffers: [Vec<f32>; 2],
    output_buffers: [Vec<f32>; 2],
    input_ports: AudioPorts,
    output_ports: AudioPorts,
    clap_events: ClapEventBuffer,
    max_events_per_block: usize,
    steady_time: u64,
}

impl std::fmt::Debug for ClapPluginProcessor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ClapPluginProcessor")
            .field("plugin_id", &self.plugin_id)
            .field("path", &self.path)
            .field("sample_rate", &self.sample_rate)
            .field("max_block_frames", &self.max_block_frames)
            .field("latency", &self.capabilities.latency)
            .field("has_audio_input", &self.has_audio_input)
            .field("has_note_input", &self.has_note_input)
            .finish_non_exhaustive()
    }
}

impl ClapPluginProcessor {
    /// 加载、激活并启动一个 CLAP 插件实例。
    ///
    /// # Errors
    /// 当动态库加载失败、插件 ID 不存在、端口不满足立体声约束或激活/启动失败时返回 [`HostError`]。
    pub fn load(config: ClapPluginConfig) -> Result<Self, HostError> {
        if config.max_block_frames == 0 {
            return Err(HostError::InvalidBuffer(
                "最大音频块帧数必须大于 0".to_string(),
            ));
        }

        let (mut controller, snapshot) = MainThreadController::spawn(&config)?;
        let started = match snapshot.processor.start_processing() {
            Ok(started) => started,
            Err(error) => {
                controller.shutdown(Some(error.into_stopped_processor()));
                return Err(HostError::Load(format!(
                    "插件 `{}` 启动音频处理失败",
                    config.plugin_id
                )));
            },
        };

        let frames = config.max_block_frames;
        Ok(Self {
            path: config.path,
            plugin_id: config.plugin_id,
            sample_rate: config.sample_rate,
            max_block_frames: frames,
            has_audio_input: snapshot.has_audio_input,
            has_note_input: snapshot.has_note_input,
            capabilities: snapshot.capabilities,
            processor: Some(PluginAudioProcessor::Started(started)),
            main_thread: Some(controller),
            input_buffers: [vec![0.0; frames], vec![0.0; frames]],
            output_buffers: [vec![0.0; frames], vec![0.0; frames]],
            input_ports: AudioPorts::with_capacity(2, 1),
            output_ports: AudioPorts::with_capacity(2, 1),
            clap_events: ClapEventBuffer::with_capacity(DEFAULT_EVENT_CAPACITY),
            max_events_per_block: DEFAULT_EVENT_CAPACITY,
            steady_time: 0,
        })
    }

    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub const fn capabilities(&self) -> &PluginCapabilities {
        &self.capabilities
    }

    pub const fn has_audio_input(&self) -> bool {
        self.has_audio_input
    }

    pub const fn has_note_input(&self) -> bool {
        self.has_note_input
    }

    pub const fn has_state(&self) -> bool {
        self.capabilities.has_state
    }

    /// 在主线程查询当前活跃插件实例的实时参数值（仅限控制线程调用）。
    ///
    /// # Errors
    /// 当插件主线程控制通道已关闭时返回 [`HostError::MainThreadClosed`]。
    pub fn get_parameter_value(&mut self, param_id: u32) -> Result<Option<f64>, HostError> {
        let controller = self
            .main_thread
            .as_ref()
            .ok_or(HostError::MainThreadClosed)?;
        let (reply, answer) = mpsc::channel();
        controller.send(MainCommand::GetParamValue { param_id, reply })?;
        answer.recv().map_err(|_| HostError::MainThreadClosed)
    }

    /// 保存当前活跃插件实例状态并编码为 Base64。
    ///
    /// # Errors
    /// 当保存插件状态或恢复处理失败时返回 [`HostError::State`]。
    pub fn save_state_base64(&mut self) -> Result<Option<String>, HostError> {
        let raw = self
            .save_state()
            .map_err(|error| HostError::State(error.to_string()))?;
        Ok(raw.map(|bytes| encode_state(&bytes)))
    }

    /// 从 Base64 字符串恢复当前活跃插件实例的状态。
    ///
    /// # Errors
    /// 当 Base64 解码失败、插件不支持 state 扩展或插件拒绝加载状态时返回 [`HostError::State`]。
    pub fn load_state_base64(&mut self, encoded: &str) -> Result<(), HostError> {
        let bytes = decode_state(encoded)?;
        self.load_state(&bytes)
            .map_err(|error| HostError::State(error.to_string()))
    }
}

impl BlockProcessor for ClapPluginProcessor {
    fn prepare(
        &mut self,
        sample_rate: SampleRate,
        max_block_frames: usize,
    ) -> Result<(), CoreError> {
        if max_block_frames == 0 {
            return Err(CoreError::Processor(
                "CLAP 处理器最大音频块帧数必须大于 0".to_string(),
            ));
        }
        if sample_rate == self.sample_rate
            && max_block_frames <= self.max_block_frames
            && let Some(processor) = self.processor.as_mut()
        {
            processor
                .ensure_processing_started()
                .map_err(|error| CoreError::Processor(format!("启动 CLAP 处理失败：{error}")))?;
            processor.reset();
            self.steady_time = 0;
            return Ok(());
        }

        let stopped = self
            .processor
            .take()
            .map(PluginAudioProcessor::into_stopped)
            .ok_or_else(|| CoreError::Processor("CLAP 音频处理器句柄不可用".to_string()))?;
        let controller = self
            .main_thread
            .as_ref()
            .ok_or_else(|| CoreError::from(HostError::MainThreadClosed))?;

        let (reply, answer) = mpsc::channel();
        controller
            .send(MainCommand::Reconfigure {
                stopped,
                sample_rate,
                max_block_frames,
                reply,
            })
            .map_err(CoreError::from)?;

        let (new_stopped, capabilities) = answer
            .recv()
            .map_err(|_| CoreError::from(HostError::MainThreadClosed))?
            .map_err(CoreError::from)?;
        let started = new_stopped.start_processing().map_err(|error| {
            self.processor = Some(PluginAudioProcessor::Stopped(
                error.into_stopped_processor(),
            ));
            CoreError::Processor("重新激活后启动 CLAP 处理失败".to_string())
        })?;

        self.input_buffers = [vec![0.0; max_block_frames], vec![0.0; max_block_frames]];
        self.output_buffers = [vec![0.0; max_block_frames], vec![0.0; max_block_frames]];
        self.sample_rate = sample_rate;
        self.max_block_frames = max_block_frames;
        self.capabilities = capabilities;
        self.processor = Some(PluginAudioProcessor::Started(started));
        self.steady_time = 0;
        Ok(())
    }

    fn reset(&mut self) {
        if let Some(processor) = self.processor.as_mut() {
            processor.reset();
        }
        self.steady_time = 0;
    }

    fn latency(&self) -> Latency {
        self.capabilities.latency
    }

    fn parameters(&self) -> &[ParameterDescriptor] {
        &self.capabilities.parameters
    }

    fn process(
        &mut self,
        context: &ProcessContext,
        input: StereoSlice<'_>,
        mut output: StereoSliceMut<'_>,
        events: &EventBuffer,
    ) -> Result<(), CoreError> {
        let frames = context.frames;
        if frames == 0 {
            return Ok(());
        }
        if frames > self.max_block_frames {
            return Err(CoreError::BlockSizeExceeded {
                actual: frames,
                max: self.max_block_frames,
            });
        }
        if output.frames() < frames {
            return Err(CoreError::BlockSizeExceeded {
                actual: frames,
                max: output.frames(),
            });
        }
        if self.has_audio_input && input.frames() < frames {
            return Err(CoreError::BlockSizeExceeded {
                actual: frames,
                max: input.frames(),
            });
        }

        if self.has_audio_input {
            self.input_buffers[0][..frames].copy_from_slice(&input.left()[..frames]);
            self.input_buffers[1][..frames].copy_from_slice(&input.right()[..frames]);
        }
        self.output_buffers[0][..frames].fill(0.0);
        self.output_buffers[1][..frames].fill(0.0);

        populate_clap_events(
            &mut self.clap_events,
            self.max_events_per_block,
            events,
            frames,
        );
        let transport = build_transport_event(context);

        let Some(PluginAudioProcessor::Started(processor)) = self.processor.as_mut() else {
            return Err(CoreError::Processor(
                "CLAP 插件未处于可处理运行态".to_string(),
            ));
        };

        let input_audio = if self.has_audio_input {
            self.input_ports.with_input_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_input_only(
                    self.input_buffers
                        .iter_mut()
                        .map(|buffer| InputChannel::variable(&mut buffer[..frames])),
                ),
            }])
        } else {
            InputAudioBuffers::empty()
        };

        let mut output_audio = self.output_ports.with_output_buffers([AudioPortBuffer {
            latency: self.capabilities.latency.frames(),
            channels: AudioPortBufferType::f32_output_only(
                self.output_buffers
                    .iter_mut()
                    .map(|buffer| &mut buffer[..frames]),
            ),
        }]);

        let input_events = InputEvents::from_buffer(&self.clap_events);
        let mut output_events = OutputEvents::void();

        processor
            .process(
                &input_audio,
                &mut output_audio,
                &input_events,
                &mut output_events,
                Some(self.steady_time),
                Some(&transport),
            )
            .map_err(|error| CoreError::Processor(format!("CLAP 块处理失败：{error}")))?;

        self.steady_time = self.steady_time.wrapping_add(frames as u64);

        let (out_l, out_r) = output.channels_mut();
        for index in 0..frames {
            let sample_l = self.output_buffers[0][index];
            let sample_r = self.output_buffers[1][index];
            out_l[index] = if sample_l.is_finite() { sample_l } else { 0.0 };
            out_r[index] = if sample_r.is_finite() { sample_r } else { 0.0 };
        }
        Ok(())
    }

    fn save_state(&mut self) -> Result<Option<Vec<u8>>, CoreError> {
        // 先停止音频处理，确保 `state.save` 在主线程执行时不与音频运行态冲突。
        let was_started = self
            .processor
            .as_ref()
            .is_some_and(PluginAudioProcessor::is_started);
        if let Some(processor) = self.processor.as_mut() {
            processor.ensure_processing_stopped();
        }

        let controller = self
            .main_thread
            .as_ref()
            .ok_or_else(|| CoreError::from(HostError::MainThreadClosed))?;
        let (reply, answer) = mpsc::channel();
        controller
            .send(MainCommand::SaveState { reply })
            .map_err(CoreError::from)?;

        let result = answer
            .recv()
            .map_err(|_| CoreError::from(HostError::MainThreadClosed))?
            .map_err(CoreError::from);

        if was_started && let Some(processor) = self.processor.as_mut() {
            processor.ensure_processing_started().map_err(|error| {
                CoreError::Processor(format!("保存状态后恢复处理失败：{error}"))
            })?;
        }
        result
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let was_started = self
            .processor
            .as_ref()
            .is_some_and(PluginAudioProcessor::is_started);
        let stopped = self
            .processor
            .take()
            .map(PluginAudioProcessor::into_stopped)
            .ok_or_else(|| CoreError::Processor("CLAP 音频处理器句柄不可用".to_string()))?;

        let controller = self
            .main_thread
            .as_ref()
            .ok_or_else(|| CoreError::from(HostError::MainThreadClosed))?;
        let (reply, answer) = mpsc::channel();
        controller
            .send(MainCommand::LoadState {
                data: data.to_vec(),
                stopped,
                sample_rate: self.sample_rate,
                max_block_frames: self.max_block_frames,
                reply,
            })
            .map_err(CoreError::from)?;

        let reload = answer
            .recv()
            .map_err(|_| CoreError::from(HostError::MainThreadClosed))?;
        if let Some(returned) = reload.stopped {
            self.processor = Some(PluginAudioProcessor::Stopped(returned));
            if was_started && let Some(processor) = self.processor.as_mut() {
                processor.ensure_processing_started().map_err(|error| {
                    CoreError::Processor(format!("恢复状态后重启处理失败：{error}"))
                })?;
            }
        }

        let (latency, parameters) = reload.outcome.map_err(CoreError::from)?;
        self.capabilities.latency = latency;
        self.capabilities.parameters = parameters;
        Ok(())
    }
}

impl Drop for ClapPluginProcessor {
    fn drop(&mut self) {
        let stopped = self
            .processor
            .take()
            .map(PluginAudioProcessor::into_stopped);
        if let Some(mut controller) = self.main_thread.take() {
            controller.shutdown(stopped);
        }
    }
}
