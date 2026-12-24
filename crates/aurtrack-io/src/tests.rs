use std::sync::atomic::{AtomicU32, Ordering};

use aurtrack_core::{MidiPitch, Velocity};
use rtrb::RingBuffer;

use crate::format::{InputMeters, push_interleaved_to_stereo, update_atomic_peak};
use crate::input::{AudioInputHandle, InputConfig};
use crate::midi::{MidiInputHandle, MidiMessage, parse_midi_bytes};

fn pitch(value: u8) -> MidiPitch {
    let Ok(p) = MidiPitch::new(value) else {
        panic!("测试音高越界：{value}");
    };
    p
}

fn drain_all(consumer: &mut rtrb::Consumer<f32>) -> Vec<f32> {
    let mut out = Vec::new();
    while let Ok(sample) = consumer.pop() {
        out.push(sample);
    }
    out
}

fn read_peak(slot: &AtomicU32) -> f32 {
    f32::from_bits(slot.load(Ordering::Relaxed))
}

#[test]
fn handles_are_send_and_default_config_is_eight_seconds() {
    fn assert_send<T: Send>() {}
    assert_send::<AudioInputHandle>();
    assert_send::<MidiInputHandle>();

    let config = InputConfig::default();
    assert!(config.device_name.is_none());
    assert_eq!(config.ring_capacity_frames, 48_000 * 8);

    let custom = InputConfig::default_device()
        .with_device_name("Mic")
        .with_ring_capacity_frames(1024);
    assert_eq!(custom.device_name.as_deref(), Some("Mic"));
    assert_eq!(custom.ring_capacity_frames, 1024);
}

#[test]
fn parses_note_on_note_off_and_zero_velocity_note_off() {
    let Some(MidiMessage::NoteOn {
        channel,
        pitch: note_pitch,
        velocity,
    }) = parse_midi_bytes(&[0x90, 60, 127])
    else {
        panic!("预期解析为 NoteOn");
    };
    assert_eq!(channel, 0);
    assert_eq!(note_pitch, MidiPitch::C4);
    assert!((velocity.as_f32() - Velocity::new(1.0).as_f32()).abs() < 1e-6);

    let Some(MidiMessage::NoteOn {
        channel,
        pitch: note_pitch,
        velocity,
    }) = parse_midi_bytes(&[0x92, 69, 64])
    else {
        panic!("预期解析为 NoteOn");
    };
    assert_eq!(channel, 2);
    assert_eq!(note_pitch, MidiPitch::A4);
    assert!((velocity.as_f32() - (64.0 / 127.0)).abs() < 1e-6);

    assert_eq!(
        parse_midi_bytes(&[0x95, 60, 0]),
        Some(MidiMessage::NoteOff {
            channel: 5,
            pitch: MidiPitch::C4,
        })
    );
    assert_eq!(
        parse_midi_bytes(&[0x8F, 72, 100]),
        Some(MidiMessage::NoteOff {
            channel: 15,
            pitch: pitch(72),
        })
    );
}

#[test]
fn parses_control_change_all_notes_off_and_all_channels() {
    let Some(MidiMessage::ControlChange {
        channel,
        controller,
        value,
    }) = parse_midi_bytes(&[0xB0, 64, 127])
    else {
        panic!("预期解析为 ControlChange");
    };
    assert_eq!(channel, 0);
    assert_eq!(controller, 64);
    assert!((value - 1.0).abs() < 1e-6);

    let Some(MidiMessage::ControlChange {
        channel,
        controller,
        value,
    }) = parse_midi_bytes(&[0xBF, 1, 0])
    else {
        panic!("预期解析为 ControlChange");
    };
    assert_eq!(channel, 15);
    assert_eq!(controller, 1);
    assert!(value.abs() < 1e-6);

    assert_eq!(
        parse_midi_bytes(&[0xB3, 120, 0]),
        Some(MidiMessage::AllNotesOff { channel: 3 })
    );
    assert_eq!(
        parse_midi_bytes(&[0xBE, 123, 0]),
        Some(MidiMessage::AllNotesOff { channel: 14 })
    );

    for ch in 0..16_u8 {
        assert_eq!(
            parse_midi_bytes(&[0x80 | ch, ch * 4, 0]),
            Some(MidiMessage::NoteOff {
                channel: ch,
                pitch: pitch(ch * 4),
            })
        );
    }
}

