//! 职责：
//! - 实现 Aurtrack v1 立体声多轨 DAW 音频引擎、混音台/总线路由与全图 PDC 延迟补偿
//! - 提供音频线程独占所有权（`!Sync`）的实时块渲染器 `EngineRenderer` 及无锁控制/遥测/资源回收通道
//! - 支持 `SwapSession` 热更新保活活跃处理器与平滑器，支持循环边界块内精确切分与暂停态实时试听
//! - 提供与实时播放逐位一致（bit-exact）的离线渲染管线与 ITU-R BS.1770 K-加权/三频段音频体检
//!
//! 禁止：
//! - 依赖 `aurtrack-host`、`aurtrack-io` 或任何 UI crate（第三方插件通过 `PluginFactory` 反向注入）
//! - 引入任何 `unsafe` 代码、`UnsafeCell` 或在音频线程路径执行堆分配、堆释放、锁争用、日志输出与 panic
//! - 在引擎内部使用 `f64` 秒替代 `Tick(i64)` / `Frame(i64)` 统一时钟

#![forbid(unsafe_code)]

pub mod analysis;
pub mod assets;
pub mod automation;
pub mod control;
pub mod error;
pub mod factory;
pub mod fft;
pub mod metering;
pub mod metronome;
mod mixer;
pub mod pdc;
pub mod render;
pub mod renderer;
pub mod session;
mod stem_render;

#[cfg(test)]
mod tests;

pub use analysis::analyze_audio;
pub use assets::LoadedMediaBank;
pub use automation::{CompiledAutomationLane, CompiledAutomationPoint};
pub use control::{
    ControlMessage, DEFAULT_CONTROL_QUEUE_CAPACITY, DEFAULT_METER_TAP_CAPACITY,
    DEFAULT_RETIRED_QUEUE_CAPACITY, DEFAULT_TELEMETRY_QUEUE_CAPACITY, EngineControl,
    MAX_TELEMETRY_BUSES, MAX_TELEMETRY_TRACKS, RetiredResource, TelemetryFrame,
};
pub use error::EngineError;
pub use factory::{DspBackendFactory, NoopDspBackendFactory, NoopPluginFactory, PluginFactory};
pub use fft::{FFT_SIZE, SPECTRUM_BAND_COUNT};
pub use metering::{LiveMeterSnapshot, RealtimeMeterAnalyzer};
pub use metronome::{DEFAULT_METRONOME_GAIN, MetronomeState};
pub use pdc::PdcDelayLine;
pub use render::{
    NormalizeMode, RenderedAudio, StemKind, WavBitDepth, apply_normalization, render_offline,
    render_offline_with_dsp_backend, render_stem_with_dsp_backend, render_track_pre_fader,
    render_track_pre_fader_with_dsp_backend,
};
pub use renderer::{EngineRenderer, create_engine_pair};
pub use session::PreparedSession;
