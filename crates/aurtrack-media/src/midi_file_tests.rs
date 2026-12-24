use aurtrack_core::{MidiPitch, TICKS_PER_QUARTER, Tempo, Tick, TimeSignature, Velocity};
use midly::num::{u4, u7, u15, u24, u28};
use midly::{
    Format, Fps, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
};

use super::{
    MAX_MIDI_FILE_BYTES, MidiFileExpression, MidiFileExpressionKind, MidiFileNote, MidiFileTrack,
    export_midi_bytes, import_midi_bytes,
};
use crate::MediaError;

fn write_smf(smf: &Smf<'_>) -> Result<Vec<u8>, MediaError> {
    let mut buf = Vec::new();
    smf.write_std(&mut buf)?;
    Ok(buf)
}

#[test]
fn round_trip_multitrack_type1_preserves_tempo_meter_and_notes() -> Result<(), MediaError> {
    let meters = [
        TimeSignature::new(3, 4)?,
        TimeSignature::new(4, 4)?,
        TimeSignature::new(6, 8)?,
    ];
    let tempo = Tempo::new(128.0)?;
    let tracks = vec![
        MidiFileTrack::new(
            "主旋律 Piano",
            vec![
                MidiFileNote::new(MidiPitch::C4, Tick(0), Tick(960), Velocity::new(0.8)),
                MidiFileNote::new(
                    MidiPitch::new(64)?,
                    Tick(960),
                    Tick(480),
                    Velocity::new(1.0),
                ),
                MidiFileNote::new(
                    MidiPitch::new(67)?,
                    Tick(1_440),
                    Tick(1_920),
                    Velocity::new(0.35),
                ),
            ],
        ),
        MidiFileTrack::new(
            "Bass",
            vec![MidiFileNote::new(
                MidiPitch::new(36)?,
                Tick(0),
                Tick(3_840),
                Velocity::new(0.6),
            )],
        ),
    ];

    for time_sig in meters {
        let bytes = export_midi_bytes(&tracks, tempo, time_sig)?;
        let imported = import_midi_bytes(&bytes)?;

        assert_eq!(imported.source_ppq, TICKS_PER_QUARTER as u16);
        assert_eq!(imported.tempo_bpm, Some(128.0));
        assert_eq!(imported.time_signature, Some(time_sig));
        assert_eq!(imported.tracks.len(), 2);

        for (expected_track, actual_track) in tracks.iter().zip(&imported.tracks) {
            assert_eq!(actual_track.name, expected_track.name);
            assert_eq!(actual_track.notes.len(), expected_track.notes.len());
            for (expected, actual) in expected_track.notes.iter().zip(&actual_track.notes) {
                assert_eq!(actual.pitch, expected.pitch);
                assert_eq!(actual.start_tick, expected.start_tick);
                assert_eq!(actual.duration_tick, expected.duration_tick);
                let vel_diff = (actual.velocity.as_f32() - expected.velocity.as_f32()).abs();
                assert!(
                    vel_diff <= 1.0 / 127.0 + 1e-6,
                    "力度误差超出 1/127: {vel_diff}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn export_orders_note_off_before_note_on_for_back_to_back_notes() -> Result<(), MediaError> {
    let track = MidiFileTrack::new(
        "Lead",
        vec![
            MidiFileNote::new(MidiPitch::A4, Tick(0), Tick(960), Velocity::new(0.9)),
            MidiFileNote::new(MidiPitch::A4, Tick(960), Tick(960), Velocity::new(0.5)),
            MidiFileNote::new(MidiPitch::A4, Tick(1_920), Tick(480), Velocity::new(0.75)),
        ],
    );

    let bytes = export_midi_bytes(
        std::slice::from_ref(&track),
        Tempo::DEFAULT,
        TimeSignature::default(),
    )?;
    let smf = Smf::parse(&bytes).map_err(|err| MediaError::Midi(err.to_string()))?;
    assert_eq!(smf.tracks.len(), 2);

    let mut note_events = Vec::new();
    let mut abs_tick = 0_u64;
    for event in &smf.tracks[1] {
        abs_tick += u64::from(event.delta.as_int());
        if let TrackEventKind::Midi { message, .. } = event.kind {
            match message {
                MidiMessage::NoteOn { key, .. } => note_events.push((abs_tick, true, key.as_int())),
                MidiMessage::NoteOff { key, .. } => {
                    note_events.push((abs_tick, false, key.as_int()));
                },
                _ => {},
            }
        }
    }
    assert_eq!(
        note_events,
        vec![
            (0, true, 69),
            (960, false, 69),
            (960, true, 69),
            (1_920, false, 69),
            (1_920, true, 69),
            (2_400, false, 69),
        ]
    );

    let imported = import_midi_bytes(&bytes)?;
    assert_eq!(imported.tracks.len(), 1);
    assert_eq!(imported.tracks[0].notes.len(), 3);
    for (expected, actual) in track.notes.iter().zip(&imported.tracks[0].notes) {
        assert_eq!(actual.start_tick, expected.start_tick);
        assert_eq!(actual.duration_tick, expected.duration_tick);
        assert_eq!(actual.pitch, expected.pitch);
    }
    Ok(())
}

#[test]
fn import_type0_rescales_ppq_handles_vel_zero_and_closes_held_notes() -> Result<(), MediaError> {
    let ch0 = u4::new(0);
    let ch1 = u4::new(1);
    let mut smf = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Metrical(u15::new(480)),
    ));
    smf.tracks.push(vec![
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(600_000))),
        },
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Midi {
                channel: ch0,
                message: MidiMessage::NoteOn {
                    key: u7::new(60),
                    vel: u7::new(100),
                },
            },
        },
        // 另一通道上的相同音高应保持独立配对。
        TrackEvent {
            delta: u28::new(120),
            kind: TrackEventKind::Midi {
                channel: ch1,
                message: MidiMessage::NoteOn {
                    key: u7::new(60),
                    vel: u7::new(80),
                },
            },
        },
        // NoteOn vel=0 作为 NoteOff 结束 ch0 的 C4（总计 240 source ticks -> 480 ticks）。
        TrackEvent {
            delta: u28::new(120),
            kind: TrackEventKind::Midi {
                channel: ch0,
                message: MidiMessage::NoteOn {
                    key: u7::new(60),
                    vel: u7::new(0),
                },
            },
        },
        // 重复触发 ch1 的 C4，应先闭合前一个音符（120..360 -> 240..720）。
        TrackEvent {
            delta: u28::new(120),
            kind: TrackEventKind::Midi {
                channel: ch1,
                message: MidiMessage::NoteOn {
                    key: u7::new(60),
                    vel: u7::new(127),
                },
            },
        },
        // 未发送 NoteOff 的音符在 EndOfTrack（600 source ticks -> 1200 ticks）处闭合。
        TrackEvent {
            delta: u28::new(240),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        },
    ]);

    let bytes = write_smf(&smf)?;
    let imported = import_midi_bytes(&bytes)?;
    assert_eq!(imported.source_ppq, 480);
    assert_eq!(imported.tempo_bpm, Some(100.0));
    assert_eq!(imported.tracks.len(), 1);
    assert_eq!(imported.tracks[0].name, "MIDI 轨道 1");

    let notes = &imported.tracks[0].notes;
    assert_eq!(notes.len(), 3);
    assert_eq!(
        (notes[0].start_tick, notes[0].duration_tick),
        (Tick(0), Tick(480))
    );
    assert!((notes[0].velocity.as_f32() - 100.0 / 127.0).abs() < 1e-6);
    assert_eq!(
        (notes[1].start_tick, notes[1].duration_tick),
        (Tick(240), Tick(480))
    );
    assert!((notes[1].velocity.as_f32() - 80.0 / 127.0).abs() < 1e-6);
    assert_eq!(
        (notes[2].start_tick, notes[2].duration_tick),
        (Tick(720), Tick(480))
    );
    assert!((notes[2].velocity.as_f32() - 1.0).abs() < 1e-6);
    Ok(())
}

