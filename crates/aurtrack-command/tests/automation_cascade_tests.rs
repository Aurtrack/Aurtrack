use std::fmt::Debug;

use aurtrack_command::{CommandRequest, CommandResponse, DocumentSession, cmd_ids as c};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SYNTH_BASIC};
use serde_json::{Value, json};

fn must_ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("预期执行成功，实际失败：{err:?}"),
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
    let _ = ok(&mut s, c::PROJECT_CREATE, json!({ "name": "级联测试" }));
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
    let Some(project) = s.project() else {
        panic!("工程不存在");
    };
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
fn cascade_cleanup_on_send_track_bus_and_device_removal() {
    let mut s = base_session();
    for (id, target) in [
        ("aml-master", json!({ "type": "master_gain" })),
        (
            "aml-trk",
            json!({ "type": "track_gain", "track_id": "trk-1" }),
        ),
        (
            "aml-send",
            json!({ "type": "track_send_gain", "track_id": "trk-1", "target_bus_id": "bus-fx" }),
        ),
        (
            "aml-synth",
            json!({ "type": "device_param", "device_id": "dev-synth", "param_key": "cutoff" }),
        ),
        ("aml-bus", json!({ "type": "bus_gain", "bus_id": "bus-fx" })),
        (
            "aml-bus-dev",
            json!({ "type": "device_param", "device_id": "dev-bus-gain", "param_key": "gain" }),
        ),
    ] {
        add_lane(&mut s, id, &target);
    }

    // 增益设为 0 不删除发送；remove=true 才级联清理。
    let _ = ok(
        &mut s,
        c::TRACK_SEND_SET,
        json!({ "track_id": "trk-1", "target_bus": "bus-fx", "gain": 0.0 }),
    );
    assert!(lane_ids(&s).contains(&"aml-send".to_owned()));
    let _ = ok(
        &mut s,
        c::TRACK_SEND_SET,
        json!({ "track_id": "trk-1", "target_bus": "bus-fx", "remove": true }),
    );
    assert!(!lane_ids(&s).contains(&"aml-send".to_owned()));

    let _ = ok(
        &mut s,
        c::DEVICE_REMOVE,
        json!({ "device_id": "dev-synth" }),
    );
    assert!(!lane_ids(&s).contains(&"aml-synth".to_owned()));

    // reassign_to_master=false 且存在发送引用时删除失败并完整回滚。
    let _ = ok(
        &mut s,
        c::TRACK_SEND_SET,
        json!({ "track_id": "trk-1", "target_bus": "bus-fx", "gain": 0.4 }),
    );
    add_lane(
        &mut s,
        "aml-send-2",
        &json!({ "type": "track_send_gain", "track_id": "trk-1", "target_bus_id": "bus-fx" }),
    );
    assert_err(
        &mut s,
        c::BUS_DELETE,
        json!({ "bus_id": "bus-fx" }),
        "validation_failed",
    );
    assert!(lane_ids(&s).contains(&"aml-bus".to_owned()));

    let _ = ok(
        &mut s,
        c::BUS_DELETE,
        json!({ "bus_id": "bus-fx", "reassign_to_master": true }),
    );
    assert_eq!(lane_ids(&s), vec!["aml-master", "aml-trk"]);

    let _ = ok(
        &mut s,
        c::DEVICE_ADD_GROUP,
        json!({ "id": "dev-2", "track_id": "trk-1", "group_id": PRESET_SYNTH_BASIC }),
    );
    add_lane(
        &mut s,
        "aml-dev-2",
        &json!({ "type": "device_param", "device_id": "dev-2", "param_key": "cutoff" }),
    );
    let _ = ok(&mut s, c::TRACK_DELETE, json!({ "track_id": "trk-1" }));
    assert_eq!(lane_ids(&s), vec!["aml-master"]);
}

