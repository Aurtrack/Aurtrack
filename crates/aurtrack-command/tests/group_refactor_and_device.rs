use std::collections::BTreeMap;
use std::fmt::Debug;

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, DocumentSession, cmd_ids};
use aurtrack_core::{BusId, GroupId, NodeId, TrackId};
use aurtrack_doc::DeviceSlot;
use aurtrack_graph::{
    PRESET_FX_DELAY, PRESET_FX_GAIN, PRESET_FX_LOWPASS, PRESET_FX_REVERB, PRESET_SYNTH_BASIC,
};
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

fn new_session() -> DocumentSession {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "重构与设备管理测试" }),
    );
    session
}

#[test]
fn wrap_selection_deduplicates_fanout_and_unwrap_roundtrips_cleanly() {
    let mut session = new_session();
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({
            "source_group_id": PRESET_FX_LOWPASS,
            "new_group_id": "grp-lp-work",
            "name": "低通工作副本"
        }),
    );

    let lp_gid = must_ok(GroupId::new("grp-lp-work"));
    let orig = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&lp_gid))
            .cloned()
            .ok_or("missing"),
    );
    let orig_types = node_type_histogram(&orig.graph.nodes);

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_WRAP_SELECTION,
            json!({ "group_id": "grp-lp-work", "node_ids": ["in", "split"] })
        )
        .code(),
        "validation_failed"
    );

    let wrapped = exec_ok(
        &mut session,
        cmd_ids::GROUP_WRAP_SELECTION,
        json!({
            "group_id": "grp-lp-work",
            "node_ids": ["lpf_l", "lpf_r", "pan_l", "pan_r"],
            "new_group_id": "grp-dual-lpf",
            "name": "双声道滤波核心"
        }),
    );
    assert_eq!(wrapped.data["wrapped_node_count"], 4);
    let wrapper_id = wrapped.data["wrapper_node_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    let sub_gid = must_ok(GroupId::new("grp-dual-lpf"));
    let sub_group = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&sub_gid))
            .ok_or("missing"),
    );
    assert!(!sub_group.is_instrument);
    assert_eq!(sub_group.interface.inputs.len(), 4);
    assert_eq!(sub_group.interface.outputs.len(), 2);
    let cutoff = must_ok(sub_group.interface.find_input("cutoff").ok_or("no cutoff"));
    assert_eq!(cutoff.min, Some(20.0));
    assert_eq!(cutoff.max, Some(20_000.0));

    let unwrapped = exec_ok(
        &mut session,
        cmd_ids::GROUP_UNWRAP_NODE,
        json!({ "group_id": "grp-lp-work", "node_id": wrapper_id }),
    );
    assert_eq!(
        unwrapped.data["expanded_node_ids"].as_array().map(Vec::len),
        Some(4)
    );
    let after = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&lp_gid))
            .ok_or("missing"),
    );
    assert_eq!(after.graph.nodes.len(), orig.graph.nodes.len());
    assert_eq!(after.graph.connections.len(), orig.graph.connections.len());
    assert_eq!(node_type_histogram(&after.graph.nodes), orig_types);
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_UNWRAP_NODE,
            json!({ "group_id": "grp-lp-work", "node_id": "split" })
        )
        .code(),
        "validation_failed"
    );
}

