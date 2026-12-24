use std::fmt;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use aurtrack_core::{MidiPitch, Velocity};
use midir::{Ignore, MidiInput, MidiInputConnection};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::IoError;

/// 供桌面端设置页与 AI 查询使用的外部 MIDI 输入端口描述。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MidiInputPortInfo {
    pub name: String,
    pub index: usize,
}

impl MidiInputPortInfo {
    pub fn new(name: impl Into<String>, index: usize) -> Self {
        Self {
            name: name.into(),
            index,
        }
    }
}

/// 从外部 MIDI 输入端口解析出的强类型消息。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MidiMessage {
    NoteOn {
        channel: u8,
        pitch: MidiPitch,
        velocity: Velocity,
    },
    NoteOff {
        channel: u8,
        pitch: MidiPitch,
    },
    AllNotesOff {
        channel: u8,
    },
    /// 标准 MIDI 控制变更（`controller` 为 0..=127，`value` 归一化为 `0.0..=1.0`）。
    ControlChange {
        channel: u8,
        controller: u8,
        value: f32,
    },
    /// 标准 MIDI 弯音轮（`value` 归一化为 `-1.0..=1.0`，`0.0` 为中心无偏）。
    PitchBend {
        channel: u8,
        value: f32,
    },
}

/// 解析原始 MIDI 字节流；安全忽略 SysEx、实时时钟、不支持消息及截断包，绝不 panic。
pub fn parse_midi_bytes(data: &[u8]) -> Option<MidiMessage> {
    let [status, data1, data2, ..] = *data else {
        return None;
    };
    let channel = status & 0x0F;
    let d1 = data1 & 0x7F;
    let d2 = data2 & 0x7F;
    match status & 0xF0 {
        0x80 => Some(MidiMessage::NoteOff {
            channel,
            pitch: MidiPitch::new(d1).ok()?,
        }),
        0x90 => {
            let pitch = MidiPitch::new(d1).ok()?;
            if d2 == 0 {
                Some(MidiMessage::NoteOff { channel, pitch })
            } else {
                Some(MidiMessage::NoteOn {
                    channel,
                    pitch,
                    velocity: Velocity::new(f32::from(d2) / 127.0),
                })
            }
        },
        0xB0 => match d1 {
            120 | 123 => Some(MidiMessage::AllNotesOff { channel }),
            controller => Some(MidiMessage::ControlChange {
                channel,
                controller,
                value: f32::from(d2) / 127.0,
            }),
        },
        0xE0 => {
            let raw = (u16::from(d2) << 7) | u16::from(d1);
            let value = if raw < 8192 {
                (f32::from(raw) - 8192.0) / 8192.0
            } else {
                (f32::from(raw) - 8192.0) / 8191.0
            };
            Some(MidiMessage::PitchBend { channel, value })
        },
        _ => None,
    }
}

/// 枚举当前系统所有可用的外部 MIDI 输入端口。
pub fn list_midi_input_ports() -> Result<Vec<MidiInputPortInfo>, IoError> {
    let midi_in =
        MidiInput::new("aurtrack-midi-list").map_err(|err| IoError::Midi(err.to_string()))?;
    let mut ports = Vec::new();
    for (index, port) in midi_in.ports().iter().enumerate() {
        if let Ok(name) = midi_in.port_name(port) {
            ports.push(MidiInputPortInfo::new(name, index));
        }
    }
    Ok(ports)
}

/// 保持外部 MIDI 输入连接线程存活的可 `Send` 句柄；停止或丢弃时优雅断开并回收线程。
pub struct MidiInputHandle {
    port_name: String,
    stop_tx: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for MidiInputHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MidiInputHandle")
            .field("port_name", &self.port_name)
            .finish_non_exhaustive()
    }
}

impl MidiInputHandle {
    pub fn port_name(&self) -> &str {
        &self.port_name
    }

    /// 主动断开 MIDI 输入连接并等待持有线程退出。
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for MidiInputHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 在专用线程中连接指定（或首个）外部 MIDI 输入端口并回调解析后的消息。
///
/// 将 `midir::MidiInputConnection<()>` 限制在专用线程内持有，确保 `MidiInputHandle`
/// 在 Linux / macOS / Windows 上始终实现 `Send`。
pub fn spawn_midi_input<F>(
    port_name: Option<&str>,
    on_message: F,
) -> Result<MidiInputHandle, IoError>
where
    F: FnMut(MidiMessage) + Send + 'static,
{
    let requested = port_name.map(str::to_owned);
    let (ready_tx, ready_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();

    let thread = std::thread::Builder::new()
        .name("aurtrack-midi-in".to_string())
        .spawn(
            move || match open_midi_connection(requested.as_deref(), on_message) {
                Ok((resolved_name, connection)) => {
                    if ready_tx.send(Ok(resolved_name)).is_ok() {
                        let _ = stop_rx.recv();
                    }
                    drop(connection);
                },
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                },
            },
        )
        .map_err(|err| IoError::Midi(err.to_string()))?;

    match ready_rx.recv() {
        Ok(Ok(resolved_name)) => Ok(MidiInputHandle {
            port_name: resolved_name,
            stop_tx,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        },
        Err(_) => {
            let _ = thread.join();
            Err(IoError::Midi("MIDI 输入线程提前退出".to_string()))
        },
    }
}

fn open_midi_connection<F>(
    requested: Option<&str>,
    mut on_message: F,
) -> Result<(String, MidiInputConnection<()>), IoError>
where
    F: FnMut(MidiMessage) + Send + 'static,
{
    let mut midi_in =
        MidiInput::new("aurtrack-midi-in").map_err(|err| IoError::Midi(err.to_string()))?;
    midi_in.ignore(Ignore::All);
    let ports = midi_in.ports();
    if ports.is_empty() {
        return Err(IoError::Midi("找不到可用的 MIDI 输入端口".to_string()));
    }

    let (selected, resolved_name) = if let Some(wanted) = requested {
        ports
            .into_iter()
            .find_map(|port| {
                let name = midi_in.port_name(&port).ok()?;
                (name == wanted).then_some((port, name))
            })
            .ok_or_else(|| IoError::Midi(format!("找不到指定名称的 MIDI 输入端口：{wanted}")))?
    } else {
        let Some(first) = ports.into_iter().next() else {
            return Err(IoError::Midi("找不到可用的 MIDI 输入端口".to_string()));
        };
        let name = midi_in
            .port_name(&first)
            .unwrap_or_else(|_| "unknown".to_string());
        (first, name)
    };

    let connection = midi_in
        .connect(
            &selected,
            "aurtrack-midi-input",
            move |_timestamp_us, message, ()| {
                if let Some(parsed) = parse_midi_bytes(message) {
                    on_message(parsed);
                }
            },
            (),
        )
        .map_err(|err| IoError::Midi(err.to_string()))?;

    Ok((resolved_name, connection))
}
