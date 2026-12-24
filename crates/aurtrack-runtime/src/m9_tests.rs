//! Milestone 9 运行时回归测试：MIDI/音频片段并轨（`clip.consolidate`）与模板母带限制器。

use std::collections::BTreeSet;
use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{AssetId, ClipId, SampleRate, Tick, TrackId};
use aurtrack_doc::{ClipContent, DeviceSlot, MidiExpressionKind};
use aurtrack_graph::PRESET_FX_LIMITER;
use aurtrack_media::{decode_file, write_wav_f32};
use serde_json::{Value, json};

use crate::{RuntimeConfig, RuntimeEvent, RuntimeSession};

static M9_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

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
        let seq = M9_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-rt-m9-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建 M9 临时测试目录失败");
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

fn seed_midi_consolidate_fixture(session: &mut RuntimeSession) {
    exec(
        session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-m", "name": "Lead", "kind": "midi" }),
    );
    // 片段 1：起始 960，总长 1920，启用 960 刻内部循环（重复 2 轮，跨周期音符截断，越界音符忽略）。
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-1", "track_id": "trk-m", "name": "LoopA", "start": 960, "duration": 1920 }),
    );
    exec(
        session,
        cmd_ids::CLIP_UPDATE,
        json!({ "track_id": "trk-m", "clip_id": "clp-1", "loop_enabled": true, "loop_length": 960 }),
    );
    exec(
        session,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-m",
            "clip_id": "clp-1",
            "notes": [
                { "id": "not-orig-1", "pitch": 60, "start": 0, "duration": 480, "velocity": 0.9 },
                { "id": "not-orig-2", "pitch": 64, "start": 720, "duration": 480, "velocity": 0.8 },
                { "id": "not-orig-skip", "pitch": 67, "start": 1200, "duration": 240, "velocity": 0.7 }
            ]
        }),
    );
    exec(
        session,
        cmd_ids::MIDI_CC_ADD,
        json!({
            "id": "mex-orig-1",
            "track_id": "trk-m", "clip_id": "clp-1",
            "tick": 0, "kind": { "type": "cc", "controller": 64 }, "value": 1.0
        }),
    );

    // 片段 2：静音片段，跳过其音符与 CC，但纳入时间并集范围并被一并替换。
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-2", "track_id": "trk-m", "name": "MutedB", "start": 2880, "duration": 960 }),
    );
    exec(
        session,
        cmd_ids::CLIP_UPDATE,
        json!({ "track_id": "trk-m", "clip_id": "clp-2", "muted": true }),
    );
    exec(
        session,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-m", "clip_id": "clp-2",
            "note": { "pitch": 72, "start": 0, "duration": 480, "velocity": 0.85 }
        }),
    );
    exec(
        session,
        cmd_ids::MIDI_CC_ADD,
        json!({
            "track_id": "trk-m", "clip_id": "clp-2",
            "tick": 120, "kind": { "type": "cc", "controller": 1 }, "value": 0.5
        }),
    );

    // 片段 3：普通片段，跨尾音符应截断，含弯音事件；片段 4 未选中保持原样。
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-3", "track_id": "trk-m", "name": "TailC", "start": 3840, "duration": 960 }),
    );
    exec(
        session,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-m", "clip_id": "clp-3",
            "note": { "id": "not-orig-3", "pitch": 67, "start": 480, "duration": 960, "velocity": 0.75 }
        }),
    );
    exec(
        session,
        cmd_ids::MIDI_CC_ADD,
        json!({
            "id": "mex-orig-3",
            "track_id": "trk-m", "clip_id": "clp-3",
            "tick": 240, "kind": { "type": "pitch_bend" }, "value": 0.5
        }),
    );
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-keep", "track_id": "trk-m", "name": "Keep", "start": 7680, "duration": 960 }),
    );
}

