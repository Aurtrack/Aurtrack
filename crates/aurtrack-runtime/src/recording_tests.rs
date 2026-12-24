use std::time::{Duration, Instant};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{DEFAULT_BLOCK_SIZE, MidiPitch, StereoBlock, Tick, TrackId, Velocity};
use aurtrack_doc::{Clip, ClipContent};
use aurtrack_engine::DEFAULT_METRONOME_GAIN;
use serde_json::{Value, json};

use crate::recording_commit::MIN_RECORDED_NOTE_TICKS;
use crate::{RecordingPhase, RuntimeConfig, RuntimeSession};

pub(crate) fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("{ctx}：{err}"),
    }
}

pub(crate) fn must_some<T>(option: Option<T>, ctx: &str) -> T {
    match option {
        Some(value) => value,
        None => panic!("{ctx}"),
    }
}

fn exec_ok(session: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(
        session.execute(CommandRequest::new(cmd, args)),
        &format!("执行命令 {cmd} 失败"),
    )
}

fn session_with_midi_track() -> (RuntimeSession, TrackId) {
    let mut session = must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建无头会话失败",
    );
    exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "RecTest", "length_bars": 4 }),
    );
    exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-midi", "name": "Keys", "kind": "midi" }),
    );
    let track_id = must_ok(TrackId::new("trk-midi"), "构造轨道 ID 失败");
    (session, track_id)
}

fn advance_blocks(session: &mut RuntimeSession, blocks: usize) {
    let mut block = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    for _ in 0..blocks {
        must_ok(
            session.process_headless_block(block.as_slice_mut()),
            "驱动无头渲染块失败",
        );
    }
}

fn past_instant() -> Instant {
    Instant::now()
        .checked_sub(Duration::from_millis(1))
        .unwrap_or_else(Instant::now)
}

#[test]
fn metronome_set_updates_clamps_and_respects_dry_run() {
    let (mut session, _) = session_with_midi_track();
    let initial = session.recording_status();
    assert!(!initial.metronome_enabled);
    assert!((initial.metronome_gain - DEFAULT_METRONOME_GAIN).abs() < 1e-6);

    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::TRANSPORT_METRONOME_SET,
                json!({ "enabled": true, "gain": 2.5 }),
            )
            .with_dry_run(true),
        ),
        "节拍器 dry_run 失败",
    );
    assert!(dry.dry_run);
    assert_eq!(dry.data["enabled"], true);
    assert_eq!(dry.data["gain"], 1.0);
    assert!(!session.recording_status().metronome_enabled);

    let high = exec_ok(
        &mut session,
        cmd_ids::TRANSPORT_METRONOME_SET,
        json!({ "enabled": true, "gain": 3.0 }),
    );
    assert_eq!(high.data["enabled"], true);
    assert_eq!(high.data["gain"], 1.0);

    let low = exec_ok(
        &mut session,
        cmd_ids::TRANSPORT_METRONOME_SET,
        json!({ "gain": -0.5 }),
    );
    assert_eq!(low.data["enabled"], true);
    assert_eq!(low.data["gain"], 0.0);

    let (enabled_nan, gain_nan) = must_ok(
        session.set_metronome(Some(false), Some(f32::NAN)),
        "NaN 增益钳位失败",
    );
    assert!(!enabled_nan);
    assert_eq!(gain_nan, 0.0);
}

