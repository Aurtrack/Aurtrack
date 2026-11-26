//! 职责：
//! - 枚举跨平台音频输出设备（Windows / macOS / Linux）
//! - 打开真实立体声 `cpal` 输出流，按固定 64 帧块拉取立体声音频并零分配写入硬件缓冲
//!
//! 禁止：
//! - 依赖会话、文档、插件宿主或 UI
//! - 在音频数据回调里堆分配、加锁、阻塞或写日志
//! - 将立体声强制下混为单声道（硬件仅单声道时除外）

#![forbid(unsafe_code)]

pub mod error;
pub mod format;
pub mod stream;

pub use error::IoError;
pub use format::OutputDeviceInfo;
pub use stream::{AudioOutputHandle, OutputConfig, list_output_devices, spawn_stereo_output};
