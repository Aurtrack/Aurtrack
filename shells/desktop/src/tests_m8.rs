//! Milestone 8 桌面端快照与自动崩溃恢复生命周期测试。

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_core::{ClipId, MidiExpressionId, Tick, TrackId};
use aurtrack_doc::{
    Clip, ClipContent, MidiExpressionPoint, Project, RecoverySnapshot, Track, TrackKind,
    write_recovery_snapshot,
};
use aurtrack_graph::PRESET_DRUM_KIT;
use serde_json::{Value, json};

use crate::snapshot::project_to_dto;
use crate::state::DesktopState;

static M8_DESKTOP_SEQ: AtomicU64 = AtomicU64::new(1);

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    result.unwrap_or_else(|err| panic!("{ctx}：{err}"))
}

struct TempRecoveryFile {
    dir: PathBuf,
    file: PathBuf,
}

impl TempRecoveryFile {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let seq = M8_DESKTOP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-desktop-m8-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建临时恢复目录失败");
        let file = dir.join("autosave.json");
        Self { dir, file }
    }
}

impl Drop for TempRecoveryFile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn snapshot_maps_midi_cc_events_and_bootstrap_exposes_drum_kit() {
    let tid = must_ok(TrackId::new("trk-cc"), "tid");
    let cid = must_ok(ClipId::new("clp-cc"), "cid");
    let cc_id = must_ok(MidiExpressionId::new("mex-sustain"), "cc id");
    let pb_id = must_ok(MidiExpressionId::new("mex-pb"), "pb id");

    let clip = Clip::new(
        cid,
        "Expressive",
        Tick(0),
        Tick(1920),
        ClipContent::midi(Vec::new()).with_cc_events(vec![
            MidiExpressionPoint::cc(cc_id, Tick(240), 64, 1.0),
            MidiExpressionPoint::pitch_bend(pb_id, Tick(960), -0.5),
        ]),
    );
    let project = Project::new("M8CcSnapshot")
        .with_track(Track::new(tid, "Keys", TrackKind::Midi).with_clip(clip));

    let dto = project_to_dto(&project, "proj-m8");
    let events = &dto.tracks[0].clips[0].cc_events;
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].id, "mex-sustain");
    assert_eq!(events[0].tick, 240.0);
    assert_eq!(events[0].kind, "cc");
    assert_eq!(events[0].controller, Some(64));
    assert_eq!(events[0].value, 1.0);

    assert_eq!(events[1].id, "mex-pb");
    assert_eq!(events[1].tick, 960.0);
    assert_eq!(events[1].kind, "pitch_bend");
    assert_eq!(events[1].controller, None);
    assert_eq!(events[1].value, -0.5);

    let state = must_ok(DesktopState::new_headless(), "无头桌面状态");
    let boot = must_ok(state.bootstrap_dto(), "引导快照");
    assert_eq!(boot.built_in_presets.len(), 17);
    let drum_kit = boot
        .built_in_presets
        .iter()
        .find(|item| item.group_id == PRESET_DRUM_KIT)
        .unwrap_or_else(|| panic!("内置预设目录缺少 {PRESET_DRUM_KIT}"));
    assert_eq!(drum_kit.category, "instrument");
    assert!(drum_kit.node_count > 0);
}

