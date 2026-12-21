use std::fmt::Debug;

use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, DocumentSession, cmd_ids as c,
};
use aurtrack_core::{TempoCurve, TempoEventId, Tick};
use aurtrack_doc::Project;
use serde_json::Value;

fn ok<T, E: Debug>(res: Result<T, E>) -> T {
    match res {
        Ok(val) => val,
        Err(err) => panic!("预期成功，实际失败：{err:?}"),
    }
}

fn err<T: Debug, E>(res: Result<T, E>) -> E {
    match res {
        Ok(val) => panic!("预期失败，实际成功：{val:?}"),
        Err(e) => e,
    }
}

fn j(raw: &str) -> Value {
    ok(serde_json::from_str(raw))
}

fn exec(s: &mut DocumentSession, cmd: &str, raw: &str) -> CommandResponse {
    ok(s.execute(CommandRequest::new(cmd, j(raw))))
}

fn exec_g(s: &mut DocumentSession, cmd: &str, raw: &str, gid: &str) -> CommandResponse {
    ok(s.execute(CommandRequest::new(cmd, j(raw)).with_gesture_id(gid)))
}

fn fail(s: &mut DocumentSession, cmd: &str, raw: &str, expected: &str) {
    let e: CommandError = err(s.execute(CommandRequest::new(cmd, j(raw))));
    assert_eq!(e.code(), expected, "命令 `{cmd}` 错误码不符：{e:?}");
}

