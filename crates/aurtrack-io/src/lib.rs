//! 职责：
//! - 枚举跨平台音频输入/输出设备与外部 MIDI 输入端口（Windows / macOS / Linux）
//! - 打开真实立体声 `cpal` 输出流，按固定 64 帧块拉取立体声音频并零分配写入硬件缓冲
//! - 打开 `cpal` 音频输入流并零分配归一为交错立体声写入无锁环形缓冲，提供峰值表计数
//! - 接入 `midir` 外部 MIDI 键盘输入并将原始字节流解析为强类型 MIDI 消息
//!
//! 禁止：
//! - 依赖会话、文档、插件宿主或 UI
//! - 在音频数据回调里堆分配、加锁、阻塞或写日志
//! - 将立体声强制下混为单声道（硬件仅单声道时除外）

#![forbid(unsafe_code)]

pub mod error;
pub mod format;
pub mod input;
pub mod midi;
pub mod stream;
#[cfg(test)]
mod tests;

pub use error::IoError;
pub use format::OutputDeviceInfo;
pub use input::{
    AudioInputHandle, InputConfig, InputDeviceInfo, list_input_devices, spawn_audio_input,
};
pub use midi::{
    MidiInputHandle, MidiInputPortInfo, MidiMessage, list_midi_input_ports, parse_midi_bytes,
    spawn_midi_input,
};
pub use stream::{AudioOutputHandle, OutputConfig, list_output_devices, spawn_stereo_output};