#[test]
fn recovery_lifecycle_inspect_protect_recover_and_discard() {
    let temp = TempRecoveryFile::new("recover");
    let crashed_project = Project::new("崩溃前未保存工程")
        .with_track(Track::new(TrackId::generate(), "鼓组", TrackKind::Midi))
        .with_track(Track::new(TrackId::generate(), "贝斯", TrackKind::Midi));
    let snapshot = RecoverySnapshot::new(crashed_project, None, 42);
    must_ok(
        write_recovery_snapshot(&temp.file, &snapshot),
        "写入模拟崩溃恢复快照失败",
    );

    // 1. 启动探测到恢复快照；用户未决策前，自动保存不得覆盖，优雅停机不得删除它。
    {
        let state = must_ok(
            DesktopState::new_headless_with_recovery_path(temp.file.clone()),
            "带恢复路径启动失败",
        );
        let boot = must_ok(state.bootstrap_dto(), "启动引导快照");
        let pending = boot
            .recovery_snapshot
            .as_ref()
            .unwrap_or_else(|| panic!("应暴露 pending recovery_snapshot"));
        assert_eq!(pending.project_name, "崩溃前未保存工程");
        assert_eq!(pending.revision, 42.0);
        assert!(pending.origin_dir.is_none());

        // 即使发生编辑，未决恢复期间也不会覆写磁盘上的崩溃快照。
        let _ = must_ok(
            state.execute_command_json(
                "track.create".to_owned(),
                &json!({ "name": "临时轨", "kind": "midi" }).to_string(),
                None,
                None,
            ),
            "执行 track.create 失败",
        );
        assert!(!must_ok(state.flush_autosave_now(), "未决期 flush 失败"));
        state.shutdown();
    }
    assert!(
        temp.file.is_file(),
        "未决恢复提示下关闭应用不应销毁崩溃快照"
    );

    // 2. 重启后选择 recover_autosave：加载恢复工程、清空提示并删除旧快照文件。
    {
        let state = must_ok(
            DesktopState::new_headless_with_recovery_path(temp.file.clone()),
            "第二次带恢复路径启动失败",
        );
        let recovered = must_ok(state.recover_autosave(), "执行 recover_autosave 失败");
        assert_eq!(recovered.project.name, "崩溃前未保存工程");
        assert_eq!(recovered.project.tracks.len(), 2);
        assert!(recovered.recovery_snapshot.is_none());
        assert!(!temp.file.exists(), "恢复成功后应清理旧自动保存文件");

        // 恢复后的工程尚未显式保存，触发一次自动保存应落盘，第二次同修订应跳过。
        assert!(must_ok(state.flush_autosave_now(), "恢复后自动保存应落盘"));
        assert!(temp.file.is_file());
        assert!(!must_ok(
            state.flush_autosave_now(),
            "未再修改时应跳过重复写入"
        ));

        // 显式保存到工程目录后应更新已保存修订并清除自动保存文件。
        let save_dir = temp.dir.join("saved_proj");
        let save_raw = must_ok(
            state.execute_command_json(
                "project.save".to_owned(),
                &json!({ "dir": save_dir.to_string_lossy() }).to_string(),
                None,
                None,
            ),
            "执行 project.save 失败",
        );
        let save_env: Value = must_ok(serde_json::from_str(&save_raw), "解析 save 响应");
        assert_eq!(save_env["ok"], json!(true));
        assert!(!temp.file.exists(), "显式保存后应清理自动保存快照");
        assert!(!must_ok(
            state.flush_autosave_now(),
            "保存后无脏改不应再写快照"
        ));
    }

    // 3. 验证 discard_autosave：清理提示与磁盘文件，同时保留当前新建工程不变。
    let discard_temp = TempRecoveryFile::new("discard");
    let snap2 = RecoverySnapshot::new(Project::new("将被丢弃的快照"), None, 9);
    must_ok(
        write_recovery_snapshot(&discard_temp.file, &snap2),
        "写入待丢弃快照失败",
    );
    let state = must_ok(
        DesktopState::new_headless_with_recovery_path(discard_temp.file.clone()),
        "启动待丢弃测试状态失败",
    );
    assert!(
        must_ok(state.bootstrap_dto(), "boot")
            .recovery_snapshot
            .is_some()
    );
    must_ok(state.discard_autosave(), "执行 discard_autosave 失败");
    assert!(!discard_temp.file.exists());
    let after_discard = must_ok(state.bootstrap_dto(), "丢弃后 boot");
    assert!(after_discard.recovery_snapshot.is_none());
    assert_eq!(after_discard.project.name, "未命名工程");
}