#[test]
fn parses_pitch_bend_extremes_center_and_channels() {
    let Some(MidiMessage::PitchBend { channel, value }) = parse_midi_bytes(&[0xE0, 0x00, 0x40])
    else {
        panic!("预期解析为中心 PitchBend");
    };
    assert_eq!(channel, 0);
    assert!(value.abs() < 1e-6);

    let Some(MidiMessage::PitchBend { channel, value }) = parse_midi_bytes(&[0xE4, 0x00, 0x00])
    else {
        panic!("预期解析为最小 PitchBend");
    };
    assert_eq!(channel, 4);
    assert!((value + 1.0).abs() < 1e-6);

    let Some(MidiMessage::PitchBend { channel, value }) = parse_midi_bytes(&[0xEF, 0x7F, 0x7F])
    else {
        panic!("预期解析为最大 PitchBend");
    };
    assert_eq!(channel, 15);
    assert!((value - 1.0).abs() < 1e-6);

    let Some(MidiMessage::PitchBend { channel, value }) = parse_midi_bytes(&[0xE2, 0x00, 0x20])
    else {
        panic!("预期解析为 -0.5 PitchBend");
    };
    assert_eq!(channel, 2);
    assert!((value + 0.5).abs() < 1e-6);
}

#[test]
fn masks_high_bit_on_midi_data_bytes() {
    assert_eq!(
        parse_midi_bytes(&[0x81, 0x80 | 0x3C, 0xFF]),
        Some(MidiMessage::NoteOff {
            channel: 1,
            pitch: MidiPitch::C4,
        })
    );
    assert_eq!(
        parse_midi_bytes(&[0x91, 0xFF, 0x80]),
        Some(MidiMessage::NoteOff {
            channel: 1,
            pitch: pitch(127),
        })
    );
    let Some(MidiMessage::ControlChange {
        channel,
        controller,
        value,
    }) = parse_midi_bytes(&[0xB1, 0x80 | 0x40, 0x80 | 0x63])
    else {
        panic!("预期掩码后解析为 ControlChange");
    };
    assert_eq!(channel, 1);
    assert_eq!(controller, 64);
    assert!((value - (99.0 / 127.0)).abs() < 1e-6);

    let Some(MidiMessage::PitchBend { channel, value }) = parse_midi_bytes(&[0xE3, 0xFF, 0xFF])
    else {
        panic!("预期掩码后解析为 PitchBend");
    };
    assert_eq!(channel, 3);
    assert!((value - 1.0).abs() < 1e-6);
}

#[test]
fn ignores_sysex_realtime_unsupported_and_truncated_packets() {
    assert_eq!(parse_midi_bytes(&[]), None);
    assert_eq!(parse_midi_bytes(&[0x90]), None);
    assert_eq!(parse_midi_bytes(&[0x90, 60]), None);
    assert_eq!(parse_midi_bytes(&[0xE0, 0x00]), None);
    assert_eq!(parse_midi_bytes(&[0xF8]), None);
    assert_eq!(parse_midi_bytes(&[0xFE]), None);
    assert_eq!(
        parse_midi_bytes(&[0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7]),
        None
    );
    assert_eq!(parse_midi_bytes(&[0xC0, 12, 0]), None);
    assert_eq!(parse_midi_bytes(&[0xD0, 64, 0]), None);
    assert_eq!(parse_midi_bytes(&[0x3C, 0x40, 0x00]), None);
}

#[test]
fn duplicates_mono_and_keeps_first_two_channels_of_multichannel() {
    let (mut producer, mut consumer) = RingBuffer::<f32>::new(16);
    let meters = InputMeters::default();

    push_interleaved_to_stereo(&[0.25_f32, -0.75], 1, &mut producer, &meters);
    assert_eq!(meters.dropped_frames.load(Ordering::Relaxed), 0);
    assert_eq!(drain_all(&mut consumer), vec![0.25, 0.25, -0.75, -0.75]);
    assert!((read_peak(&meters.peak_left) - 0.75).abs() < 1e-6);
    assert!((read_peak(&meters.peak_right) - 0.75).abs() < 1e-6);

    meters.peak_left.store(0, Ordering::Relaxed);
    meters.peak_right.store(0, Ordering::Relaxed);
    let quad = [0.1_f32, -0.6, 0.99, -0.99, -0.8, 0.2, 0.95, 0.95];
    push_interleaved_to_stereo(&quad, 4, &mut producer, &meters);
    assert_eq!(drain_all(&mut consumer), vec![0.1, -0.6, -0.8, 0.2]);
    assert!((read_peak(&meters.peak_left) - 0.8).abs() < 1e-6);
    assert!((read_peak(&meters.peak_right) - 0.6).abs() < 1e-6);
}