fn assert_consolidated_midi_clip(session: &RuntimeSession, tid: &TrackId, new_clip_id: &ClipId) {
    let trk = must_some(must_some(session.project(), "工程").find_track(tid), "轨道");
    assert_eq!(trk.clips.len(), 2);
    assert_eq!(&trk.clips[0].id, new_clip_id);
    assert_eq!(trk.clips[1].id.as_str(), "clp-keep");
    assert!(!trk.clips[0].muted);
    assert!(!trk.clips[0].loop_enabled);
    assert!(trk.clips[0].loop_length.is_none());

    let ClipContent::Midi { notes, cc_events } = &trk.clips[0].content else {
        panic!("预期并轨结果为 MIDI 片段");
    };
    let summary: Vec<(i64, u8, i64)> = notes
        .iter()
        .map(|n| (n.start.as_i64(), n.pitch.as_u8(), n.duration.as_i64()))
        .collect();
    assert_eq!(
        summary,
        vec![
            (0, 60, 480),
            (720, 64, 240),
            (960, 60, 480),
            (1680, 64, 240),
            (3360, 67, 480),
        ]
    );
    let orig_note_ids = ["not-orig-1", "not-orig-2", "not-orig-3", "not-orig-skip"];
    let mut seen_note_ids = BTreeSet::new();
    for note in notes {
        assert!(!orig_note_ids.contains(&note.id.as_str()));
        assert!(seen_note_ids.insert(note.id.clone()));
    }

    assert_eq!(cc_events.len(), 3);
    assert_eq!(cc_events[0].tick, Tick(0));
    assert_eq!(cc_events[0].kind, MidiExpressionKind::Cc { controller: 64 });
    assert_eq!(cc_events[1].tick, Tick(960));
    assert_eq!(cc_events[1].kind, MidiExpressionKind::Cc { controller: 64 });
    assert_eq!(cc_events[2].tick, Tick(3120));
    assert_eq!(cc_events[2].kind, MidiExpressionKind::PitchBend);
    let mut seen_cc_ids = BTreeSet::new();
    for ev in cc_events {
        assert!(ev.id.as_str() != "mex-orig-1" && ev.id.as_str() != "mex-orig-3");
        assert!(seen_cc_ids.insert(ev.id.clone()));
    }
}

#[test]
fn m9_clip_consolidate_midi_multi_loop_muted_cc_dry_run_and_undo() {
    let mut session = new_session("M9MidiConsolidate");
    seed_midi_consolidate_fixture(&mut session);

    let empty_err = session.execute(CommandRequest::new(
        cmd_ids::CLIP_CONSOLIDATE,
        json!({ "track_id": "trk-m", "clip_ids": [] }),
    ));
    assert!(matches!(empty_err, Err(CommandError::InvalidArgs(_))));
    let missing_err = session.execute(CommandRequest::new(
        cmd_ids::CLIP_CONSOLIDATE,
        json!({ "track_id": "trk-m", "clip_ids": ["clp-missing"] }),
    ));
    assert!(matches!(missing_err, Err(CommandError::NotFound(_))));

    let rev_before = session.revision();
    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::CLIP_CONSOLIDATE,
                json!({ "track_id": "trk-m", "clip_ids": ["clp-1", "clp-2", "clp-3", "clp-1"] }),
            )
            .with_dry_run(true),
        ),
        "MIDI 并轨 dry_run 失败",
    );
    assert!(dry.dry_run);
    assert_eq!(dry.data["kind"], "midi");
    assert_eq!(dry.data["start"], 960);
    assert_eq!(dry.data["duration"], 3840);
    assert_eq!(dry.data["name"], "LoopA 并轨");
    assert_eq!(
        dry.data["source_clip_ids"],
        json!(["clp-1", "clp-2", "clp-3"])
    );
    assert_eq!(session.revision(), rev_before);

    let resp = exec(
        &mut session,
        cmd_ids::CLIP_CONSOLIDATE,
        json!({
            "track_id": "trk-m",
            "clip_ids": ["clp-1", "clp-2", "clp-3", "clp-1"],
            "name": "  合并主旋律  "
        }),
    );
    assert_eq!(resp.data["kind"], "midi");
    assert_eq!(resp.data["start"], 960);
    assert_eq!(resp.data["duration"], 3840);
    assert_eq!(resp.data["note_count"], 5);
    assert_eq!(resp.data["cc_count"], 3);
    assert_eq!(resp.data["name"], "合并主旋律");
    assert_eq!(
        resp.data["replaced_clip_ids"],
        json!(["clp-1", "clp-2", "clp-3"])
    );
    let new_clip_id = must_ok(
        ClipId::new(must_some(resp.data["clip_id"].as_str(), "clip_id")),
        "clip_id",
    );
    let tid = must_ok(TrackId::new("trk-m"), "tid");
    assert_consolidated_midi_clip(&session, &tid, &new_clip_id);

    // 单步 Undo 恢复全部 4 个原始片段，单步 Redo 恢复并轨后状态。
    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(
        must_some(
            must_some(session.project(), "工程").find_track(&tid),
            "轨道"
        )
        .clips
        .len(),
        4
    );
    exec(&mut session, cmd_ids::HISTORY_REDO, json!({}));
    let trk_redone = must_some(
        must_some(session.project(), "工程").find_track(&tid),
        "轨道",
    );
    assert_eq!(trk_redone.clips.len(), 2);
    assert_eq!(trk_redone.clips[0].id, new_clip_id);
}