#[test]
fn midi_recording_end_to_end_and_single_undo() {
    let (mut session, track_id) = session_with_midi_track();
    exec_ok(
        &mut session,
        cmd_ids::TRANSPORT_SEEK,
        json!({ "tick": 960 }),
    );

    let dry_start = must_ok(
        session.execute(
            CommandRequest::new(cmd_ids::RECORD_START, json!({ "track_id": "trk-midi" }))
                .with_dry_run(true),
        ),
        "record.start dry_run 失败",
    );
    assert_eq!(dry_start.data["phase"], "recording");
    assert_eq!(session.recording_status().phase, RecordingPhase::Idle);

    let started = exec_ok(
        &mut session,
        cmd_ids::RECORD_START,
        json!({ "track_id": "trk-midi", "count_in_bars": 0 }),
    );
    assert_eq!(started.data["phase"], "recording");
    assert_eq!(started.data["armed_track_id"], "trk-midi");

    let e4 = must_ok(MidiPitch::new(64), "E4 音高");
    let g4 = must_ok(MidiPitch::new(67), "G4 音高");
    let vel = Velocity::new(0.85);

    must_ok(
        session.audition_note(&track_id, MidiPitch::C4, vel, true),
        "C4 on",
    );
    advance_blocks(&mut session, 100);
    must_ok(
        session.audition_note(&track_id, MidiPitch::C4, vel, false),
        "C4 off",
    );

    must_ok(session.audition_note(&track_id, e4, vel, true), "E4 on");
    advance_blocks(&mut session, 100);
    must_ok(session.audition_note(&track_id, e4, vel, false), "E4 off");

    // 故意保持 G4 未松开，验证 record.stop 自动收尾。
    must_ok(session.audition_note(&track_id, g4, vel, true), "G4 on");
    advance_blocks(&mut session, 100);

    let dry_stop = must_ok(
        session.execute(CommandRequest::empty(cmd_ids::RECORD_STOP).with_dry_run(true)),
        "record.stop dry_run 失败",
    );
    assert_eq!(dry_stop.data["recorded"], false);
    assert_eq!(session.recording_status().phase, RecordingPhase::Recording);

    let stopped = exec_ok(&mut session, cmd_ids::RECORD_STOP, json!({}));
    assert_eq!(stopped.data["recorded"], true);
    assert_eq!(stopped.data["note_count"], 3);
    assert_eq!(stopped.data["track_id"], "trk-midi");
    assert!(stopped.undo_token.is_some());
    assert_eq!(session.recording_status().phase, RecordingPhase::Idle);

    let project = must_some(session.project(), "工程应存在");
    let track = must_some(project.find_track(&track_id), "轨道应存在");
    assert_eq!(track.clips.len(), 1);
    let clip = &track.clips[0];
    assert_eq!(clip.start, Tick(960));
    match &clip.content {
        ClipContent::Midi { notes, .. } => {
            assert_eq!(notes.len(), 3);
            assert_eq!(notes[0].pitch, MidiPitch::C4);
            assert_eq!(notes[1].pitch, e4);
            assert_eq!(notes[2].pitch, g4);
            assert!(notes[0].start < notes[1].start && notes[1].start < notes[2].start);
            assert!(
                notes
                    .iter()
                    .all(|n| n.duration.as_i64() >= MIN_RECORDED_NOTE_TICKS)
            );
        },
        other => panic!("预期 MIDI 片段，实际 {other:?}"),
    }

    // 单步撤销应完整移除整个录制片段。
    exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    let undone = must_some(session.project(), "撤销后工程应存在");
    let undone_track = must_some(undone.find_track(&track_id), "撤销后轨道应存在");
    assert_eq!(undone_track.clips, [] as [Clip; 0]);
}

#[test]
fn transport_stop_finalizes_active_midi_take() {
    let (mut session, track_id) = session_with_midi_track();
    exec_ok(
        &mut session,
        cmd_ids::RECORD_START,
        json!({ "track_id": "trk-midi" }),
    );
    must_ok(
        session.audition_note(&track_id, MidiPitch::A4, Velocity::new(0.7), true),
        "A4 on",
    );
    advance_blocks(&mut session, 64);

    exec_ok(
        &mut session,
        cmd_ids::TRANSPORT_STOP,
        json!({ "rewind": false }),
    );
    assert_eq!(session.recording_status().phase, RecordingPhase::Idle);
    let project = must_some(session.project(), "工程应存在");
    let track = must_some(project.find_track(&track_id), "轨道应存在");
    assert_eq!(track.clips.len(), 1);
}

