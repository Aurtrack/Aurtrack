use aurtrack_core::{EventBuffer, NoteEvent, ProcessContext};
use clack_host::events::event_types::{
    MidiEvent, NoteChokeEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent, TransportEvent,
    TransportFlags,
};
use clack_host::events::io::{EventBuffer as ClapEventBuffer, OutputEventBuffer, TryPushError};
use clack_host::events::spaces::CoreEventSpace;
use clack_host::events::{EventFlags, EventHeader, UnknownEvent};
use clack_host::prelude::*;
use clack_host::utils::{BeatTime, SecondsTime};

use crate::gui::{ParamFeedbackEvent, ParamFeedbackKind};

/// 将归一化 MIDI 控制变更（`0.0..=1.0`）编码为 3 字节 MIDI 1.0 消息。
#[inline]
fn encode_midi_cc(controller: u8, value: f32) -> [u8; 3] {
    let cc = controller & 0x7F;
    let val7 = if value.is_finite() {
        (value.clamp(0.0, 1.0) * 127.0).round() as u8
    } else {
        0
    };
    [0xB0, cc, val7.min(127)]
}

/// 将归一化弯音轮（`-1.0..=1.0`，`0.0` 对应中心 `8192`）编码为 3 字节 MIDI 1.0 消息。
#[inline]
fn encode_midi_pitch_bend(value: f32) -> [u8; 3] {
    let normalized = if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let scaled = if normalized < 0.0 {
        8192.0 + normalized * 8192.0
    } else {
        8192.0 + normalized * 8191.0
    };
    let raw = scaled.round().clamp(0.0, 16_383.0) as u16;
    let lsb = (raw & 0x7F) as u8;
    let msb = ((raw >> 7) & 0x7F) as u8;
    [0xE0, lsb, msb]
}

/// 将 Aurtrack 块事件零分配转换并按采样偏移升序填充到预分配的 CLAP 事件缓冲。
pub(crate) fn populate_clap_events(
    clap_events: &mut ClapEventBuffer,
    max_events: usize,
    events: &EventBuffer,
    frames: usize,
) {
    clap_events.clear();
    let max_offset = (frames.saturating_sub(1)) as u32;

    for note in events.notes() {
        if clap_events.len() as usize >= max_events {
            break;
        }
        let offset = note.sample_offset().min(max_offset);
        match *note {
            NoteEvent::NoteOn {
                note_id,
                pitch,
                velocity,
                ..
            } => {
                // CLAP 规范规定 `note_id` 合法范围为 `0..=i32::MAX`，负值表示通配符。
                let clap_note_id = note_id & (i32::MAX as u32);
                let pckn = Pckn::new(0_u16, 0_u16, u16::from(pitch.as_u8()), clap_note_id);
                let event = NoteOnEvent::new(offset, pckn, f64::from(velocity.as_f32()));
                clap_events.push(&event);
            },
            NoteEvent::NoteOff { note_id, pitch, .. } => {
                let clap_note_id = note_id & (i32::MAX as u32);
                let pckn = Pckn::new(0_u16, 0_u16, u16::from(pitch.as_u8()), clap_note_id);
                let event = NoteOffEvent::new(offset, pckn, 0.0);
                clap_events.push(&event);
            },
            NoteEvent::AllNotesOff { .. } => {
                let event = NoteChokeEvent::new(offset, Pckn::match_all());
                clap_events.push(&event);
            },
            NoteEvent::ControlChange {
                controller, value, ..
            } => {
                let event = MidiEvent::new(offset, 0_u16, encode_midi_cc(controller, value));
                clap_events.push(&event);
            },
            NoteEvent::PitchBend { value, .. } => {
                let event = MidiEvent::new(offset, 0_u16, encode_midi_pitch_bend(value));
                clap_events.push(&event);
            },
            _ => {},
        }
    }

    for param in events.params() {
        if clap_events.len() as usize >= max_events {
            break;
        }
        if !param.value.is_finite() {
            continue;
        }
        let Some(clap_id) = ClapId::from_raw(param.param_id) else {
            continue;
        };
        let offset = param.sample_offset.min(max_offset);
        let event = ParamValueEvent::new(offset, clap_id, Pckn::match_all(), param.value);
        clap_events.push(&event);
    }

    // CLAP 规范要求 `in_events` 严格按采样偏移单调非减；`sort()` 使用零分配不稳定排序。
    clap_events.sort();
}

