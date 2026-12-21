use std::fmt::Debug;

use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, DocumentSession, cmd_ids, find_by_mcp_name,
    find_command,
};
use aurtrack_core::{GroupId, NodeId};
use aurtrack_doc::Project;
use aurtrack_graph::{PRESET_FX_DELAY, PRESET_FX_GAIN, PRESET_FX_LOWPASS};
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

fn session_with_gain_copy(group_id: &str) -> DocumentSession {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "节点图编辑测试" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({
            "source_group_id": PRESET_FX_GAIN,
            "new_group_id": group_id,
            "name": "可编辑增益组"
        }),
    );
    session
}

#[test]
fn all_fifteen_new_commands_have_exact_mcp_bijection_and_object_schemas() {
    let pairs = [
        (cmd_ids::GROUP_ADD_NODE, "aurtrack_group_add_node"),
        (
            cmd_ids::GROUP_ADD_REPEAT_ZONE,
            "aurtrack_group_add_repeat_zone",
        ),
        (cmd_ids::GROUP_REMOVE_NODES, "aurtrack_group_remove_nodes"),
        (
            cmd_ids::GROUP_DUPLICATE_NODES,
            "aurtrack_group_duplicate_nodes",
        ),
        (
            cmd_ids::GROUP_SET_NODE_PARAM,
            "aurtrack_group_set_node_param",
        ),
        (
            cmd_ids::GROUP_SET_NODE_BYPASS,
            "aurtrack_group_set_node_bypass",
        ),
        (cmd_ids::GROUP_CONNECT, "aurtrack_group_connect"),
        (cmd_ids::GROUP_DISCONNECT, "aurtrack_group_disconnect"),
        (
            cmd_ids::GROUP_SET_CONNECTION_MUTED,
            "aurtrack_group_set_connection_muted",
        ),
        (cmd_ids::GROUP_SET_INTERFACE, "aurtrack_group_set_interface"),
        (
            cmd_ids::GROUP_WRAP_SELECTION,
            "aurtrack_group_wrap_selection",
        ),
        (cmd_ids::GROUP_UNWRAP_NODE, "aurtrack_group_unwrap_node"),
        (cmd_ids::GROUP_RESET_BUILTIN, "aurtrack_group_reset_builtin"),
        (cmd_ids::DEVICE_REBIND_GROUP, "aurtrack_device_rebind_group"),
        (cmd_ids::DEVICE_REORDER, "aurtrack_device_reorder"),
    ];
    for (id, mcp) in pairs {
        let Some(spec) = find_command(id) else {
            panic!("缺少命令规范：{id}");
        };
        assert_eq!(spec.mcp_name, mcp);
        assert_eq!(find_by_mcp_name(mcp).map(|s| s.id), Some(id));
        let schema = must_ok(serde_json::to_value(spec.args_schema()));
        assert_eq!(schema["type"], "object");
    }
}

#[test]
fn group_add_node_remove_nodes_and_bypass_invariants() {
    let mut session = session_with_gain_copy("grp-edit");

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_ADD_NODE,
            json!({ "group_id": "grp-edit", "type_id": "unknown.node" })
        )
        .code(),
        "validation_failed"
    );
    for forbidden in [
        "zone.repeat.input",
        "zone.repeat.output",
        "audio.input",
        "audio.output",
    ] {
        assert_eq!(
            exec_err(
                &mut session,
                cmd_ids::GROUP_ADD_NODE,
                json!({ "group_id": "grp-edit", "type_id": forbidden })
            )
            .code(),
            "validation_failed"
        );
    }
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_ADD_NODE,
            json!({ "group_id": "grp-edit", "type_id": "node.group" })
        )
        .code(),
        "invalid_args"
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_ADD_NODE,
            json!({ "group_id": "grp-edit", "type_id": "node.group", "group_ref": "grp-edit" })
        )
        .code(),
        "validation_failed"
    );

    let added = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-edit", "type_id": "math.mul", "params": { "a": 2.0, "b": 0.5 } }),
    );
    let mul_id = added.data["node_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_ne!(mul_id, "");

    let bypassed = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_NODE_BYPASS,
        json!({ "group_id": "grp-edit", "node_id": mul_id, "bypassed": true }),
    );
    assert_eq!(bypassed.data["bypassed"], true);
    for boundary in ["in", "out"] {
        assert_eq!(
            exec_err(
                &mut session,
                cmd_ids::GROUP_SET_NODE_BYPASS,
                json!({ "group_id": "grp-edit", "node_id": boundary, "bypassed": true })
            )
            .code(),
            "validation_failed"
        );
    }

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_REMOVE_NODES,
            json!({ "group_id": "grp-edit", "node_ids": ["out"] })
        )
        .code(),
        "validation_failed"
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-edit", "node_id": "out-2", "type_id": "group.output" }),
    );
    let removed = exec_ok(
        &mut session,
        cmd_ids::GROUP_REMOVE_NODES,
        json!({ "group_id": "grp-edit", "node_ids": ["amp", "out-2"] }),
    );
    assert_eq!(removed.data["removed_connection_count"], 3);
}

