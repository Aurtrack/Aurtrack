//! Milestone 8 运行时回归测试：SMF/实时 MIDI CC 与弯音、音频瞬态切分/鼓组提取、4 套内置工程模板。

use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{
    DEFAULT_BLOCK_SIZE, MidiPitch, SampleRate, StereoBlock, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    ClipContent, DeviceSlot, MidiExpressionKind, SidechainSource, validate_project,
};
use aurtrack_graph::{PRESET_DRUM_KIT, PRESET_FX_SIDECHAIN_COMPRESSOR};
use aurtrack_io::MidiMessage;
use aurtrack_media::{decode_file, write_wav_f32};
use serde_json::{Value, json};

use crate::recording_io::handle_external_midi_message;
use crate::{RuntimeConfig, RuntimeEvent, RuntimeSession};

static M8_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    result.unwrap_or_else(|err| panic!("{ctx}：{err}"))
}

fn must_some<T>(option: Option<T>, ctx: &str) -> T {
    option.unwrap_or_else(|| panic!("{ctx}"))
}

fn pstr(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn exec(session: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(
        session.execute(CommandRequest::new(cmd, args)),
        &format!("执行命令 `{cmd}` 失败"),
    )
}

fn new_session(name: &str) -> RuntimeSession {
    let mut session = must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建无头运行时会话失败",
    );
    exec(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": name, "sample_rate": 48_000, "tempo": 120.0, "length_bars": 4 }),
    );
    session
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let seq = M8_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-rt-m8-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建 M8 临时测试目录失败");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn add_percussive_hit(buf: &mut [f32], start_ms: f64, amp: f32, sr: f64) {
    let start = (start_ms * 0.001 * sr).round() as usize;
    let len = (0.08 * sr) as usize;
    for i in 0..len {
        let idx = start + i;
        if idx >= buf.len() {
            break;
        }
        let t = i as f32 / sr as f32;
        let tone = (TAU * 220.0 * t).cos() + 0.6 * (TAU * 1_650.0 * t).cos();
        buf[idx] += amp * (-t * 45.0).exp() * (tone / 1.6);
    }
}

#[test]
fn m8_1_midi_export_import_roundtrip_preserves_cc_and_pitch_bend() {
    let tmp = TempDirGuard::new("midi-cc-rt");
    let mid_path = pstr(&tmp.path().join("expressive.mid"));

    let mut src = new_session("CcSrc");
    exec(
        &mut src,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "Piano", "kind": "midi" }),
    );
    exec(
        &mut src,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-1", "track_id": "trk-1", "name": "Phrase", "start": 960, "duration": 3840 }),
    );
    exec(
        &mut src,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-1",
            "clip_id": "clp-1",
            "notes": [
                { "pitch": 60, "start": 0, "duration": 960, "velocity": 0.85 },
                { "pitch": 64, "start": 960, "duration": 960, "velocity": 0.80 }
            ]
        }),
    );
    for (tick, kind, value) in [
        (0_i64, json!({ "type": "cc", "controller": 64 }), 1.0_f64),
        (480, json!({ "type": "pitch_bend" }), 0.5),
        (960, json!({ "type": "pitch_bend" }), -0.25),
        (1920, json!({ "type": "cc", "controller": 64 }), 0.0),
    ] {
        exec(
            &mut src,
            cmd_ids::MIDI_CC_ADD,
            json!({
                "track_id": "trk-1", "clip_id": "clp-1",
                "tick": tick, "kind": kind, "value": value,
            }),
        );
    }

    let exp = exec(
        &mut src,
        cmd_ids::MIDI_EXPORT,
        json!({ "output_path": mid_path }),
    );
    assert_eq!(exp.data["track_count"], 1);
    assert_eq!(exp.data["total_notes"], 2);
    assert_eq!(exp.data["total_cc_events"], 4);

    let mut dst = new_session("CcDst");
    let imp = exec(&mut dst, cmd_ids::MIDI_IMPORT, json!({ "path": mid_path }));
    assert_eq!(imp.data["total_notes"], 2);
    assert_eq!(imp.data["total_cc_events"], 4);

    let project = must_some(dst.project(), "导入后工程应存在");
    assert_eq!(project.tracks.len(), 1);
    let ClipContent::Midi { notes, cc_events } = &project.tracks[0].clips[0].content else {
        panic!("预期 MIDI 片段");
    };
    assert_eq!(notes.len(), 2);
    assert_eq!(cc_events.len(), 4);

    assert_eq!(cc_events[0].tick, Tick(960));
    assert_eq!(cc_events[0].kind, MidiExpressionKind::Cc { controller: 64 });
    assert!((cc_events[0].value - 1.0).abs() < 0.02);

    assert_eq!(cc_events[1].tick, Tick(1440));
    assert_eq!(cc_events[1].kind, MidiExpressionKind::PitchBend);
    assert!((cc_events[1].value - 0.5).abs() < 0.01);

    assert_eq!(cc_events[2].tick, Tick(1920));
    assert_eq!(cc_events[2].kind, MidiExpressionKind::PitchBend);
    assert!((cc_events[2].value + 0.25).abs() < 0.01);

    assert_eq!(cc_events[3].tick, Tick(2880));
    assert_eq!(cc_events[3].kind, MidiExpressionKind::Cc { controller: 64 });
    assert!(cc_events[3].value.abs() < 0.02);

    exec(&mut dst, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(must_some(dst.project(), "撤销后工程应存在").tracks.len(), 0);
}