/// 在 CLAP FFI 边界将 Aurtrack `Frame`/`Tempo` 上下文映射为栈上 `TransportEvent`。
pub(crate) fn build_transport_event(context: &ProcessContext) -> TransportEvent {
    let mut flags = TransportFlags::HAS_TEMPO
        | TransportFlags::HAS_BEATS_TIMELINE
        | TransportFlags::HAS_SECONDS_TIMELINE
        | TransportFlags::HAS_TIME_SIGNATURE;
    if context.is_playing {
        flags |= TransportFlags::IS_PLAYING;
    }

    let seconds = context.transport_frame.to_seconds(context.sample_rate);
    let tempo = context.tempo.as_f64();
    let beats = seconds * (tempo / 60.0);
    let bar_number = (beats / 4.0).floor() as i32;
    let bar_start = BeatTime::from_float(f64::from(bar_number) * 4.0);

    TransportEvent {
        header: EventHeader::<TransportEvent>::new_core(0, EventFlags::empty()),
        flags,
        song_pos_beats: BeatTime::from_float(beats),
        song_pos_seconds: SecondsTime::from_float(seconds),
        tempo,
        tempo_inc: 0.0,
        loop_start_beats: BeatTime::from_int(0),
        loop_end_beats: BeatTime::from_int(0),
        loop_start_seconds: SecondsTime::from_int(0),
        loop_end_seconds: SecondsTime::from_int(0),
        bar_start,
        bar_number,
        time_signature_numerator: 4,
        time_signature_denominator: 4,
    }
}

/// 严格限容的 CLAP 输出事件包装器：防止异常插件在音频线程内推入超量事件触发堆扩容。
pub(crate) struct BoundedOutputEvents<'a> {
    buffer: &'a mut ClapEventBuffer,
    max_events: usize,
}

impl<'a> BoundedOutputEvents<'a> {
    pub(crate) const fn new(buffer: &'a mut ClapEventBuffer, max_events: usize) -> Self {
        Self { buffer, max_events }
    }
}

impl OutputEventBuffer for BoundedOutputEvents<'_> {
    fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
        if self.buffer.len() as usize >= self.max_events
            || event.as_bytes().len() > size_of::<TransportEvent>()
        {
            return Err(TryPushError::new());
        }
        self.buffer.push(event);
        Ok(())
    }
}

/// 从单个 CLAP 核心输出事件提取参数值或手势反馈事件。
pub(crate) fn extract_param_feedback(event: &UnknownEvent) -> Option<ParamFeedbackEvent> {
    match event.as_core_event()? {
        CoreEventSpace::ParamValue(param) => {
            let value = param.value();
            if !value.is_finite() {
                return None;
            }
            Some(ParamFeedbackEvent {
                param_id: param.param_id()?.get(),
                value: Some(value),
                kind: ParamFeedbackKind::Value,
            })
        },
        CoreEventSpace::ParamGestureBegin(gesture) => Some(ParamFeedbackEvent {
            param_id: gesture.param_id()?.get(),
            value: None,
            kind: ParamFeedbackKind::GestureBegin,
        }),
        CoreEventSpace::ParamGestureEnd(gesture) => Some(ParamFeedbackEvent {
            param_id: gesture.param_id()?.get(),
            value: None,
            kind: ParamFeedbackKind::GestureEnd,
        }),
        _ => None,
    }
}

/// 将本块插件输出的参数事件无锁推入环形队列；队列满时静默丢弃，绝不阻塞或分配堆内存。
pub(crate) fn forward_param_feedback(
    output_events: &ClapEventBuffer,
    producer: &mut rtrb::Producer<ParamFeedbackEvent>,
) {
    for event in output_events {
        if let Some(feedback) = extract_param_feedback(event) {
            let _ = producer.push(feedback);
        }
    }
}