#[test]
fn repeat_zone_defaults_add_param_sync_duplicate_and_paired_removal() {
    let mut session = session_with_gain_copy("grp-rep");

    // 省略参数时默认 iterations=4、单携带槽 accum 与自动生成 zone_id。
    let default_rz = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_REPEAT_ZONE,
        json!({ "group_id": "grp-rep" }),
    );
    assert_eq!(default_rz.data["iterations"], 4);
    assert_ne!(default_rz.data["zone_id"].as_str().unwrap_or_default(), "");

    let added = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_REPEAT_ZONE,
        json!({
            "group_id": "grp-rep",
            "zone_id": "loop_a",
            "iterations": 3,
            "carry_slots": [
                { "id": "accum", "name": "累加", "socket_type": "audio_stereo" },
                { "id": "aux", "name": "辅助", "socket_type": "control", "default_value": 0.5 }
            ]
        }),
    );
    let in_id = added.data["input_node_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let out_id = added.data["output_node_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    for port in ["accum", "aux"] {
        let _ = exec_ok(
            &mut session,
            cmd_ids::GROUP_CONNECT,
            json!({
                "group_id": "grp-rep",
                "from_node": in_id,
                "from_port": port,
                "to_node": out_id,
                "to_port": port
            }),
        );
    }

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_DUPLICATE_NODES,
            json!({ "group_id": "grp-rep", "node_ids": [in_id] })
        )
        .code(),
        "validation_failed"
    );

    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_NODE_PARAM,
        json!({
            "group_id": "grp-rep",
            "node_id": in_id,
            "repeat_zone": {
                "zone_id": "loop_a",
                "iterations": 6,
                "carry_slots": [
                    { "id": "accum", "name": "累加", "socket_type": "audio_stereo" }
                ]
            }
        }),
    );
    let gid = must_ok(GroupId::new("grp-rep"));
    let out_nid = must_ok(NodeId::new(out_id.as_str()));
    let grp = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&gid))
            .ok_or("missing"),
    );
    assert_eq!(
        grp.graph
            .nodes
            .get(&out_nid)
            .and_then(|n| n.repeat_zone.as_ref())
            .map(|z| z.iterations),
        Some(6)
    );
    assert!(
        !grp.graph
            .connections
            .iter()
            .any(|c| c.from.port == "aux" || c.to.port == "aux")
    );

    let dup = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE_NODES,
        json!({ "group_id": "grp-rep", "node_ids": ["in", in_id, out_id] }),
    );
    assert_eq!(dup.data["new_node_ids"].as_array().map(Vec::len), Some(2));
    assert_eq!(dup.data["duplicated_connection_count"], 1);

    let rem = exec_ok(
        &mut session,
        cmd_ids::GROUP_REMOVE_NODES,
        json!({ "group_id": "grp-rep", "node_ids": [in_id] }),
    );
    assert_eq!(
        rem.data["removed_node_ids"].as_array().map_or(0, Vec::len),
        2
    );
}