#[test]
fn m8_1_live_midi_recording_captures_cc_and_pitch_bend_single_undo() {
    let mut session = new_session("LiveCcRec");
    exec(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-m", "name": "Keys", "kind": "midi" }),
    );
    let track_id = must_ok(TrackId::new("trk-m"), "track id");
    exec(
        &mut session,
        cmd_ids::RECORD_START,
        json!({ "track_id": "trk-m" }),
    );

    let mut blk = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    must_ok(session.audition_midi_cc(&track_id, 64, 1.0), "cc64 down");
    must_ok(
        session.audition_note(&track_id, MidiPitch::C4, Velocity::new(0.9), true),
        "C4 on",
    );
    for _ in 0..80 {
        must_ok(session.process_headless_block(blk.as_slice_mut()), "render");
    }
    // 经外部 MIDI 回调路径注入弯音与调制轮，验证实时监控转发与录制采集双路径。
    handle_external_midi_message(
        &session.engine_control,
        &session.recording.armed_track_id,
        &session.recording.midi_capture,
        MidiMessage::PitchBend {
            channel: 0,
            value: 0.6,
        },
    );
    handle_external_midi_message(
        &session.engine_control,
        &session.recording.armed_track_id,
        &session.recording.midi_capture,
        MidiMessage::ControlChange {
            channel: 0,
            controller: 1,
            value: 0.75,
        },
    );
    for _ in 0..80 {
        must_ok(session.process_headless_block(blk.as_slice_mut()), "render");
    }
    must_ok(
        session.audition_note(&track_id, MidiPitch::C4, Velocity::new(0.0), false),
        "C4 off",
    );
    must_ok(session.audition_pitch_bend(&track_id, 0.0), "pb reset");
    must_ok(session.audition_midi_cc(&track_id, 64, 0.0), "cc64 up");

    let stop = exec(&mut session, cmd_ids::RECORD_STOP, json!({}));
    assert_eq!(stop.data["recorded"], true);
    assert_eq!(stop.data["note_count"], 1);
    assert_eq!(stop.data["cc_event_count"], 5);

    let proj = must_some(session.project(), "工程应存在");
    let trk = must_some(proj.find_track(&track_id), "轨道应存在");
    assert_eq!(trk.clips.len(), 1);
    let ClipContent::Midi { notes, cc_events } = &trk.clips[0].content else {
        panic!("预期 MIDI 片段");
    };
    assert_eq!(notes.len(), 1);
    assert_eq!(cc_events.len(), 5);
    assert!(
        cc_events
            .iter()
            .any(|e| e.kind == MidiExpressionKind::Cc { controller: 64 } && e.value > 0.9)
    );
    assert!(cc_events.iter().any(
        |e| e.kind == MidiExpressionKind::Cc { controller: 1 } && (e.value - 0.75).abs() < 1e-4
    ));
    assert!(
        cc_events
            .iter()
            .any(|e| e.kind == MidiExpressionKind::PitchBend && (e.value - 0.6).abs() < 1e-4)
    );

    // 单步撤销同时移除整段录制（含全部音符与 CC/弯音事件）。
    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    let undone_trk = must_some(
        must_some(session.project(), "工程").find_track(&track_id),
        "轨道",
    );
    assert_eq!(undone_trk.clips.len(), 0);
}