#[test]
fn omits_empty_tracks_clamps_tempo_and_guards_zero_velocity_and_duration() -> Result<(), MediaError>
{
    let empty_and_unnamed = vec![
        MidiFileTrack::new("Empty", Vec::new()),
        MidiFileTrack::new(
            "   ",
            vec![MidiFileNote::new(
                MidiPitch::C4,
                Tick(0),
                Tick(0),
                Velocity::new(0.0),
            )],
        ),
    ];
    let bytes = export_midi_bytes(&empty_and_unnamed, Tempo::DEFAULT, TimeSignature::default())?;
    let imported = import_midi_bytes(&bytes)?;
    assert_eq!(imported.tracks.len(), 1);
    assert_eq!(imported.tracks[0].name, "MIDI 轨道 1");
    assert_eq!(imported.tracks[0].notes[0].duration_tick, Tick(1));
    assert!((imported.tracks[0].notes[0].velocity.as_f32() - 1.0 / 127.0).abs() < 1e-6);

    // 极端速度应被钳制到 Tempo::MIN_BPM..=Tempo::MAX_BPM。
    let mut slow = Smf::new(Header::new(
        Format::Parallel,
        Timing::Metrical(u15::new(960)),
    ));
    slow.tracks.push(vec![
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(6_000_000))),
        },
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        },
    ]);
    assert_eq!(
        import_midi_bytes(&write_smf(&slow)?)?.tempo_bpm,
        Some(Tempo::MIN_BPM)
    );

    let mut fast = Smf::new(Header::new(
        Format::Parallel,
        Timing::Metrical(u15::new(960)),
    ));
    fast.tracks.push(vec![
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(10_000))),
        },
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        },
    ]);
    assert_eq!(
        import_midi_bytes(&write_smf(&fast)?)?.tempo_bpm,
        Some(Tempo::MAX_BPM)
    );
    Ok(())
}