#[test]
fn tempo_events_crud_gesture_coalesce_query_and_summary() {
    let mut s = DocumentSession::with_project(Project::new("M7 速度事件"));
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["counts"]["tempo_event_count"],
        0
    );

    let c1 = exec(
        &mut s,
        c::TEMPO_CREATE,
        r#"{"id":"tmp-late","tick":7680,"bpm":140.0}"#,
    );
    assert_eq!(c1.data["curve"], "step");
    let c2 = exec(
        &mut s,
        c::TEMPO_CREATE,
        r#"{"id":"tmp-mid","tick":3840,"bpm":96.0,"curve":"linear"}"#,
    );
    assert_eq!(c2.data["curve"], "linear");
    let c3 = exec(&mut s, c::TEMPO_CREATE, r#"{"tick":0,"bpm":110.0}"#);
    let auto_tid = ok(c3.data["event_id"].as_str().ok_or("缺少 event_id")).to_owned();

    for bad in [
        r#"{"tick":3840,"bpm":120.0}"#,
        r#"{"id":"tmp-mid","tick":960,"bpm":120.0}"#,
        r#"{"tick":-1,"bpm":120.0}"#,
        r#"{"tick":960,"bpm":10.0}"#,
        r#"{"tick":960,"bpm":1200.0}"#,
    ] {
        fail(&mut s, c::TEMPO_CREATE, bad, "validation_failed");
    }

    let list = exec(&mut s, c::PROJECT_QUERY, r#"{"path":"/tempo_events"}"#);
    assert_eq!(list.data["total"], 3);
    assert_eq!(list.data["items"][0]["id"], auto_tid);
    assert_eq!(list.data["items"][1]["id"], "tmp-mid");
    assert_eq!(list.data["items"][2]["id"], "tmp-late");
    assert_eq!(
        exec(
            &mut s,
            c::PROJECT_QUERY,
            r#"{"path":"/tempo_events/tmp-mid"}"#
        )
        .data["tempo_event"]["bpm"],
        96.0
    );
    fail(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/tempo_events/tmp-x"}"#,
        "not_found",
    );

    // tempo.update 手势合并：3 次连续拖动只占 1 条撤销记录，一步还原原值与顺序。
    let depth0 = s.history_status().undo_depth;
    let mut token = None;
    for (tick, bpm, curve) in [
        (5760_i64, 108.0, "linear"),
        (8640, 128.0, "step"),
        (9600, 150.0, "linear"),
    ] {
        let body =
            format!(r#"{{"event_id":"tmp-mid","tick":{tick},"bpm":{bpm},"curve":"{curve}"}}"#);
        let resp = exec_g(&mut s, c::TEMPO_UPDATE, &body, "drag-tempo");
        match &token {
            None => token = resp.undo_token.clone(),
            Some(prev) => assert_eq!(resp.undo_token.as_ref(), Some(prev)),
        }
    }
    assert_eq!(s.history_status().undo_depth, depth0 + 1);
    let dragged = exec(&mut s, c::PROJECT_QUERY, r#"{"path":"/tempo_events"}"#);
    assert_eq!(
        (
            &dragged.data["items"][1]["id"],
            &dragged.data["items"][2]["id"]
        ),
        (&j(r#""tmp-late""#), &j(r#""tmp-mid""#))
    );

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    let mid_id = ok(TempoEventId::new("tmp-mid"));
    let restored = ok(s
        .project()
        .and_then(|p| p.find_tempo_event(&mid_id))
        .ok_or("miss"));
    assert_eq!(
        (restored.tick, restored.bpm.as_f64(), restored.curve),
        (Tick(3840), 96.0, TempoCurve::Linear)
    );

    fail(
        &mut s,
        c::TEMPO_UPDATE,
        r#"{"event_id":"tmp-nope","bpm":120.0}"#,
        "not_found",
    );
    fail(
        &mut s,
        c::TEMPO_UPDATE,
        r#"{"event_id":"tmp-mid","tick":7680}"#,
        "validation_failed",
    );
    let del = exec(&mut s, c::TEMPO_DELETE, r#"{"event_id":"tmp-late"}"#);
    assert_eq!(del.data["deleted_event_id"], "tmp-late");
    fail(
        &mut s,
        c::TEMPO_DELETE,
        r#"{"event_id":"tmp-late"}"#,
        "not_found",
    );
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["counts"]["tempo_event_count"],
        2
    );
}

#[test]
fn timesig_events_set_update_remove_query_summary_and_batch() {
    let mut s = DocumentSession::with_project(Project::new("M7 拍号事件"));
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["counts"]["time_sig_event_count"],
        0
    );

    let ts1 = exec(
        &mut s,
        c::TIMESIG_SET,
        r#"{"id":"tsg-bar2","tick":3840,"numerator":3,"denominator":4}"#,
    );
    assert_eq!(ts1.data["event_id"], "tsg-bar2");
    let ts2 = exec(
        &mut s,
        c::TIMESIG_SET,
        r#"{"tick":7680,"numerator":6,"denominator":8}"#,
    );
    let ts2_id = ok(ts2.data["event_id"].as_str().ok_or("缺少 event_id")).to_owned();

    // 在 tick 3840 原地更新拍号并保留原 ID；按 ID 移动 ts2 至 tick 0 并改拍号。
    let upd = exec(
        &mut s,
        c::TIMESIG_SET,
        r#"{"tick":3840,"numerator":7,"denominator":8}"#,
    );
    assert_eq!(upd.data["event_id"], "tsg-bar2");
    assert_eq!(
        (&upd.data["numerator"], &upd.data["denominator"]),
        (&j("7"), &j("8"))
    );
    let _ = exec(
        &mut s,
        c::TIMESIG_SET,
        &format!(r#"{{"id":"{ts2_id}","tick":0,"numerator":5,"denominator":4}}"#),
    );

    let list = exec(&mut s, c::PROJECT_QUERY, r#"{"path":"/time_sig_events"}"#);
    assert_eq!(list.data["total"], 2);
    assert_eq!(list.data["items"][0]["id"], ts2_id);
    assert_eq!(list.data["items"][1]["id"], "tsg-bar2");
    let one = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/time_sig_events/tsg-bar2"}"#,
    );
    assert_eq!(one.data["time_sig_event"]["signature"]["numerator"], 7);
    fail(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/time_sig_events/tsg-nope"}"#,
        "not_found",
    );

    fail(
        &mut s,
        c::TIMESIG_SET,
        r#"{"tick":1920,"numerator":4}"#,
        "invalid_args",
    );
    fail(
        &mut s,
        c::TIMESIG_SET,
        r#"{"tick":1920,"numerator":4,"denominator":3}"#,
        "validation_failed",
    );
    fail(
        &mut s,
        c::TIMESIG_SET,
        r#"{"tick":-960,"numerator":4,"denominator":4}"#,
        "validation_failed",
    );
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["counts"]["time_sig_event_count"],
        2
    );

    let rm1 = exec(&mut s, c::TIMESIG_SET, r#"{"tick":3840,"remove":true}"#);
    assert_eq!(
        (&rm1.data["removed"], &rm1.data["tick"]),
        (&j("true"), &j("3840"))
    );
    let rm2 = exec(
        &mut s,
        c::TIMESIG_SET,
        &format!(r#"{{"id":"{ts2_id}","tick":999,"remove":true}}"#),
    );
    assert_eq!(
        (&rm2.data["removed"], &rm2.data["tick"]),
        (&j("true"), &j("0"))
    );
    fail(
        &mut s,
        c::TIMESIG_SET,
        r#"{"tick":3840,"remove":true}"#,
        "not_found",
    );
    fail(
        &mut s,
        c::TIMESIG_SET,
        r#"{"id":"tsg-nope","tick":0,"remove":true}"#,
        "not_found",
    );
}

#[test]
fn tempo_and_timesig_transaction_batch_undoes_in_one_step() {
    let mut s = DocumentSession::with_project(Project::new("M7 批量速度拍号"));
    let _ = exec(
        &mut s,
        c::TRANSACTION_BATCH,
        r#"{"label":"m7-tempo-batch","commands":[
            {"cmd":"tempo.create","args":{"id":"tmp-b","tick":11520,"bpm":132.0}},
            {"cmd":"timesig.set","args":{"id":"tsg-b","tick":11520,"numerator":3,"denominator":8}}
        ]}"#,
    );
    let sum1 = exec(&mut s, c::PROJECT_SUMMARY, "{}");
    assert_eq!(
        (
            &sum1.data["counts"]["tempo_event_count"],
            &sum1.data["counts"]["time_sig_event_count"]
        ),
        (&j("1"), &j("1"))
    );
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    let sum2 = exec(&mut s, c::PROJECT_SUMMARY, "{}");
    assert_eq!(
        (
            &sum2.data["counts"]["tempo_event_count"],
            &sum2.data["counts"]["time_sig_event_count"]
        ),
        (&j("0"), &j("0"))
    );
}