#[test]
fn m8_2_clip_slice_transients_split_and_groove_with_single_undo() {
    let tmp = TempDirGuard::new("transients");
    let wav_path = tmp.path().join("perc_4hits.wav");
    let mut buf = vec![0.0_f32; 96_000];
    for (ms, amp) in [
        (0.0, 1.0_f32),
        (500.0, 0.55),
        (1_000.0, 0.90),
        (1_500.0, 0.30),
    ] {
        add_percussive_hit(&mut buf, ms, amp, 48_000.0);
    }
    must_ok(
        write_wav_f32(&wav_path, SampleRate::DEFAULT, &buf, &buf),
        "写鼓点 WAV 失败",
    );

    let mut session = new_session("Transients");
    let imp = exec(
        &mut session,
        cmd_ids::MEDIA_IMPORT,
        json!({ "source_path": pstr(&wav_path) }),
    );
    let asset_id = must_some(imp.data["asset_id"].as_str(), "asset_id").to_owned();
    exec(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-a", "name": "Loop", "kind": "audio" }),
    );
    exec(
        &mut session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-a", "track_id": "trk-a", "name": "Break", "start": 0, "duration": 3840, "asset_id": asset_id }),
    );

    // 1. dry_run 不修改文档。
    let rev_before = session.revision();
    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::CLIP_SLICE_TRANSIENTS,
                json!({ "track_id": "trk-a", "clip_id": "clp-a", "mode": "split_clips" }),
            )
            .with_dry_run(true),
        ),
        "dry_run 失败",
    );
    assert!(dry.dry_run);
    assert_eq!(dry.data["transient_count"], 3);
    assert_eq!(session.revision(), rev_before);

    // 2. split_clips 模式：3 个内部瞬态将 1 段切分为 4 段，单步撤销恢复为 1 段。
    let split = exec(
        &mut session,
        cmd_ids::CLIP_SLICE_TRANSIENTS,
        json!({ "track_id": "trk-a", "clip_id": "clp-a", "mode": "split_clips", "sensitivity": 0.55, "min_gap_ms": 80.0 }),
    );
    assert_eq!(split.data["mode"], "split_clips");
    assert_eq!(split.data["transient_count"], 3);
    assert_eq!(split.data["created_clips"], 3);
    let tid = must_ok(TrackId::new("trk-a"), "tid");
    assert_eq!(
        must_some(must_some(session.project(), "p").find_track(&tid), "t")
            .clips
            .len(),
        4
    );

    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(
        must_some(must_some(session.project(), "p").find_track(&tid), "t")
            .clips
            .len(),
        1
    );

    // 3. create_midi_groove 模式：新建挂载 preset.drum.kit 的 MIDI 轨，生成 4 个 GM 鼓音符，单步撤销完全回滚。
    let groove = exec(
        &mut session,
        cmd_ids::CLIP_SLICE_TRANSIENTS,
        json!({ "track_id": "trk-a", "clip_id": "clp-a", "mode": "create_midi_groove", "sensitivity": 0.55, "min_gap_ms": 80.0 }),
    );
    assert_eq!(groove.data["mode"], "create_midi_groove");
    assert_eq!(groove.data["transient_count"], 4);
    assert_eq!(groove.data["note_count"], 4);
    let new_tid = must_ok(
        TrackId::new(must_some(groove.data["created_track_id"].as_str(), "tid")),
        "tid",
    );
    {
        let proj = must_some(session.project(), "p");
        assert_eq!(proj.tracks.len(), 2);
        let drum_trk = must_some(proj.find_track(&new_tid), "新鼓组轨");
        assert_eq!(drum_trk.name, "Break 鼓组");
        assert!(matches!(
            drum_trk.devices.first(),
            Some(DeviceSlot::NodeGroup { group_id, .. }) if group_id.as_str() == PRESET_DRUM_KIT
        ));
        let ClipContent::Midi { notes, .. } = &drum_trk.clips[0].content else {
            panic!("预期 MIDI 片段");
        };
        assert_eq!(notes.len(), 4);
        let pitches: Vec<u8> = notes.iter().map(|n| n.pitch.as_u8()).collect();
        assert!(pitches.contains(&36), "强音应映射底鼓 36：{pitches:?}");
        assert!(pitches.contains(&38), "中音应映射军鼓 38：{pitches:?}");
        assert!(pitches.contains(&42), "弱音应映射闭镲 42：{pitches:?}");
    }

    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(must_some(session.project(), "p").tracks.len(), 1);
}

