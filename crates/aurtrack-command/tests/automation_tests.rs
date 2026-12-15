use std::fmt::Debug;

use aurtrack_command::{
    CommandRequest, CommandResponse, DocumentSession, UndoPolicy, cmd_ids as c, find_by_mcp_name,
    find_command,
};
use aurtrack_core::{AutomationLaneId, Tick};
use aurtrack_doc::AutomationCurve;
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SYNTH_BASIC};
use serde_json::{Value, json};

fn must_ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("预期执行成功，实际失败：{err:?}"),
    }
}

fn must_some<T>(option: Option<T>, msg: &str) -> T {
    match option {
        Some(value) => value,
        None => panic!("{msg}"),
    }
}

fn ok(s: &mut DocumentSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(s.execute(CommandRequest::new(cmd, args)))
}

fn assert_err(s: &mut DocumentSession, cmd: &str, args: Value, expected_code: &str) {
    match s.execute(CommandRequest::new(cmd, args)) {
        Ok(val) => panic!("预期命令 `{cmd}` 失败（{expected_code}），实际成功：{val:?}"),
        Err(err) => assert_eq!(err.code(), expected_code, "错误码不匹配：{err:?}"),
    }
}

fn base_session() -> DocumentSession {
    let mut s = DocumentSession::new();
    let _ = ok(&mut s, c::PROJECT_CREATE, json!({ "name": "自动化测试" }));
    let _ = ok(
        &mut s,
        c::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "主奏", "kind": "midi" }),
    );
    let _ = ok(
        &mut s,
        c::BUS_CREATE,
        json!({ "id": "bus-fx", "name": "效果总线" }),
    );
    let _ = ok(
        &mut s,
        c::TRACK_SEND_SET,
        json!({ "track_id": "trk-1", "target_bus": "bus-fx", "gain": 0.5 }),
    );
    let _ = ok(
        &mut s,
        c::DEVICE_ADD_GROUP,
        json!({ "id": "dev-synth", "track_id": "trk-1", "group_id": PRESET_SYNTH_BASIC }),
    );
    let _ = ok(
        &mut s,
        c::DEVICE_ADD_GROUP,
        json!({ "id": "dev-bus-gain", "bus_id": "bus-fx", "group_id": PRESET_FX_GAIN }),
    );
    s
}

fn lane_ids(s: &DocumentSession) -> Vec<String> {
    let project = must_some(s.project(), "工程不存在");
    project
        .automation
        .iter()
        .map(|l| l.id.to_string())
        .collect()
}

fn add_lane(s: &mut DocumentSession, id: &str, target: &Value) {
    let _ = ok(
        s,
        c::AUTOMATION_LANE_CREATE,
        json!({ "lane_id": id, "target": target }),
    );
}

#[test]
fn registry_lists_six_automation_commands_with_expected_undo_policies() {
    let specs = [
        (
            c::AUTOMATION_LANE_CREATE,
            "aurtrack_automation_lane_create",
            UndoPolicy::Snapshot,
        ),
        (
            c::AUTOMATION_LANE_DELETE,
            "aurtrack_automation_lane_delete",
            UndoPolicy::Snapshot,
        ),
        (
            c::AUTOMATION_LANE_SET_ENABLED,
            "aurtrack_automation_lane_set_enabled",
            UndoPolicy::Snapshot,
        ),
        (
            c::AUTOMATION_POINT_ADD,
            "aurtrack_automation_point_add",
            UndoPolicy::Snapshot,
        ),
        (
            c::AUTOMATION_POINT_UPDATE,
            "aurtrack_automation_point_update",
            UndoPolicy::CoalesceByGesture,
        ),
        (
            c::AUTOMATION_POINT_DELETE,
            "aurtrack_automation_point_delete",
            UndoPolicy::Snapshot,
        ),
    ];
    for (id, mcp, undo) in specs {
        let spec = must_some(find_command(id), "缺少自动化命令规范");
        assert_eq!((spec.mcp_name, spec.undo), (mcp, undo));
        assert_eq!(find_by_mcp_name(mcp).map(|item| item.id), Some(id));
    }
}

#[test]
fn automation_crud_sorting_and_not_found() {
    let mut s = base_session();
    let created = ok(
        &mut s,
        c::AUTOMATION_LANE_CREATE,
        json!({
            "target": { "type": "track_gain", "track_id": "trk-1" },
            "points": [
                { "tick": 960, "value": 0.25, "curve": "step" },
                { "id": "amp-0", "tick": 0, "value": 1.0 }
            ]
        }),
    );
    let lid = must_some(created.data["lane_id"].as_str(), "缺少 lane_id").to_owned();
    assert!(lid.starts_with("aml-"));
    assert_eq!(
        (&created.data["enabled"], &created.data["point_count"]),
        (&json!(true), &json!(2))
    );

    let lane_key = must_ok(AutomationLaneId::new(&lid));
    let lane = must_some(
        must_some(s.project(), "缺工程").find_automation_lane(&lane_key),
        "缺通道",
    );
    assert_eq!(
        (lane.points[0].tick, lane.points[1].tick),
        (Tick(0), Tick(960))
    );
    assert_eq!(lane.points[1].curve, AutomationCurve::Step);

    let toggled = ok(
        &mut s,
        c::AUTOMATION_LANE_SET_ENABLED,
        json!({ "lane_id": lid, "enabled": false }),
    );
    assert_eq!(toggled.data["enabled"], false);

    let added = ok(
        &mut s,
        c::AUTOMATION_POINT_ADD,
        json!({ "lane_id": lid, "tick": 480, "value": 0.6, "point_id": "amp-mid" }),
    );
    assert_eq!(
        (&added.data["point_count"], &added.data["curve"]),
        (&json!(3), &json!("linear"))
    );

    let upd = ok(
        &mut s,
        c::AUTOMATION_POINT_UPDATE,
        json!({ "lane_id": lid, "point_id": "amp-mid", "tick": 1920, "value": 0.8, "curve": "smooth" }),
    );
    assert_eq!(
        (&upd.data["tick"], &upd.data["curve"]),
        (&json!(1920), &json!("smooth"))
    );

    let del_pt = ok(
        &mut s,
        c::AUTOMATION_POINT_DELETE,
        json!({ "lane_id": lid, "point_id": "amp-mid" }),
    );
    assert_eq!(del_pt.data["point_count"], 2);
    assert_err(
        &mut s,
        c::AUTOMATION_POINT_DELETE,
        json!({ "lane_id": lid, "point_id": "amp-x" }),
        "not_found",
    );
    assert_err(
        &mut s,
        c::AUTOMATION_LANE_DELETE,
        json!({ "lane_id": "aml-x" }),
        "not_found",
    );

    let del_lane = ok(&mut s, c::AUTOMATION_LANE_DELETE, json!({ "lane_id": lid }));
    assert_eq!(del_lane.data["removed_point_count"], 2);
    assert_eq!(lane_ids(&s), Vec::<String>::new());
}