#[test]
fn wrap_selection_rejects_cyclic_split_and_wraps_repeat_zone() {
    let mut session = new_session();
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({
            "source_group_id": PRESET_FX_LOWPASS,
            "new_group_id": "grp-cyc",
            "name": "环切检测组"
        }),
    );
    // 选中 split 与 mix 却跳过中间滤波/声像，封装后会在父图形成环路，须自动拒绝并回滚。
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_WRAP_SELECTION,
            json!({ "group_id": "grp-cyc", "node_ids": ["split", "mix"] })
        )
        .code(),
        "validation_failed"
    );

    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({
            "source_group_id": PRESET_FX_REVERB,
            "new_group_id": "grp-rev-work",
            "name": "混响工作副本"
        }),
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_WRAP_SELECTION,
            json!({ "group_id": "grp-rev-work", "node_ids": ["rep_in", "tap_step"] })
        )
        .code(),
        "validation_failed"
    );

    let wrapped = exec_ok(
        &mut session,
        cmd_ids::GROUP_WRAP_SELECTION,
        json!({
            "group_id": "grp-rev-work",
            "node_ids": [
                "rep_in", "rep_out", "tap_step", "tap_factor", "tap_time_raw", "tap_time",
                "tap_delay", "tap_split", "damp_l", "damp_r", "pan_l", "pan_r",
                "tap_stereo", "tap_gain", "accum_next"
            ],
            "new_group_id": "grp-rev-core",
            "name": "混响迭代核心"
        }),
    );
    let wrapper_id = wrapped.data["wrapper_node_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let unwrapped = exec_ok(
        &mut session,
        cmd_ids::GROUP_UNWRAP_NODE,
        json!({ "group_id": "grp-rev-work", "node_id": wrapper_id }),
    );
    assert_eq!(
        unwrapped.data["expanded_node_ids"].as_array().map(Vec::len),
        Some(15)
    );
}

#[test]
fn unwrap_passthrough_group_bridges_external_wires() {
    let mut session = new_session();
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_GRAPH,
        json!({
            "group_id": "grp-pass",
            "name": "直通组",
            "create_if_missing": true,
            "interface": {
                "inputs": [{ "id": "audio", "name": "输入", "socket_type": "audio_stereo" }],
                "outputs": [{ "id": "audio", "name": "输出", "socket_type": "audio_stereo" }]
            },
            "graph": {
                "nodes": {
                    "g_in": { "id": "g_in", "type_id": "group.input" },
                    "g_out": { "id": "g_out", "type_id": "group.output" }
                },
                "connections": [
                    { "from": { "node": "g_in", "port": "audio" }, "to": { "node": "g_out", "port": "audio" } }
                ]
            }
        }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({ "source_group_id": PRESET_FX_GAIN, "new_group_id": "grp-host", "name": "宿主组" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-host", "node_id": "pass_inst", "type_id": "node.group", "group_ref": "grp-pass" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_CONNECT,
        json!({ "group_id": "grp-host", "from_node": "in", "from_port": "audio", "to_node": "pass_inst", "to_port": "audio" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_CONNECT,
        json!({ "group_id": "grp-host", "from_node": "pass_inst", "from_port": "audio", "to_node": "amp", "to_port": "audio" }),
    );

    let unwrapped = exec_ok(
        &mut session,
        cmd_ids::GROUP_UNWRAP_NODE,
        json!({ "group_id": "grp-host", "node_id": "pass_inst" }),
    );
    assert_eq!(
        unwrapped.data["expanded_node_ids"].as_array().map(Vec::len),
        Some(0)
    );
    let host_gid = must_ok(GroupId::new("grp-host"));
    let host_group = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&host_gid))
            .ok_or("missing"),
    );
    assert!(host_group.graph.connections.iter().any(|c| {
        c.from.node.as_str() == "in"
            && c.from.port == "audio"
            && c.to.node.as_str() == "amp"
            && c.to.port == "audio"
    }));
}

#[test]
fn device_rebind_single_user_and_rebind_existing() {
    let mut session = new_session();
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "主奏轨", "kind": "midi" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "dev-syn", "track_id": "trk-1", "group_id": PRESET_SYNTH_BASIC }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "dev-lp", "track_id": "trk-1", "group_id": PRESET_FX_LOWPASS }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_CLAP,
        json!({
            "id": "dev-clap",
            "track_id": "trk-1",
            "plugin_id": "org.test.eq",
            "plugin_path": "/plugins/eq.clap",
            "name": "Test EQ"
        }),
    );

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::DEVICE_REBIND_GROUP,
            json!({ "node_id": "dev-clap", "group_id": PRESET_FX_GAIN })
        )
        .code(),
        "validation_failed"
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::DEVICE_REBIND_GROUP,
            json!({ "node_id": "dev-missing", "group_id": PRESET_FX_GAIN })
        )
        .code(),
        "not_found"
    );

    let single = exec_ok(
        &mut session,
        cmd_ids::DEVICE_REBIND_GROUP,
        json!({ "node_id": "dev-syn", "make_single_user": true, "new_name": "独享合成器" }),
    );
    assert_eq!(single.data["old_group_id"], PRESET_SYNTH_BASIC);
    assert_eq!(single.data["duplicated"], true);
    let new_gid_str = single.data["group_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_ne!(new_gid_str, PRESET_SYNTH_BASIC);
    let new_gid = must_ok(GroupId::new(new_gid_str.as_str()));
    assert_eq!(
        session
            .project()
            .and_then(|p| p.groups.get(&new_gid))
            .map(|g| g.name.as_str()),
        Some("独享合成器")
    );

    let rebound = exec_ok(
        &mut session,
        cmd_ids::DEVICE_REBIND_GROUP,
        json!({ "node_id": "dev-lp", "group_id": PRESET_FX_DELAY }),
    );
    assert_eq!(rebound.data["duplicated"], false);
    assert_eq!(rebound.data["group_id"], PRESET_FX_DELAY);
    let proj = must_ok(session.project().ok_or("missing"));
    let trk = must_ok(
        proj.find_track(&must_ok(TrackId::new("trk-1")))
            .ok_or("no trk"),
    );
    assert!(matches!(
        &trk.devices[1],
        DeviceSlot::NodeGroup { group_id, .. } if group_id.as_str() == PRESET_FX_DELAY
    ));
}

