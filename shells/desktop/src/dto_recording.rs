//! 录音、音频输入设备与外部 MIDI 输入端口专用的 Specta 强类型 DTO 与纯函数映射。
//!
//! 所有数值字段均使用 `f64` / `f32` / `u32`（绝不使用 `i64` / `u64` / `usize`），
//! 确保生成的 TypeScript 全部映射为原生 `number`，避免前端 `bigint` 互操作。

use aurtrack_io::{InputDeviceInfo, MidiInputPortInfo};
use aurtrack_runtime::{RecordingPhase, RecordingStatus};
use serde::{Deserialize, Serialize};
use specta::Type;

/// 本机可用音频输入设备摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct InputDeviceDto {
    pub name: String,
    pub is_default: bool,
    pub default_sample_rate: u32,
    pub default_channels: u32,
}

/// 本机可用外部 MIDI 输入端口摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct MidiInputPortDto {
    pub name: String,
    pub index: u32,
}

/// 实时录音状态机、节拍器、输入设备选择与输入峰值快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct RecordingStatusDto {
    /// 录音阶段：`"idle"` | `"counting_in"` | `"recording"`。
    pub phase: String,
    pub track_id: Option<String>,
    pub count_in_remaining_beats: u32,
    pub elapsed_frames: f64,
    pub metronome_enabled: bool,
    pub metronome_gain: f32,
    pub selected_input_device: Option<String>,
    pub selected_midi_port: Option<String>,
    pub armed_track_id: Option<String>,
    pub input_peak_left: f32,
    pub input_peak_right: f32,
}

/// 将底层音频输入设备描述映射为前端 DTO。
pub fn input_device_to_dto(device: &InputDeviceInfo) -> InputDeviceDto {
    InputDeviceDto {
        name: device.name.clone(),
        is_default: device.is_default,
        default_sample_rate: device.default_sample_rate,
        default_channels: u32::from(device.default_channels),
    }
}

/// 将底层外部 MIDI 输入端口描述映射为前端 DTO（索引饱和转换为 `u32`）。
pub fn midi_input_port_to_dto(port: &MidiInputPortInfo) -> MidiInputPortDto {
    MidiInputPortDto {
        name: port.name.clone(),
        index: u32::try_from(port.index).unwrap_or(u32::MAX),
    }
}

/// 将录音状态机阶段枚举映射为稳定 snake_case 协议字符串。
pub fn recording_phase_to_str(phase: RecordingPhase) -> &'static str {
    match phase {
        RecordingPhase::CountingIn => "counting_in",
        RecordingPhase::Recording => "recording",
        RecordingPhase::Idle | _ => "idle",
    }
}

/// 将运行时录音状态快照映射为前端纯 `number` 安全 DTO。
pub fn recording_status_to_dto(status: &RecordingStatus) -> RecordingStatusDto {
    RecordingStatusDto {
        phase: recording_phase_to_str(status.phase).to_owned(),
        track_id: status.track_id.as_ref().map(|id| id.as_str().to_owned()),
        count_in_remaining_beats: status.count_in_remaining_beats,
        elapsed_frames: status.elapsed_frames.max(0) as f64,
        metronome_enabled: status.metronome_enabled,
        metronome_gain: status.metronome_gain,
        selected_input_device: status.selected_input_device.clone(),
        selected_midi_port: status.selected_midi_port.clone(),
        armed_track_id: status
            .armed_track_id
            .as_ref()
            .map(|id| id.as_str().to_owned()),
        input_peak_left: status.input_peak_left,
        input_peak_right: status.input_peak_right,
    }
}
