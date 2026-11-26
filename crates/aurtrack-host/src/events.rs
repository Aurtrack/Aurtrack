use aurtrack_core::{EventBuffer, NoteEvent, ProcessContext};
use clack_host::events::event_types::{
    NoteChokeEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent, TransportEvent, TransportFlags,
};
use clack_host::events::io::EventBuffer as ClapEventBuffer;
use clack_host::events::{EventFlags, EventHeader};
use clack_host::prelude::*;
use clack_host::utils::{BeatTime, SecondsTime};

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