#[test]
fn converts_i16_u16_counts_drops_and_sanitizes_non_finite() {
    let (mut producer, mut consumer) = RingBuffer::<f32>::new(4);
    let meters = InputMeters::default();

    let i16_frames = [i16::MAX, i16::MIN, 0, 16_384, -16_384, 8_192];
    push_interleaved_to_stereo(&i16_frames, 2, &mut producer, &meters);
    assert_eq!(meters.dropped_frames.load(Ordering::Relaxed), 1);
    let out = drain_all(&mut consumer);
    assert_eq!(out.len(), 4);
    assert!((out[0] - 1.0).abs() < 1e-4);
    assert!((out[1] + 1.0).abs() < 1e-4);
    assert!(out[2].abs() < 1e-6);
    assert!((out[3] - 0.5).abs() < 1e-4);

    let (mut u16_prod, mut u16_cons) = RingBuffer::<f32>::new(4);
    push_interleaved_to_stereo(&[u16::MAX, 0_u16], 2, &mut u16_prod, &meters);
    let u16_out = drain_all(&mut u16_cons);
    assert!((u16_out[0] - 1.0).abs() < 1e-4);
    assert!((u16_out[1] + 1.0).abs() < 1e-4);

    let (mut nan_prod, mut nan_cons) = RingBuffer::<f32>::new(4);
    let nan_meters = InputMeters::default();
    push_interleaved_to_stereo(&[f32::NAN, f32::INFINITY], 2, &mut nan_prod, &nan_meters);
    assert_eq!(drain_all(&mut nan_cons), vec![0.0, 0.0]);
    assert_eq!(read_peak(&nan_meters.peak_left), 0.0);

    // 奇数槽位不得写入半帧破坏交错对齐，0 声道必须安全空操作。
    let (mut odd_prod, mut odd_cons) = RingBuffer::<f32>::new(3);
    let odd_meters = InputMeters::default();
    push_interleaved_to_stereo(&[0.5_f32, -0.5, 0.2, 0.2], 2, &mut odd_prod, &odd_meters);
    assert_eq!(odd_meters.dropped_frames.load(Ordering::Relaxed), 1);
    assert_eq!(drain_all(&mut odd_cons), vec![0.5, -0.5]);
    push_interleaved_to_stereo(&[0.5_f32], 0, &mut odd_prod, &odd_meters);
    assert_eq!(odd_meters.dropped_frames.load(Ordering::Relaxed), 1);
}

#[test]
fn atomic_peak_keeps_maximum_and_ignores_non_finite() {
    let slot = AtomicU32::new(0);
    update_atomic_peak(&slot, 0.0);
    update_atomic_peak(&slot, -0.0);
    assert_eq!(read_peak(&slot), 0.0);

    update_atomic_peak(&slot, -0.35);
    assert!((read_peak(&slot) - 0.35).abs() < 1e-6);

    update_atomic_peak(&slot, 0.2);
    assert!((read_peak(&slot) - 0.35).abs() < 1e-6);

    update_atomic_peak(&slot, f32::NAN);
    update_atomic_peak(&slot, f32::INFINITY);
    update_atomic_peak(&slot, f32::NEG_INFINITY);
    assert!((read_peak(&slot) - 0.35).abs() < 1e-6);

    update_atomic_peak(&slot, -0.92);
    assert!((read_peak(&slot) - 0.92).abs() < 1e-6);
    assert!((f32::from_bits(slot.swap(0, Ordering::AcqRel)) - 0.92).abs() < 1e-6);
    assert_eq!(read_peak(&slot), 0.0);
}