#[test]
fn m8_3_project_templates_list_create_validate_and_render_all_four() {
    let tmp = TempDirGuard::new("templates");
    let mut session = new_session("Init");
    let (tx, rx) = mpsc::channel();
    session.subscribe_events(tx);

    let list = exec(&mut session, cmd_ids::PROJECT_TEMPLATES, json!({}));
    let templates = must_some(list.data["templates"].as_array(), "templates 数组");
    assert_eq!(templates.len(), 4);
    let ids: Vec<&str> = templates
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["empty", "electronic_sidechain", "lofi_piano", "band_submix"]
    );

    let rev_before = session.revision();
    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::PROJECT_CREATE_FROM_TEMPLATE,
                json!({ "template_id": "lofi_piano", "name": "DryLofi" }),
            )
            .with_dry_run(true),
        ),
        "模板 dry_run 失败",
    );
    assert!(dry.dry_run);
    assert_eq!(dry.data["name"], "DryLofi");
    assert_eq!(session.revision(), rev_before);

    let mut prev_rev = rev_before;
    for (tpl_id, expect_audible) in [
        ("empty", false),
        ("electronic_sidechain", true),
        ("lofi_piano", true),
        ("band_submix", true),
    ] {
        let resp = exec(
            &mut session,
            cmd_ids::PROJECT_CREATE_FROM_TEMPLATE,
            json!({ "template_id": tpl_id }),
        );
        assert_eq!(resp.data["template_id"], tpl_id);
        assert!(
            session.revision() > prev_rev,
            "模板切换后修订号必须单调递增"
        );
        prev_rev = session.revision();
        assert!(!session.history_status().can_undo);
        assert!(session.project_dir().is_none());

        let ev = must_ok(rx.try_recv(), "应广播 ProjectChanged 事件");
        assert!(matches!(
            ev,
            RuntimeEvent::ProjectChanged { ref reason, .. }
                if reason == cmd_ids::PROJECT_CREATE_FROM_TEMPLATE
        ));

        let proj = must_some(session.project(), "工程应存在");
        must_ok(
            validate_project(proj),
            &format!("模板 {tpl_id} 静态校验失败"),
        );
        if tpl_id == "electronic_sidechain" {
            assert_eq!(proj.master_devices.len(), 3);
            assert_eq!(proj.buses.len(), 3);
            let pad = &proj.tracks[1];
            let has_sc = pad.devices.iter().any(|slot| {
                matches!(
                    slot,
                    DeviceSlot::NodeGroup {
                        group_id,
                        sidechain_source: Some(SidechainSource::Track { pre_fader: true, .. }),
                        ..
                    } if group_id.as_str() == PRESET_FX_SIDECHAIN_COMPRESSOR
                )
            });
            assert!(has_sc, "electronic_sidechain 铺底轨应绑定推子前底鼓侧链");
        }

        let wav = tmp.path().join(format!("{tpl_id}.wav"));
        exec(
            &mut session,
            cmd_ids::RENDER_WAV,
            json!({ "output_path": pstr(&wav), "start_tick": 0, "end_tick": 3840, "bit_depth": "f32" }),
        );
        let decoded = must_ok(decode_file(&wav), "解码模板渲染 WAV 失败");
        assert!(decoded.frames() > 0);
        assert!(
            decoded
                .left
                .iter()
                .chain(&decoded.right)
                .all(|s| s.is_finite())
        );
        let peak = decoded
            .left
            .iter()
            .chain(&decoded.right)
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        if expect_audible {
            assert!(
                peak > 0.05,
                "模板 `{tpl_id}` 应渲染出真实非静音音频，实测 peak={peak}"
            );
        }
    }
}