fn seed_audio_consolidate_fixture(session: &mut RuntimeSession, tmp: &TempDirGuard) {
    let src_wav = tmp.path().join("tone.wav");
    let sr = SampleRate::DEFAULT;
    let total = 96_000_usize;
    let mut left = vec![0.0_f32; total];
    let mut right = vec![0.0_f32; total];
    for i in 0..total {
        let t = i as f32 / sr.as_f32();
        let env = 0.25 + 0.5 * (i as f32 / total as f32);
        left[i] = env * (TAU * 330.0 * t).sin();
        right[i] = env * (TAU * 440.0 * t).sin();
    }
    must_ok(
        write_wav_f32(&src_wav, sr, &left, &right),
        "写入源测试音频 WAV 失败",
    );

    let imp = exec(
        session,
        cmd_ids::MEDIA_IMPORT,
        json!({ "source_path": pstr(&src_wav) }),
    );
    let src_asset_id = must_some(imp.data["asset_id"].as_str(), "asset_id").to_owned();
    exec(
        session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-a", "name": "Vocals", "kind": "audio" }),
    );
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "ac-1", "track_id": "trk-a", "name": "Take1", "start": 0, "duration": 1920, "asset_id": src_asset_id }),
    );
    exec(
        session,
        cmd_ids::CLIP_UPDATE,
        json!({ "track_id": "trk-a", "clip_id": "ac-1", "loop_enabled": true, "loop_length": 960 }),
    );
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "ac-2", "track_id": "trk-a", "name": "Take2", "start": 960, "duration": 1920, "asset_id": src_asset_id }),
    );
    exec(
        session,
        cmd_ids::CLIP_UPDATE,
        json!({ "track_id": "trk-a", "clip_id": "ac-2", "reversed": true, "gain": 0.7 }),
    );
}

fn assert_consolidated_audio_state(
    session: &RuntimeSession,
    tid: &TrackId,
    new_clip_id: &ClipId,
    new_asset_id: &AssetId,
) {
    let proj = must_some(session.project(), "工程");
    let asset = must_some(proj.assets.get(new_asset_id), "新并轨素材应登记到工程");
    assert_eq!(asset.blake3.len(), 64);
    assert_eq!(asset.frames, 72_000);
    let decoded = must_some(
        session.media_bank().get(new_asset_id),
        "新并轨素材应已载入媒体仓库",
    );
    assert_eq!(decoded.frames(), 72_000);
    let peak = decoded
        .left
        .iter()
        .chain(&decoded.right)
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(peak > 0.1, "并轨音频峰值应非静音，实测 peak={peak}");
    assert!(
        decoded
            .left
            .iter()
            .chain(&decoded.right)
            .all(|s| s.is_finite())
    );

    let trk = must_some(proj.find_track(tid), "轨道");
    assert_eq!(trk.clips.len(), 1);
    assert_eq!(&trk.clips[0].id, new_clip_id);
    assert!(!trk.clips[0].muted);
    assert!(!trk.clips[0].loop_enabled);
    assert!(matches!(
        &trk.clips[0].content,
        ClipContent::Audio { asset_id, reversed: false, playback_rate, .. }
            if asset_id == new_asset_id && (*playback_rate - 1.0).abs() < 1e-9
    ));
}