#[test]
fn dry_run_and_gesture_coalescing_on_point_update() {
    let mut s = base_session();
    add_lane(
        &mut s,
        "aml-pan",
        &json!({ "type": "track_pan", "track_id": "trk-1" }),
    );
    let _ = ok(
        &mut s,
        c::AUTOMATION_POINT_ADD,
        json!({ "lane_id": "aml-pan", "point_id": "amp-1", "tick": 0, "value": 0.0 }),
    );
    let (rev_before, depth_before) = (s.revision(), s.history_status().undo_depth);

    let dry_req = CommandRequest::new(
        c::AUTOMATION_POINT_UPDATE,
        json!({ "lane_id": "aml-pan", "point_id": "amp-1", "value": 0.9 }),
    )
    .with_dry_run(true);
    assert!(must_ok(s.execute(dry_req)).dry_run);
    assert_eq!(
        (s.revision(), s.history_status().undo_depth),
        (rev_before, depth_before)
    );

    for val in [0.2, 0.4, -0.5] {
        let req = CommandRequest::new(
            c::AUTOMATION_POINT_UPDATE,
            json!({ "lane_id": "aml-pan", "point_id": "amp-1", "value": val }),
        )
        .with_gesture_id("drag-1");
        let _ = must_ok(s.execute(req));
    }
    assert_eq!(s.history_status().undo_depth, depth_before + 1);

    let _ = ok(&mut s, c::HISTORY_UNDO, json!({}));
    let key = must_ok(AutomationLaneId::new("aml-pan"));
    let lane = must_some(
        must_some(s.project(), "缺工程").find_automation_lane(&key),
        "缺通道",
    );
    assert!((lane.points[0].value - 0.0).abs() < 1e-12);
}

#[test]
fn replace_at_tick_and_validation_rejections() {
    let mut s = base_session();
    add_lane(
        &mut s,
        "aml-gain",
        &json!({ "type": "track_gain", "track_id": "trk-1" }),
    );
    assert_err(
        &mut s,
        c::AUTOMATION_LANE_CREATE,
        json!({ "target": { "type": "track_gain", "track_id": "trk-1" } }),
        "validation_failed",
    );

    let _ = ok(
        &mut s,
        c::AUTOMATION_POINT_ADD,
        json!({ "lane_id": "aml-gain", "point_id": "amp-1", "tick": 480, "value": 0.5 }),
    );
    assert_err(
        &mut s,
        c::AUTOMATION_POINT_ADD,
        json!({ "lane_id": "aml-gain", "tick": 480, "value": 0.9 }),
        "validation_failed",
    );

    let kept_id = ok(
        &mut s,
        c::AUTOMATION_POINT_ADD,
        json!({ "lane_id": "aml-gain", "tick": 480, "value": 0.9, "curve": "smooth", "replace_at_tick": true }),
    );
    assert_eq!(
        (&kept_id.data["point_id"], &kept_id.data["point_count"]),
        (&json!("amp-1"), &json!(1))
    );

    let renamed = ok(
        &mut s,
        c::AUTOMATION_POINT_ADD,
        json!({ "lane_id": "aml-gain", "tick": 480, "value": 0.8, "point_id": "amp-r", "replace_at_tick": true }),
    );
    assert_eq!(
        (&renamed.data["point_id"], &renamed.data["point_count"]),
        (&json!("amp-r"), &json!(1))
    );

    let _ = ok(
        &mut s,
        c::AUTOMATION_POINT_ADD,
        json!({ "lane_id": "aml-gain", "point_id": "amp-2", "tick": 960, "value": 0.7 }),
    );
    for (cmd, args) in [
        (
            c::AUTOMATION_POINT_ADD,
            json!({ "lane_id": "aml-gain", "tick": 1440, "value": -0.1 }),
        ),
        (
            c::AUTOMATION_POINT_ADD,
            json!({ "lane_id": "aml-gain", "tick": -10, "value": 0.5 }),
        ),
        (
            c::AUTOMATION_POINT_UPDATE,
            json!({ "lane_id": "aml-gain", "point_id": "amp-2", "tick": 480 }),
        ),
        (
            c::AUTOMATION_LANE_CREATE,
            json!({ "target": { "type": "track_pan", "track_id": "trk-1" }, "points": [{ "tick": 0, "value": 1.5 }] }),
        ),
    ] {
        assert_err(&mut s, cmd, args, "validation_failed");
    }
}
