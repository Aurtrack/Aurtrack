//! 职责：
//! - 作为 Aurtrack v1 唯一组合根，将 `aurtrack-host`（CLAP 宿主）、`aurtrack-engine`（立体声多轨引擎）、
//!   `aurtrack-doc`（纯数据工程文档）、`aurtrack-media`（编解码与波形缓存）、`aurtrack-io`（硬件输出）与
//!   `aurtrack-command`（统一命令协议）装配为完整可运行的 `RuntimeSession`
//! - 统一分发全部文档路由与运行时路由命令，提供桌面实时交互平面（混音预览、实时参数、试听、遥测、波形瓦片）
//! - 托管活跃 CLAP 插件原生 GUI 注册表、可选 OS 主线程派发器注入与双向参数反馈回流
//! - 持久化前自动捕获 CLAP 插件规范状态且不污染撤销历史栈
//!
//! 禁止：
//! - 引入任何 `unsafe` 代码或在音频回调线程执行堆分配、锁竞争与文件 I/O
//! - 依赖前端 UI 框架（Tauri / Svelte）或存储任何界面表现层字段

#![forbid(unsafe_code)]

mod audition;
mod commands;
pub mod config;
mod consolidate;
mod dsp_backend;
mod engine_sync;
pub mod error;
mod extensions;
mod media;
pub mod plugin;
mod plugin_feedback;
mod presets;
mod realtime;
mod recording;
mod recording_commit;
mod recording_io;
pub mod session;
mod stems;
mod templates;
mod transients;

#[cfg(test)]
mod dsp_backend_tests;
#[cfg(test)]
mod m6_tests;
#[cfg(test)]
mod m7_tests;
#[cfg(test)]
mod m8_tests;
#[cfg(test)]
mod m9_tests;
#[cfg(test)]
mod midi_freeze_tests;
#[cfg(test)]
mod plugin_feedback_tests;
#[cfg(test)]
mod preset_tests;
#[cfg(test)]
mod recording_capture_tests;
#[cfg(test)]
mod recording_tests;
#[cfg(test)]
mod tests;

pub use aurtrack_doc::PresetSummary;
pub use aurtrack_engine::{
    LiveMeterSnapshot, MAX_TELEMETRY_BUSES, NormalizeMode, SPECTRUM_BAND_COUNT, StemKind,
    WavBitDepth,
};
pub use aurtrack_host::{ClapGuiHandle, ClapGuiRegistry, GuiEvent, GuiInfo, MainThreadDispatcher};
pub use aurtrack_io::{InputDeviceInfo, MidiInputPortInfo};
pub use config::{RuntimeConfig, RuntimeEvent, WaveformTile};
pub use dsp_backend::CraneliftDspBackendFactory;
pub use error::RuntimeError;
pub use plugin::{ClapPluginFactory, capture_clap_state};
pub use presets::{default_preset_directory, list_user_presets, list_user_presets_in};
pub use recording::{RecordingPhase, RecordingStatus};
pub use session::RuntimeSession;
pub use templates::{TemplateSummary, list_project_templates};
