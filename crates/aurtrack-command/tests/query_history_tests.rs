use std::fmt::Debug;

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, DocumentSession, cmd_ids};
use aurtrack_graph::PRESET_SYNTH_BASIC;
use serde_json::{Value, json};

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

fn populated_query_session() -> DocumentSession {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "查询测试工程" }),
    );
    for (id, name) in [("trk-1", "钢琴"), ("trk-2", "贝斯"), ("trk-3", "鼓组")] {
        let _ = exec_ok(
            &mut session,
            cmd_ids::TRACK_CREATE,
            json!({ "id": id, "name": name, "kind": "midi" }),
        );
    }
    let _ = exec_ok(
        &mut session,
        cmd_ids::BUS_CREATE,
        json!({ "id": "bus-rev", "name": "混响总线" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::CLIP_CREATE,
        json!({
            "id": "clp-1",
            "track_id": "trk-1",
            "name": "主旋律",
            "start": 0,
            "duration": 7680
        }),
    );
    let batch_notes: Vec<Value> = (0..12)
        .map(|i| json!({ "pitch": 60 + (i % 12), "start": i * 240, "duration": 200 }))
        .collect();
    let _ = exec_ok(
        &mut session,
        cmd_ids::NOTE_ADD,
        json!({ "track_id": "trk-1", "clip_id": "clp-1", "notes": batch_notes }),
    );
    session
}

#[test]
fn project_summary_is_compact_without_graph_or_note_dump() {
    let mut session = populated_query_session();
    let summary = exec_ok(&mut session, cmd_ids::PROJECT_SUMMARY, json!({}));
    let summary_text = must_ok(serde_json::to_string(&summary.data));

    assert!(!summary_text.contains("\"connections\""));
    assert!(!summary_text.contains("\"pitch\""));
    assert_eq!(summary.data["counts"]["tracks"], 3);
    assert_eq!(summary.data["counts"]["buses"], 1);
    assert_eq!(summary.data["counts"]["clips"], 1);
    assert_eq!(summary.data["counts"]["notes"], 12);
}

#[test]
fn project_query_path_addressing_and_pagination() {
    let mut session = populated_query_session();

    let tracks_page = exec_ok(
        &mut session,
        cmd_ids::PROJECT_QUERY,
        json!({ "path": "/tracks", "offset": 1, "limit": 1 }),
    );
    assert_eq!(tracks_page.data["total"], 3);
    assert_eq!(tracks_page.data["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(tracks_page.data["items"][0]["id"], "trk-2");

    let track_detail = exec_ok(
        &mut session,
        cmd_ids::PROJECT_QUERY,
        json!({ "path": "/tracks/trk-1" }),
    );
    assert_eq!(track_detail.data["track"]["clips"][0]["note_count"], 12);
    assert!(
        track_detail.data["track"]["clips"][0]
            .get("notes")
            .is_none()
    );

    let clip_page = exec_ok(
        &mut session,
        cmd_ids::PROJECT_QUERY,
        json!({ "path": "/tracks/trk-1/clips/clp-1", "offset": 5, "limit": 4 }),
    );
    assert_eq!(clip_page.data["clip"]["notes_total"], 12);
    assert_eq!(
        clip_page.data["clip"]["notes"].as_array().map(Vec::len),
        Some(4)
    );

    let buses = exec_ok(
        &mut session,
        cmd_ids::PROJECT_QUERY,
        json!({ "path": "/buses" }),
    );
    assert_eq!(buses.data["total"], 1);
    assert_eq!(buses.data["master"]["id"], "bus-master");

    let groups_page = exec_ok(
        &mut session,
        cmd_ids::PROJECT_QUERY,
        json!({ "path": "/groups", "offset": 0, "limit": 2 }),
    );
    assert_eq!(groups_page.data["items"].as_array().map(Vec::len), Some(2));
    assert!(groups_page.data["items"][0].get("graph").is_none());

    let synth_group = exec_ok(
        &mut session,
        cmd_ids::PROJECT_QUERY,
        json!({ "path": format!("/groups/{PRESET_SYNTH_BASIC}") }),
    );
    assert_eq!(synth_group.data["group"]["id"], PRESET_SYNTH_BASIC);
    assert!(synth_group.data["group"]["graph"]["nodes"].is_object());

    let assets = exec_ok(
        &mut session,
        cmd_ids::PROJECT_QUERY,
        json!({ "path": "/assets" }),
    );
    assert_eq!(assets.data["total"], 0);

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::PROJECT_QUERY,
            json!({ "path": "tracks" })
        )
        .code(),
        "invalid_args"
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::PROJECT_QUERY,
            json!({ "path": "/tracks", "limit": 0 })
        )
        .code(),
        "invalid_args"
    );
}

#[test]
fn failed_commands_never_pollute_undo_or_clear_redo() {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "历史保护测试" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "轨 1", "kind": "midi" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-2", "name": "轨 2", "kind": "midi" }),
    );
    let _ = exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));

    assert_eq!(session.history_status().undo_depth, 1);
    assert_eq!(session.history_status().redo_depth, 1);
    let rev_before = session.revision();

    assert_eq!(
        exec_err(&mut session, "does.not_exist", json!({})).code(),
        "unknown_command"
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::TRACK_CREATE,
            json!({ "name": "X", "kind": "midi", "extra_field": 123 })
        )
        .code(),
        "invalid_args"
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::TRACK_DELETE,
            json!({ "track_id": "trk-missing" })
        )
        .code(),
        "not_found"
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::PROJECT_UPDATE,
            json!({ "tempo": 9999.0 })
        )
        .code(),
        "validation_failed"
    );
    assert_eq!(
        exec_err(&mut session, cmd_ids::TRANSPORT_PLAY, json!({})).code(),
        "validation_failed"
    );

    assert_eq!(session.revision(), rev_before);
    assert_eq!(session.history_status().undo_depth, 1);
    assert_eq!(session.history_status().redo_depth, 1);

    let _ = exec_ok(&mut session, cmd_ids::HISTORY_REDO, json!({}));
    assert_eq!(session.project().map(|p| p.tracks.len()), Some(2));
}