#[test]
fn set_node_param_gesture_coalescing_asset_group_ref_and_dry_run() {
    let mut session = session_with_gain_copy("grp-param");
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-param", "node_id": "smp", "type_id": "buffer.sample", "asset_ref": "ast-1" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-param", "node_id": "sub", "type_id": "node.group", "group_ref": PRESET_FX_LOWPASS }),
    );

    // dry_run 预演不改动版本与撤销栈。
    let rev_before = session.revision();
    let depth_before = session.history_status().undo_depth;
    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::GROUP_SET_NODE_PARAM,
                json!({ "group_id": "grp-param", "node_id": "amp", "param": "gain", "value": 2.5 }),
            )
            .with_dry_run(true),
        ),
    );
    assert!(dry.dry_run && dry.undo_token.is_none());
    assert_eq!(session.revision(), rev_before);
    assert_eq!(session.history_status().undo_depth, depth_before);

    // 连续 4 次同 gesture_id 合并为 1 条撤销记录。
    let mut first_token = None;
    for gain in [0.5, 1.0, 1.5, 2.0] {
        let resp = must_ok(
            session.execute(
                CommandRequest::new(
                    cmd_ids::GROUP_SET_NODE_PARAM,
                    json!({ "group_id": "grp-param", "node_id": "amp", "param": "gain", "value": gain }),
                )
                .with_gesture_id("drag-amp-gain"),
            ),
        );
        match &first_token {
            None => first_token = resp.undo_token.clone(),
            Some(tok) => assert_eq!(resp.undo_token.as_ref(), Some(tok)),
        }
    }
    assert_eq!(session.history_status().undo_depth, depth_before + 1);
    let _ = exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(session.history_status().undo_depth, depth_before);

    // 设置后清空 param、清空 asset_ref、切换 group_ref。
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_NODE_PARAM,
        json!({ "group_id": "grp-param", "node_id": "amp", "param": "gain", "value": 3.0 }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_NODE_PARAM,
        json!({ "group_id": "grp-param", "node_id": "amp", "param": "gain" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_NODE_PARAM,
        json!({ "group_id": "grp-param", "node_id": "smp", "clear_asset_ref": true }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_NODE_PARAM,
        json!({ "group_id": "grp-param", "node_id": "sub", "group_ref": PRESET_FX_DELAY }),
    );

    let gid = must_ok(GroupId::new("grp-param"));
    let grp = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&gid))
            .ok_or("missing"),
    );
    assert!(
        !grp.graph.nodes[&must_ok(NodeId::new("amp"))]
            .params
            .contains_key("gain")
    );
    assert_eq!(
        grp.graph.nodes[&must_ok(NodeId::new("smp"))].asset_ref,
        None
    );
    assert_eq!(
        grp.graph.nodes[&must_ok(NodeId::new("sub"))]
            .group_ref
            .as_ref()
            .map(GroupId::as_str),
        Some(PRESET_FX_DELAY)
    );
}

#[test]
fn device_add_group_auto_seeds_missing_builtin_preset_for_legacy_projects() {
    let mut legacy = Project::new("旧版本工程");
    let delay_id = must_ok(GroupId::new(PRESET_FX_DELAY));
    legacy.groups.remove(&delay_id);
    assert!(!legacy.groups.contains_key(&delay_id));

    let mut session = DocumentSession::with_project(legacy);
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "Audio", "kind": "audio" }),
    );

    // 若目标轨道不存在，自动补全不得污染旧工程的 groups 表。
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::DEVICE_ADD_GROUP,
            json!({ "track_id": "trk-missing", "group_id": PRESET_FX_DELAY }),
        )
        .code(),
        "not_found"
    );
    assert!(
        !session
            .project()
            .is_some_and(|p| p.groups.contains_key(&delay_id))
    );

    // 挂载成功时在同一撤销事务中补齐缺失的内置透明预设，且单步撤销可完全恢复。
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "track_id": "trk-1", "group_id": PRESET_FX_DELAY }),
    );
    assert!(
        session
            .project()
            .is_some_and(|p| p.groups.contains_key(&delay_id))
    );

    let _ = exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert!(
        !session
            .project()
            .is_some_and(|p| p.groups.contains_key(&delay_id))
    );
}