#[cfg(test)]
mod tests {
    use clack_host::events::event_types::{ParamGestureBeginEvent, ParamGestureEndEvent};

    use super::*;

    #[test]
    fn extracts_and_forwards_param_feedback_without_blocking_when_full() {
        let mut raw = ClapEventBuffer::with_capacity(8);
        {
            let mut bounded = BoundedOutputEvents::new(&mut raw, 4);
            let mut out = OutputEvents::from_buffer(&mut bounded);
            assert!(
                out.try_push(ParamGestureBeginEvent::new(0, ClapId::new(3)))
                    .is_ok()
            );
            assert!(
                out.try_push(ParamValueEvent::new(
                    1,
                    ClapId::new(3),
                    Pckn::match_all(),
                    0.75
                ))
                .is_ok()
            );
            assert!(
                out.try_push(ParamValueEvent::new(
                    2,
                    ClapId::new(3),
                    Pckn::match_all(),
                    f64::NAN
                ))
                .is_ok()
            );
            assert!(
                out.try_push(ParamGestureEndEvent::new(3, ClapId::new(3)))
                    .is_ok()
            );
            // 超过限容 4 时拒绝写入，避免音频线程扩容。
            assert!(
                out.try_push(ParamGestureEndEvent::new(4, ClapId::new(3)))
                    .is_err()
            );
        }

        let (mut producer, mut consumer) = rtrb::RingBuffer::new(2);
        forward_param_feedback(&raw, &mut producer);

        let first = consumer.pop().ok();
        let second = consumer.pop().ok();
        let third = consumer.pop().ok();
        assert_eq!(
            first,
            Some(ParamFeedbackEvent {
                param_id: 3,
                value: None,
                kind: ParamFeedbackKind::GestureBegin,
            })
        );
        assert_eq!(
            second,
            Some(ParamFeedbackEvent {
                param_id: 3,
                value: Some(0.75),
                kind: ParamFeedbackKind::Value,
            })
        );
        // 队列容量为 2，第 3 条有效事件静默丢弃而不阻塞。
        assert_eq!(third, None);
    }

    #[test]
    fn populates_midi_cc_and_pitch_bend_clap_events() {
        let mut events = EventBuffer::with_capacity(8, 0);
        // 刻意乱序写入以验证排序与采样偏移钳制。
        assert!(events.push_note(NoteEvent::PitchBend {
            sample_offset: 20,
            value: 1.0,
        }));
        assert!(events.push_note(NoteEvent::ControlChange {
            sample_offset: 4,
            controller: 64,
            value: 1.0,
        }));
        assert!(events.push_note(NoteEvent::PitchBend {
            sample_offset: 12,
            value: -1.0,
        }));
        assert!(events.push_note(NoteEvent::PitchBend {
            sample_offset: 8,
            value: 0.0,
        }));
        assert!(events.push_note(NoteEvent::ControlChange {
            sample_offset: 28,
            controller: 0x80 | 1,
            value: f32::NAN,
        }));
        assert!(events.push_note(NoteEvent::PitchBend {
            sample_offset: 99,
            value: f32::NAN,
        }));

        let mut clap_events = ClapEventBuffer::with_capacity(16);
        populate_clap_events(&mut clap_events, 16, &events, 64);

        let decoded: Vec<(u32, u16, [u8; 3])> = clap_events
            .iter()
            .map(|event| match event.as_core_event() {
                Some(CoreEventSpace::Midi(midi)) => {
                    (midi.header().time(), midi.port_index(), midi.data())
                },
                other => panic!("预期 CLAP MidiEvent，实际得到：{other:?}"),
            })
            .collect();

        assert_eq!(
            decoded,
            vec![
                (4, 0, [0xB0, 64, 127]),
                (8, 0, [0xE0, 0x00, 0x40]),
                (12, 0, [0xE0, 0x00, 0x00]),
                (20, 0, [0xE0, 0x7F, 0x7F]),
                (28, 0, [0xB0, 1, 0]),
                (63, 0, [0xE0, 0x00, 0x40]),
            ]
        );
    }
}