#[test]
fn m9_clip_consolidate_audio_overlap_reversed_looped_undo_and_frozen_reject() {
    let tmp = TempDirGuard::new("audio-consolidate");
    let mut session = new_session("M9AudioConsolidate");
    let (tx, rx) = mpsc::channel();
    session.subscribe_events(tx);
    seed_audio_consolidate_fixture(&mut session, &tmp);
    while rx.try_recv().is_ok() {}

    let rev_before = session.revision();
    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::CLIP_CONSOLIDATE,
                json!({ "track_id": "trk-a", "clip_ids": ["ac-1", "ac-2"] }),
            )
            .with_dry_run(true),
        ),
        "音频并轨 dry_run 失败",
    );
    assert!(dry.dry_run);
    assert_eq!(dry.data["kind"], "audio");
    assert_eq!(dry.data["duration"], 2880);
    assert_eq!(session.revision(), rev_before);

    let resp = exec(
        &mut session,
        cmd_ids::CLIP_CONSOLIDATE,
        json!({ "track_id": "trk-a", "clip_ids": ["ac-1", "ac-2"], "name": "人声并轨" }),
    );
    assert_eq!(resp.data["kind"], "audio");
    assert_eq!(resp.data["frames"], 72_000);
    assert_eq!(resp.data["replaced_clip_ids"], json!(["ac-1", "ac-2"]));
    let new_asset_id = must_ok(
        AssetId::new(must_some(resp.data["asset_id"].as_str(), "asset_id")),
        "asset_id",
    );
    let new_clip_id = must_ok(
        ClipId::new(must_some(resp.data["clip_id"].as_str(), "clip_id")),
        "clip_id",
    );
    let ev = must_ok(rx.try_recv(), "应广播 ProjectChanged 事件");
    assert!(matches!(
        ev,
        RuntimeEvent::ProjectChanged { ref reason, .. } if reason == cmd_ids::CLIP_CONSOLIDATE
    ));

    let tid = must_ok(TrackId::new("trk-a"), "tid");
    assert_consolidated_audio_state(&session, &tid, &new_clip_id, &new_asset_id);

    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(
        must_some(
            must_some(session.project(), "工程").find_track(&tid),
            "轨道"
        )
        .clips
        .len(),
        2
    );
    exec(&mut session, cmd_ids::HISTORY_REDO, json!({}));
    assert_eq!(
        must_some(
            must_some(session.project(), "工程").find_track(&tid),
            "轨道"
        )
        .clips
        .len(),
        1
    );

    let out_wav = tmp.path().join("redone.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&out_wav), "start_tick": 0, "end_tick": 2880, "bit_depth": "f32" }),
    );
    let rendered = must_ok(decode_file(&out_wav), "解码 Redo 渲染音频失败");
    let rendered_peak = rendered
        .left
        .iter()
        .chain(&rendered.right)
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(rendered_peak > 0.1, "Redo 后渲染应可听：{rendered_peak}");

    exec(
        &mut session,
        cmd_ids::TRACK_FREEZE,
        json!({ "track_id": "trk-a", "tail_seconds": 0.1 }),
    );
    let frozen_err = session.execute(CommandRequest::new(
        cmd_ids::CLIP_CONSOLIDATE,
        json!({ "track_id": "trk-a", "clip_ids": [new_clip_id] }),
    ));
    assert!(matches!(frozen_err, Err(CommandError::ValidationFailed(_))));
}

#[test]
fn m9_templates_master_limiter_bounds_peak_below_ceiling() {
    let tmp = TempDirGuard::new("tpl-limiter");
    let mut session = new_session("Init");

    for (tpl_id, expected_master_len) in [("electronic_sidechain", 4_usize), ("band_submix", 3)] {
        exec(
            &mut session,
            cmd_ids::PROJECT_CREATE_FROM_TEMPLATE,
            json!({ "template_id": tpl_id }),
        );
        let proj = must_some(session.project(), "模板工程应存在");
        assert_eq!(
            proj.master_devices.len(),
            expected_master_len,
            "模板 `{tpl_id}` 母带设备数量不匹配"
        );
        let last = must_some(proj.master_devices.last(), "母带设备链末端应为限制器");
        match last {
            DeviceSlot::NodeGroup {
                group_id, params, ..
            } => {
                assert_eq!(group_id.as_str(), PRESET_FX_LIMITER);
                assert_eq!(params.get("ceiling_db"), Some(&-1.0));
                assert_eq!(params.get("release_ms"), Some(&80.0));
            },
            other => panic!("模板 `{tpl_id}` 母带末端应为 NodeGroup 限制器，实测：{other:?}"),
        }

        let wav = tmp.path().join(format!("{tpl_id}_limited.wav"));
        exec(
            &mut session,
            cmd_ids::RENDER_WAV,
            json!({ "output_path": pstr(&wav), "start_tick": 0, "end_tick": 7680, "bit_depth": "f32" }),
        );
        let decoded = must_ok(decode_file(&wav), "解码模板限幅渲染 WAV 失败");
        assert!(decoded.frames() > 0);
        assert!(
            decoded
                .left
                .iter()
                .chain(&decoded.right)
                .all(|s| s.is_finite()),
            "模板 `{tpl_id}` 渲染输出包含非有限样本"
        );
        let peak = decoded
            .left
            .iter()
            .chain(&decoded.right)
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(peak > 0.05, "模板 `{tpl_id}` 峰值过低：{peak}");
        assert!(
            peak <= 0.90,
            "模板 `{tpl_id}` 母带限制器 ceiling_db=-1.0 应将峰值严格约束在 <= 0.90，实测 peak={peak}"
        );
    }
}
