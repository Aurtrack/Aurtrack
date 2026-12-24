use std::fmt::Debug;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, DocumentSession, cmd_ids};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SYNTH_BASIC};
use serde_json::{Value, json};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

fn must_ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("预期执行成功，实际失败：{err:?}"),
    }
}

fn must_err<T: Debug, E>(result: Result<T, E>) -> E {
    match result {
        Ok(value) => panic!("预期执行失败，实际成功：{value:?}"),
        Err(err) => err,
    }
}

fn exec_ok(session: &mut DocumentSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(session.execute(CommandRequest::new(cmd, args)))
}

fn exec_err(session: &mut DocumentSession, cmd: &str, args: Value) -> CommandError {
    must_err(session.execute(CommandRequest::new(cmd, args)))
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    std::env::temp_dir().join(format!("aurtrack-cmd-test-{tag}-{pid}-{seq}"))
}

#[test]
fn system_describe_compact_by_default_and_expands_schema_on_demand() {
    let mut session = DocumentSession::new();

    let compact = exec_ok(
        &mut session,
        cmd_ids::SYSTEM_DESCRIBE,
        json!({ "prefix": "device." }),
    );
    let Some(list) = compact.data["commands"].as_array() else {
        panic!("commands 应为数组");
    };
    assert_eq!(list.len(), 9);
    for item in list {
        assert!(item.get("args_schema").is_none(), "默认摘要不应附带 Schema");
    }

    let detailed = exec_ok(
        &mut session,
        cmd_ids::SYSTEM_DESCRIBE,
        json!({ "id": "aurtrack_device_add_group", "include_schema": true }),
    );
    assert_eq!(detailed.data["total"], 1);
    assert_eq!(detailed.data["commands"][0]["id"], "device.add_group");
    assert_eq!(
        detailed.data["commands"][0]["args_schema"]["type"],
        "object"
    );

    let all_nodes = exec_ok(
        &mut session,
        cmd_ids::SYSTEM_NODE_TYPES,
        json!({ "include_ports": false, "limit": 100 }),
    );
    assert_eq!(all_nodes.data["total"], 51);

    let input_nodes = exec_ok(
        &mut session,
        cmd_ids::SYSTEM_NODE_TYPES,
        json!({ "category": "input", "include_ports": false }),
    );
    assert_eq!(input_nodes.data["total"], 8);

    let osc = exec_ok(
        &mut session,
        cmd_ids::SYSTEM_NODE_TYPES,
        json!({ "category": "oscillator", "include_ports": false }),
    );
    assert_eq!(osc.data["total"], 5);

    let dyn_nodes = exec_ok(
        &mut session,
        cmd_ids::SYSTEM_NODE_TYPES,
        json!({ "category": "dynamics", "include_ports": false }),
    );
    assert_eq!(dyn_nodes.data["total"], 2);

    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "内置预设计数校验" }),
    );
    let summary = exec_ok(&mut session, cmd_ids::PROJECT_SUMMARY, json!({}));
    assert_eq!(summary.data["counts"]["groups"], 17);

    let schema = exec_ok(&mut session, cmd_ids::SYSTEM_PROJECT_SCHEMA, json!({}));
    assert_eq!(schema.data["type"], "object");
}

#[test]
fn device_and_group_validation_invariants() {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "设备与节点组测试" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "主轨", "kind": "midi" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "nde-syn", "track_id": "trk-1", "group_id": PRESET_SYNTH_BASIC }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_CLAP,
        json!({
            "id": "nde-clap",
            "track_id": "trk-1",
            "plugin_id": "org.example.gain",
            "plugin_path": "/plugins/gain.clap",
            "name": "Example Gain"
        }),
    );

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::DEVICE_SET_POLYPHONY,
            json!({ "device_id": "nde-syn", "polyphony": 0 })
        )
        .code(),
        "validation_failed"
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_SET_POLYPHONY,
        json!({ "device_id": "nde-syn", "polyphony": 8 }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_SET_BYPASS,
        json!({ "device_id": "nde-clap", "bypassed": true }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_SET_PARAM,
        json!({ "device_id": "nde-clap", "param": "0", "value": 0.75 }),
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::DEVICE_SET_PARAM,
            json!({ "device_id": "nde-clap", "param": "not_a_number", "value": 0.5 })
        )
        .code(),
        "invalid_args"
    );
}