#[test]
fn rejects_malformed_smpte_type2_zero_ppq_oversized_and_negative_tick() -> Result<(), MediaError> {
    assert!(import_midi_bytes(&[]).is_err());
    assert!(import_midi_bytes(b"not a midi file").is_err());

    let oversized = vec![0_u8; MAX_MIDI_FILE_BYTES + 1];
    assert!(import_midi_bytes(&oversized).is_err());

    let smpte = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Timecode(Fps::Fps25, 40),
    ));
    let smpte_err = import_midi_bytes(&write_smf(&smpte)?);
    assert!(smpte_err.is_err());

    let type2 = Smf::new(Header::new(
        Format::Sequential,
        Timing::Metrical(u15::new(480)),
    ));
    let type2_err = import_midi_bytes(&write_smf(&type2)?);
    assert!(type2_err.is_err());

    // 构造合法 MThd 但 PPQ = 0 的原始字节流。
    let mut zero_ppq = Vec::new();
    zero_ppq.extend_from_slice(b"MThd");
    zero_ppq.extend_from_slice(&6_u32.to_be_bytes());
    zero_ppq.extend_from_slice(&0_u16.to_be_bytes());
    zero_ppq.extend_from_slice(&0_u16.to_be_bytes());
    zero_ppq.extend_from_slice(&0_u16.to_be_bytes());
    assert!(import_midi_bytes(&zero_ppq).is_err());

    let negative_track = MidiFileTrack::new(
        "Bad",
        vec![MidiFileNote::new(
            MidiPitch::C4,
            Tick(-1),
            Tick(480),
            Velocity::new(0.8),
        )],
    );
    assert!(
        export_midi_bytes(&[negative_track], Tempo::DEFAULT, TimeSignature::default()).is_err()
    );

    let negative_cc_track = MidiFileTrack::new("Bad CC", Vec::new())
        .with_cc_events(vec![MidiFileExpression::cc(Tick(-5), 64, 1.0)]);
    assert!(
        export_midi_bytes(
            &[negative_cc_track],
            Tempo::DEFAULT,
            TimeSignature::default()
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn round_trip_cc_and_pitch_bend_preserves_values_and_same_tick_order() -> Result<(), MediaError> {
    let cc_events = vec![
        MidiFileExpression::cc(Tick(0), 64, 1.0),
        MidiFileExpression::pitch_bend(Tick(0), -1.0),
        MidiFileExpression::cc(Tick(480), 1, 0.5),
        MidiFileExpression::pitch_bend(Tick(960), 0.0),
        MidiFileExpression::cc(Tick(960), 64, 0.0),
        MidiFileExpression::pitch_bend(Tick(1_440), 1.0),
    ];
    let track = MidiFileTrack::new(
        "Expressive Lead",
        vec![
            MidiFileNote::new(MidiPitch::C4, Tick(0), Tick(960), Velocity::new(0.85)),
            MidiFileNote::new(MidiPitch::C4, Tick(960), Tick(960), Velocity::new(0.75)),
        ],
    )
    .with_cc_events(cc_events.clone());

    let bytes = export_midi_bytes(
        std::slice::from_ref(&track),
        Tempo::DEFAULT,
        TimeSignature::default(),
    )?;

    // 验证同一刻事件顺序：NoteOff -> CC/PitchBend -> NoteOn。
    let smf = Smf::parse(&bytes).map_err(|err| MediaError::Midi(err.to_string()))?;
    let mut abs_tick = 0_u64;
    let mut order_at_960 = Vec::new();
    for event in &smf.tracks[1] {
        abs_tick += u64::from(event.delta.as_int());
        if abs_tick == 960
            && let TrackEventKind::Midi { message, .. } = event.kind
        {
            let tag = match message {
                MidiMessage::NoteOff { .. } => "off",
                MidiMessage::Controller { .. } => "cc",
                MidiMessage::PitchBend { .. } => "pb",
                MidiMessage::NoteOn { .. } => "on",
                _ => "other",
            };
            order_at_960.push(tag);
        }
    }
    assert_eq!(order_at_960, vec!["off", "pb", "cc", "on"]);

    let imported = import_midi_bytes(&bytes)?;
    assert_eq!(imported.tracks.len(), 1);
    let actual_cc = &imported.tracks[0].cc_events;
    assert_eq!(actual_cc.len(), cc_events.len());
    for (expected, actual) in cc_events.iter().zip(actual_cc) {
        assert_eq!(actual.tick, expected.tick);
        assert_eq!(actual.kind, expected.kind);
        let tol = match expected.kind {
            MidiFileExpressionKind::Cc { .. } => 1.0 / 127.0 + 1e-6,
            MidiFileExpressionKind::PitchBend => 1e-4,
        };
        let diff = (actual.value - expected.value).abs();
        assert!(diff <= tol, "表情值误差超出阈值 {tol}: {diff}");
    }
    // 精确验证弯音轮端点 -1.0 / 0.0 / +1.0 与延音踏板 1.0 / 0.0 无偏置。
    assert_eq!(actual_cc[0].value, 1.0);
    assert_eq!(actual_cc[1].value, -1.0);
    assert_eq!(actual_cc[3].value, 0.0);
    assert_eq!(actual_cc[4].value, 0.0);
    assert_eq!(actual_cc[5].value, 1.0);
    Ok(())
}

#[test]
fn preserves_cc_only_track_on_round_trip() -> Result<(), MediaError> {
    let cc_only = MidiFileTrack::new("Mod Automation", Vec::new()).with_cc_events(vec![
        MidiFileExpression::cc(Tick(0), 1, 0.0),
        MidiFileExpression::cc(Tick(960), 1, 1.0),
    ]);
    let bytes = export_midi_bytes(&[cc_only], Tempo::DEFAULT, TimeSignature::default())?;
    let imported = import_midi_bytes(&bytes)?;
    assert_eq!(imported.tracks.len(), 1);
    assert_eq!(imported.tracks[0].name, "Mod Automation");
    assert_eq!(imported.tracks[0].notes.len(), 0);
    assert_eq!(imported.tracks[0].cc_events.len(), 2);
    assert_eq!(
        imported.tracks[0].cc_events[1].kind,
        MidiFileExpressionKind::Cc { controller: 1 }
    );
    assert_eq!(imported.tracks[0].cc_events[1].value, 1.0);
    Ok(())
}
