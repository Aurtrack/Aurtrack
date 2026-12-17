use std::sync::{Arc, mpsc};

use aurtrack_command::DEFAULT_MAX_HISTORY;
use aurtrack_core::{AssetId, Frame, SampleRate, Tick};
use aurtrack_engine::DspBackendFactory;
use aurtrack_host::{MainThreadDispatcher, ScannerConfig};
use serde::Serialize;

/// 运行时会话启动配置。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// 是否尝试打开系统实时音频输出设备；无头环境、CLI 与 CI 推荐为 `false`。
    pub audio_output_enabled: bool,
    /// 可选优先使用的音频输出设备名称；`None` 表示系统默认设备。
    pub preferred_device: Option<String>,
    /// 尚未打开工程或无头模式下的默认采样率。
    pub default_sample_rate: SampleRate,
    /// 有界撤销历史栈上限。
    pub max_history: usize,
    /// CLAP 插件隔离扫描子进程配置。
    pub scanner_config: ScannerConfig,
    /// 可选宿主 OS UI 主线程派发器；`Some` 时将 CLAP 插件主线程调用与原生 GUI 绑定至该线程。
    pub main_thread_dispatcher: Option<Arc<dyn MainThreadDispatcher>>,
    /// 可选自定义 DSP 子块后端工厂；`None` 时默认使用 `CraneliftDspBackendFactory`（受环境变量控制）。
    pub dsp_backend_factory: Option<Arc<dyn DspBackendFactory>>,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            audio_output_enabled: false,
            preferred_device: None,
            default_sample_rate: SampleRate::DEFAULT,
            max_history: DEFAULT_MAX_HISTORY,
            scanner_config: ScannerConfig::default(),
            main_thread_dispatcher: None,
            dsp_backend_factory: None,
        }
    }
}

impl RuntimeConfig {
    /// 构造无头模式默认配置（不打开音频硬件，适用于 CLI、MCP 与确定性测试）。
    pub fn headless() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn with_audio_output(mut self, enabled: bool) -> Self {
        self.audio_output_enabled = enabled;
        self
    }

    #[must_use]
    pub fn with_preferred_device(mut self, device: Option<String>) -> Self {
        self.preferred_device = device;
        self
    }

    #[must_use]
    pub const fn with_default_sample_rate(mut self, sample_rate: SampleRate) -> Self {
        self.default_sample_rate = sample_rate;
        self
    }

    #[must_use]
    pub const fn with_max_history(mut self, max_history: usize) -> Self {
        self.max_history = max_history;
        self
    }

    #[must_use]
    pub fn with_scanner_config(mut self, scanner_config: ScannerConfig) -> Self {
        self.scanner_config = scanner_config;
        self
    }

    #[must_use]
    pub fn with_main_thread_dispatcher(
        mut self,
        dispatcher: Arc<dyn MainThreadDispatcher>,
    ) -> Self {
        self.main_thread_dispatcher = Some(dispatcher);
        self
    }

    #[must_use]
    pub fn with_dsp_backend_factory(mut self, factory: Arc<dyn DspBackendFactory>) -> Self {
        self.dsp_backend_factory = Some(factory);
        self
    }
}

/// 运行时向桌面外壳、IPC 推送通道或观察者广播的结构化事件。
#[non_exhaustive]
#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeEvent {
    ProjectChanged {
        revision: u64,
        reason: String,
    },
    TransportChanged {
        is_playing: bool,
        frame: Frame,
        tick: Tick,
    },
    AudioDeviceChanged {
        device_name: Option<String>,
        active: bool,
    },
}

/// 面向桌面端 Canvas 波形绘制的分块立体声峰值数据瓦片。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WaveformTile {
    pub asset_id: AssetId,
    pub level_index: usize,
    pub samples_per_bin: u32,
    pub start_bin: usize,
    pub total_bins: usize,
    pub total_frames: u64,
    pub sample_rate: u32,
    pub min_left: Vec<f32>,
    pub max_left: Vec<f32>,
    pub min_right: Vec<f32>,
    pub max_right: Vec<f32>,
}

/// 运行时多播事件总线：自动清理已断开的接收端，防止长期运行内存泄漏。
#[derive(Debug, Default)]
pub(crate) struct EventBus {
    subscribers: Vec<mpsc::Sender<RuntimeEvent>>,
}

impl EventBus {
    pub(crate) fn subscribe(&mut self, sender: mpsc::Sender<RuntimeEvent>) {
        self.subscribers.push(sender);
    }

    pub(crate) fn emit(&mut self, event: &RuntimeEvent) {
        self.subscribers
            .retain(|sender| sender.send(event.clone()).is_ok());
    }

    #[cfg(test)]
    pub(crate) fn subscriber_count(&self) -> usize {
        self.subscribers.len()
    }
}