#[test]
fn cascade_cleanup_on_device_rebind_and_group_set_interface() {
    let mut s = base_session();
    let _ = ok(
        &mut s,
        c::GROUP_DUPLICATE,
        json!({ "source_group_id": PRESET_FX_GAIN, "new_group_id": "grp-c", "name": "自定义增益" }),
    );
    let _ = ok(
        &mut s,
        c::GROUP_DISCONNECT,
        json!({ "group_id": "grp-c", "from_node": "in", "from_port": "gain", "to_node": "amp", "to_port": "gain" }),
    );
    let _ = ok(
        &mut s,
        c::GROUP_SET_INTERFACE,
        json!({
            "group_id": "grp-c",
            "inputs": [
                { "id": "audio", "name": "输入", "socket_type": "audio_stereo" },
                { "id": "gain", "name": "增益", "socket_type": "control", "min": 0.0, "max": 4.0 },
                { "id": "keep", "name": "保留", "socket_type": "int", "min": 0.0, "max": 8.0 },
                { "id": "drop_me", "name": "移除", "socket_type": "control", "min": 0.0, "max": 1.0 }
            ]
        }),
    );
    let _ = ok(
        &mut s,
        c::DEVICE_REBIND_GROUP,
        json!({ "node_id": "dev-bus-gain", "group_id": "grp-c" }),
    );
    for (lid, key) in [("aml-g", "gain"), ("aml-k", "keep"), ("aml-d", "drop_me")] {
        add_lane(
            &mut s,
            lid,
            &json!({ "type": "device_param", "device_id": "dev-bus-gain", "param_key": key }),
        );
    }

    // gain 改为非标量 audio_stereo，drop_me 移除，keep 保留。
    let _ = ok(
        &mut s,
        c::GROUP_SET_INTERFACE,
        json!({
            "group_id": "grp-c",
            "inputs": [
                { "id": "audio", "name": "输入", "socket_type": "audio_stereo" },
                { "id": "gain", "name": "侧链", "socket_type": "audio_stereo" },
                { "id": "keep", "name": "保留", "socket_type": "int", "min": 0.0, "max": 8.0 }
            ]
        }),
    );
    assert_eq!(lane_ids(&s), vec!["aml-k"]);

    // make_single_user 保留接口与通道；重绑定回 PRESET_FX_GAIN 清理缺失端口 keep。
    let _ = ok(
        &mut s,
        c::DEVICE_REBIND_GROUP,
        json!({ "node_id": "dev-bus-gain", "make_single_user": true }),
    );
    assert_eq!(lane_ids(&s), vec!["aml-k"]);
    let _ = ok(
        &mut s,
        c::DEVICE_REBIND_GROUP,
        json!({ "node_id": "dev-bus-gain", "group_id": PRESET_FX_GAIN }),
    );
    assert_eq!(lane_ids(&s), Vec::<String>::new());
}

#[test]
fn summary_and_query_expose_automation_lanes_and_points() {
    let mut s = base_session();
    assert_eq!(
        ok(&mut s, c::PROJECT_SUMMARY, json!({})).data["automation_lane_count"],
        0
    );
    let _ = ok(
        &mut s,
        c::AUTOMATION_LANE_CREATE,
        json!({
            "lane_id": "aml-1",
            "target": { "type": "track_gain", "track_id": "trk-1" },
            "points": [
                { "id": "amp-1", "tick": 0, "value": 0.2 },
                { "id": "amp-2", "tick": 480, "value": 0.6 },
                { "id": "amp-3", "tick": 960, "value": 1.0 }
            ]
        }),
    );
    add_lane(&mut s, "aml-2", &json!({ "type": "master_pan" }));

    assert_eq!(
        ok(&mut s, c::PROJECT_SUMMARY, json!({})).data["automation_lane_count"],
        2
    );

    let compact = ok(
        &mut s,
        c::PROJECT_QUERY,
        json!({ "path": "/automation", "offset": 0, "limit": 1 }),
    );
    assert_eq!(
        (&compact.data["total"], &compact.data["items"][0]["id"]),
        (&json!(2), &json!("aml-1"))
    );
    assert_eq!(compact.data["items"][0]["point_count"], 3);
    assert!(compact.data["items"][0].get("points").is_none());

    let detailed = ok(
        &mut s,
        c::PROJECT_QUERY,
        json!({ "path": "/automation", "detailed": true }),
    );
    assert_eq!(
        detailed.data["items"][0]["points"].as_array().map(Vec::len),
        Some(3)
    );

    let single = ok(
        &mut s,
        c::PROJECT_QUERY,
        json!({ "path": "/automation/aml-1", "offset": 1, "limit": 1 }),
    );
    assert_eq!(
        (
            &single.data["lane"]["points_total"],
            &single.data["lane"]["points"][0]["id"]
        ),
        (&json!(3), &json!("amp-2"))
    );
    assert_err(
        &mut s,
        c::PROJECT_QUERY,
        json!({ "path": "/automation/aml-nope" }),
        "not_found",
    );
}