#[test]
fn count_in_cancellation_progression_and_start_rejections() {
    let (mut session, track_id) = session_with_midi_track();

    must_ok(
        session.select_audio_input_device(Some("Virtual Mic".to_owned())),
        "记录输入设备偏好失败",
    );
    assert_eq!(
        session.recording_status().selected_input_device.as_deref(),
        Some("Virtual Mic")
    );
    assert_eq!(
        must_ok(session.select_midi_input_port(None), "断开 MIDI 端口失败"),
        None
    );
    must_ok(
        session.set_armed_track(Some(track_id.clone())),
        "预备轨道失败",
    );
    assert_eq!(
        session.recording_status().armed_track_id,
        Some(track_id.clone())
    );

    assert!(matches!(
        session.execute(CommandRequest::new(
            cmd_ids::RECORD_START,
            json!({ "track_id": "trk-midi", "count_in_bars": 5 }),
        )),
        Err(CommandError::InvalidArgs(_))
    ));
    assert!(matches!(
        session.execute(CommandRequest::new(
            cmd_ids::RECORD_START,
            json!({ "track_id": "trk-missing" }),
        )),
        Err(CommandError::NotFound(_))
    ));

    let counting = exec_ok(
        &mut session,
        cmd_ids::RECORD_START,
        json!({ "track_id": "trk-midi", "count_in_bars": 2 }),
    );
    assert_eq!(counting.data["phase"], "counting_in");
    assert_eq!(counting.data["count_in_remaining_beats"], 8);

    // 预备拍期间重复启动录音必须被拒绝。
    assert!(matches!(
        session.execute(CommandRequest::new(
            cmd_ids::RECORD_START,
            json!({ "track_id": "trk-midi" }),
        )),
        Err(CommandError::ValidationFailed(_))
    ));

    let state_resp = exec_ok(&mut session, cmd_ids::RECORD_STATE, json!({}));
    assert_eq!(state_resp.data["phase"], "counting_in");

    let cancelled = exec_ok(&mut session, cmd_ids::RECORD_STOP, json!({}));
    assert_eq!(cancelled.data["recorded"], false);
    assert_eq!(session.recording_status().phase, RecordingPhase::Idle);
    assert_eq!(session.recording_status().count_in_remaining_beats, 0);

    let project = must_some(session.project(), "工程应存在");
    let track = must_some(project.find_track(&track_id), "轨道应存在");
    assert_eq!(track.clips, [] as [Clip; 0]);

    // 预备拍按拍推进直至自动进入正式录音状态（由 poll_telemetry 驱动）。
    exec_ok(
        &mut session,
        cmd_ids::RECORD_START,
        json!({ "track_id": "trk-midi", "count_in_bars": 1 }),
    );
    for expected_remaining in [3_u32, 2, 1] {
        if let Some(ci) = session.recording.count_in.as_mut() {
            ci.next_beat_at = past_instant();
        }
        let _ = session.poll_telemetry();
        let status = session.recording_status();
        assert_eq!(status.phase, RecordingPhase::CountingIn);
        assert_eq!(status.count_in_remaining_beats, expected_remaining);
    }
    if let Some(ci) = session.recording.count_in.as_mut() {
        ci.next_beat_at = past_instant();
    }
    let telemetry = session.poll_telemetry();
    assert!(telemetry.is_playing);
    assert_eq!(session.recording_status().phase, RecordingPhase::Recording);
    assert_eq!(session.recording_status().count_in_remaining_beats, 0);

    // 正式录音期间重复启动也必须被拒绝。
    assert!(matches!(
        session.execute(CommandRequest::new(
            cmd_ids::RECORD_START,
            json!({ "track_id": "trk-midi" }),
        )),
        Err(CommandError::ValidationFailed(_))
    ));
    exec_ok(&mut session, cmd_ids::RECORD_STOP, json!({}));
}