#[test]
fn device_reorder_on_track_and_bus() {
    let mut session = new_session();
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "主奏轨", "kind": "midi" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::BUS_CREATE,
        json!({ "id": "bus-fx", "name": "效果总线" }),
    );
    for (id, group) in [
        ("dev-a", PRESET_SYNTH_BASIC),
        ("dev-b", PRESET_FX_LOWPASS),
        ("dev-c", PRESET_FX_GAIN),
    ] {
        let _ = exec_ok(
            &mut session,
            cmd_ids::DEVICE_ADD_GROUP,
            json!({ "id": id, "track_id": "trk-1", "group_id": group }),
        );
    }
    for (id, group) in [("bus-1", PRESET_FX_GAIN), ("bus-2", PRESET_FX_DELAY)] {
        let _ = exec_ok(
            &mut session,
            cmd_ids::DEVICE_ADD_GROUP,
            json!({ "id": id, "bus_id": "bus-fx", "group_id": group }),
        );
    }

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::DEVICE_REORDER,
            json!({ "target_id": "trk-1", "node_id": "dev-a", "new_index": 3 })
        )
        .code(),
        "invalid_args"
    );
    let moved_trk = exec_ok(
        &mut session,
        cmd_ids::DEVICE_REORDER,
        json!({ "target_id": "trk-1", "node_id": "dev-c", "new_index": 0 }),
    );
    assert_eq!(moved_trk.data["old_index"], 2);
    assert_eq!(moved_trk.data["new_index"], 0);

    let moved_bus = exec_ok(
        &mut session,
        cmd_ids::DEVICE_REORDER,
        json!({ "target_id": "bus-fx", "node_id": "bus-1", "new_index": 1 }),
    );
    assert_eq!(moved_bus.data["old_index"], 0);
    assert_eq!(moved_bus.data["new_index"], 1);

    let proj = must_ok(session.project().ok_or("missing"));
    let trk = must_ok(
        proj.find_track(&must_ok(TrackId::new("trk-1")))
            .ok_or("no trk"),
    );
    let trk_ids: Vec<&str> = trk.devices.iter().map(|d| d.id().as_str()).collect();
    assert_eq!(trk_ids, vec!["dev-c", "dev-a", "dev-b"]);

    let bus = must_ok(
        proj.find_bus(&must_ok(BusId::new("bus-fx")))
            .ok_or("no bus"),
    );
    let bus_ids: Vec<&str> = bus.devices.iter().map(|d| d.id().as_str()).collect();
    assert_eq!(bus_ids, vec!["bus-2", "bus-1"]);
}

fn node_type_histogram(nodes: &BTreeMap<NodeId, aurtrack_graph::Node>) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for node in nodes.values() {
        *counts.entry(node.type_id.clone()).or_insert(0) += 1;
    }
    counts
}
