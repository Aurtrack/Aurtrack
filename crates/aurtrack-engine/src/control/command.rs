use aurtrack_core::{
    BusId, Frame, Gain, MidiPitch, NodeId, Pan, TrackId, Velocity, safe_clamp_f32,
};

use crate::{EngineError, PreparedSession};

/// `aurtrack-core` 规定的实体 ID 最大字节长度，用于栈上内联拷贝以避免音频线程 drop `String`。
const MAX_INLINE_ID_BYTES: usize = 64;

/// 固定长度栈内联实体标识（纯 `Copy`，音频线程消费后零 `dealloc`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InlineId {
    len: u8,
    bytes: [u8; MAX_INLINE_ID_BYTES],
}

impl InlineId {
    pub(crate) fn try_from_str(text: &str) -> Result<Self, EngineError> {
        let raw = text.as_bytes();
        if raw.len() > MAX_INLINE_ID_BYTES {
            return Err(EngineError::InvalidConfig(format!(
                "实体标识 `{text}` 长度超出栈内联上限（{MAX_INLINE_ID_BYTES} 字节）"
            )));
        }
        let mut bytes = [0_u8; MAX_INLINE_ID_BYTES];
        bytes[..raw.len()].copy_from_slice(raw);
        Ok(Self {
            len: raw.len() as u8,
            bytes,
        })
    }

    pub(crate) fn as_str(&self) -> &str {
        let len = usize::from(self.len).min(MAX_INLINE_ID_BYTES);
        std::str::from_utf8(&self.bytes[..len]).unwrap_or("")
    }
}

/// 控制线程发往音频线程的强类型实时控制消息。
#[non_exhaustive]
#[derive(Debug)]
pub enum ControlMessage {
    Play,
    Stop,
    Seek(Frame),
    SetLoop {
        enabled: bool,
        start: Frame,
        end: Frame,
    },
    SetTrackMixer {
        track_id: TrackId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    },
    SetBusMixer {
        bus_id: BusId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    },
    SetMasterGain(Gain),
    SetMasterMixer {
        gain: Gain,
        pan: Pan,
        muted: bool,
    },
    SetDeviceParam {
        node_id: NodeId,
        param_id: u32,
        value: f64,
    },
    AuditionNote {
        track_id: TrackId,
        pitch: MidiPitch,
        velocity: Velocity,
        on: bool,
    },
    AuditionMidiCc {
        track_id: TrackId,
        controller: u8,
        value: f32,
    },
    AuditionPitchBend {
        track_id: TrackId,
        value: f32,
    },
    SetMetronome {
        enabled: bool,
        gain: f32,
    },
    TriggerMetronomeClick {
        accent: bool,
    },
    SwapSession(Box<PreparedSession>),
}

/// 内部传输给音频线程的无堆命令：除 `SwapSession` 外所有变体均无堆所有权，
/// 确保音频线程处理任意频率的推子/旋钮/试听控制消息时严格零分配、零释放。
#[derive(Debug)]
pub(crate) enum RealtimeCommand {
    Play,
    Stop,
    Seek(Frame),
    SetLoop {
        enabled: bool,
        start: Frame,
        end: Frame,
    },
    SetTrackMixer {
        track_id: InlineId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    },
    SetBusMixer {
        bus_id: InlineId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    },
    SetMasterGain(Gain),
    SetMasterMixer {
        gain: Gain,
        pan: Pan,
        muted: bool,
    },
    SetDeviceParam {
        node_id: InlineId,
        param_id: u32,
        value: f64,
    },
    AuditionNote {
        track_id: InlineId,
        pitch: MidiPitch,
        velocity: Velocity,
        on: bool,
    },
    AuditionMidiCc {
        track_id: InlineId,
        controller: u8,
        value: f32,
    },
    AuditionPitchBend {
        track_id: InlineId,
        value: f32,
    },
    SetMetronome {
        enabled: bool,
        gain: f32,
    },
    TriggerMetronomeClick {
        accent: bool,
    },
    SwapSession(Box<PreparedSession>),
}

impl RealtimeCommand {
    pub(super) fn from_control(message: ControlMessage) -> Result<Self, EngineError> {
        match message {
            ControlMessage::Play => Ok(Self::Play),
            ControlMessage::Stop => Ok(Self::Stop),
            ControlMessage::Seek(frame) => Ok(Self::Seek(frame)),
            ControlMessage::SetLoop {
                enabled,
                start,
                end,
            } => Ok(Self::SetLoop {
                enabled,
                start,
                end,
            }),
            ControlMessage::SetTrackMixer {
                track_id,
                gain,
                pan,
                muted,
                solo,
            } => Ok(Self::SetTrackMixer {
                track_id: InlineId::try_from_str(track_id.as_str())?,
                gain,
                pan,
                muted,
                solo,
            }),
            ControlMessage::SetBusMixer {
                bus_id,
                gain,
                pan,
                muted,
                solo,
            } => Ok(Self::SetBusMixer {
                bus_id: InlineId::try_from_str(bus_id.as_str())?,
                gain,
                pan,
                muted,
                solo,
            }),
            ControlMessage::SetMasterGain(gain) => Ok(Self::SetMasterGain(gain)),
            ControlMessage::SetMasterMixer { gain, pan, muted } => {
                Ok(Self::SetMasterMixer { gain, pan, muted })
            },
            ControlMessage::SetDeviceParam {
                node_id,
                param_id,
                value,
            } => Ok(Self::SetDeviceParam {
                node_id: InlineId::try_from_str(node_id.as_str())?,
                param_id,
                value,
            }),
            ControlMessage::AuditionNote {
                track_id,
                pitch,
                velocity,
                on,
            } => Ok(Self::AuditionNote {
                track_id: InlineId::try_from_str(track_id.as_str())?,
                pitch,
                velocity,
                on,
            }),
            ControlMessage::AuditionMidiCc {
                track_id,
                controller,
                value,
            } => Ok(Self::AuditionMidiCc {
                track_id: InlineId::try_from_str(track_id.as_str())?,
                controller: controller & 0x7F,
                value: safe_clamp_f32(value, 0.0, 1.0),
            }),
            ControlMessage::AuditionPitchBend { track_id, value } => Ok(Self::AuditionPitchBend {
                track_id: InlineId::try_from_str(track_id.as_str())?,
                value: safe_clamp_f32(value, -1.0, 1.0),
            }),
            ControlMessage::SetMetronome { enabled, gain } => Ok(Self::SetMetronome {
                enabled,
                gain: safe_clamp_f32(gain, 0.0, 1.0),
            }),
            ControlMessage::TriggerMetronomeClick { accent } => {
                Ok(Self::TriggerMetronomeClick { accent })
            },
            ControlMessage::SwapSession(session) => Ok(Self::SwapSession(session)),
        }
    }
}