#[test]
fn group_duplicate_and_cycle_graph_rejected() {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "节点组校验测试" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({
            "source_group_id": PRESET_FX_GAIN,
            "new_group_id": "grp-custom-gain",
            "name": "自定义增益"
        }),
    );
    let bad_graph_err = exec_err(
        &mut session,
        cmd_ids::GROUP_SET_GRAPH,
        json!({
            "group_id": "grp-custom-gain",
            "graph": {
                "nodes": {
                    "a": { "id": "a", "type_id": "math.add" },
                    "b": { "id": "b", "type_id": "math.add" }
                },
                "connections": [
                    { "from": { "node": "a", "port": "out" }, "to": { "node": "b", "port": "a" } },
                    { "from": { "node": "b", "port": "out" }, "to": { "node": "a", "port": "a" } }
                ]
            }
        }),
    );
    assert_eq!(bad_graph_err.code(), "validation_failed");
}

#[test]
fn note_update_and_atomic_batch_delete() {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "音符测试" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "主轨", "kind": "midi" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-1", "track_id": "trk-1", "name": "C1", "start": 0, "duration": 3840 }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-1",
            "clip_id": "clp-1",
            "notes": [
                { "id": "nte-1", "pitch": 60, "start": 0, "duration": 480 },
                { "id": "nte-2", "pitch": 64, "start": 480, "duration": 480 },
                { "id": "nte-3", "pitch": 67, "start": 960, "duration": 480 }
            ]
        }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::NOTE_UPDATE,
        json!({ "track_id": "trk-1", "clip_id": "clp-1", "note_id": "nte-2", "pitch": 65 }),
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::NOTE_DELETE,
            json!({ "track_id": "trk-1", "clip_id": "clp-1", "note_ids": ["nte-1", "nte-missing"] })
        )
        .code(),
        "not_found"
    );
    let del = exec_ok(
        &mut session,
        cmd_ids::NOTE_DELETE,
        json!({ "track_id": "trk-1", "clip_id": "clp-1", "note_ids": ["nte-1", "nte-3"] }),
    );
    assert_eq!(del.data["deleted_count"], 2);
}

#[test]
fn project_save_open_archive_roundtrip_and_bounded_history() {
    let root = unique_temp_dir("roundtrip");
    let proj_dir = root.join("song_a");
    let archive_path = root.join("song_a.aurtrack.zip");
    let import_dir = root.join("song_b");

    let mut session = DocumentSession::new().with_max_history(3);
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "持久化测试" }),
    );

    for i in 1..=5 {
        let _ = exec_ok(
            &mut session,
            cmd_ids::TRACK_CREATE,
            json!({ "name": format!("轨 {i}"), "kind": "midi" }),
        );
    }
    assert_eq!(session.history_status().undo_depth, 3);
    assert_eq!(session.history_status().max_history, 3);

    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_SAVE,
        json!({ "dir": proj_dir.to_string_lossy() }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_EXPORT_ARCHIVE,
        json!({ "archive_path": archive_path.to_string_lossy() }),
    );

    let mut restored = DocumentSession::new();
    let _ = exec_ok(
        &mut restored,
        cmd_ids::PROJECT_IMPORT_ARCHIVE,
        json!({
            "archive_path": archive_path.to_string_lossy(),
            "target_dir": import_dir.to_string_lossy(),
            "open": true
        }),
    );
    assert_eq!(restored.project().map(|p| p.tracks.len()), Some(5));
    assert_eq!(
        restored.project().map(|p| p.name.as_str()),
        Some("持久化测试")
    );

    let _ = fs::remove_dir_all(&root);
}
