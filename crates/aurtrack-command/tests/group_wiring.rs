use std::fmt::Debug;

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, DocumentSession, cmd_ids};
use aurtrack_core::{GroupId, NodeId};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_FX_REVERB};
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
        json!({ "name": "连线与接口测试" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({
            "source_group_id": PRESET_FX_GAIN,
            "new_group_id": group_id,
            "name": "连线工作组"
        }),
    );
    session
}

#[test]
fn group_connect_type_check_single_input_replace_and_cycle_reject() {
    let mut session = session_with_gain_copy("grp-wire");
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-wire", "node_id": "val_a", "type_id": "value.float", "params": { "value": 0.5 } }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-wire", "node_id": "add_1", "type_id": "math.add" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-wire", "node_id": "add_2", "type_id": "math.add" }),
    );

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_CONNECT,
            json!({
                "group_id": "grp-wire",
                "from_node": "in",
                "from_port": "audio",
                "to_node": "amp",
                "to_port": "gain"
            })
        )
        .code(),
        "validation_failed"
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_CONNECT,
            json!({
                "group_id": "grp-wire",
                "from_node": "val_a",
                "from_port": "value",
                "to_node": "amp",
                "to_port": "gain",
                "replace_existing": false
            })
        )
        .code(),
        "validation_failed"
    );

    let replaced = exec_ok(
        &mut session,
        cmd_ids::GROUP_CONNECT,
        json!({
            "group_id": "grp-wire",
            "from_node": "val_a",
            "from_port": "value",
            "to_node": "amp",
            "to_port": "gain"
        }),
    );
    assert_eq!(replaced.data["replaced_count"], 1);

    // 重复同一精确连线幂等跳过，不产生重复边。
    let dup_conn = exec_ok(
        &mut session,
        cmd_ids::GROUP_CONNECT,
        json!({
            "group_id": "grp-wire",
            "from_node": "val_a",
            "from_port": "value",
            "to_node": "amp",
            "to_port": "gain"
        }),
    );
    assert_eq!(dup_conn.data["replaced_count"], 0);

    // 环路连线触发校验失败并自动回滚。
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_CONNECT,
        json!({
            "group_id": "grp-wire",
            "from_node": "add_1",
            "from_port": "out",
            "to_node": "add_2",
            "to_port": "a"
        }),
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_CONNECT,
            json!({
                "group_id": "grp-wire",
                "from_node": "add_2",
                "from_port": "out",
                "to_node": "add_1",
                "to_port": "a"
            })
        )
        .code(),
        "validation_failed"
    );
}

#[test]
fn group_connect_repeat_zone_causality_mute_conflict_and_disconnect() {
    let mut session = session_with_gain_copy("grp-mute");
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": "grp-mute", "node_id": "val_a", "type_id": "value.float" }),
    );
    let rz = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_REPEAT_ZONE,
        json!({ "group_id": "grp-mute", "zone_id": "causal_z" }),
    );
    let rz_in = rz.data["input_node_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let rz_out = rz.data["output_node_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    // 反向把重复区出口接到自身入口违反单向因果序，须被外层校验拦截。
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_CONNECT,
            json!({
                "group_id": "grp-mute",
                "from_node": rz_out,
                "from_port": "accum",
                "to_node": rz_in,
                "to_port": "accum"
            })
        )
        .code(),
        "validation_failed"
    );

    // 静音已有连线后接入新活跃线，再强行取消旧线静音触发单输入冲突回滚。
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_CONNECTION_MUTED,
        json!({
            "group_id": "grp-mute",
            "from_node": "in",
            "from_port": "gain",
            "to_node": "amp",
            "to_port": "gain",
            "muted": true
        }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_CONNECT,
        json!({
            "group_id": "grp-mute",
            "from_node": "val_a",
            "from_port": "value",
            "to_node": "amp",
            "to_port": "gain"
        }),
    );
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_SET_CONNECTION_MUTED,
            json!({
                "group_id": "grp-mute",
                "from_node": "in",
                "from_port": "gain",
                "to_node": "amp",
                "to_port": "gain",
                "muted": false
            })
        )
        .code(),
        "validation_failed"
    );

    let disc = exec_ok(
        &mut session,
        cmd_ids::GROUP_DISCONNECT,
        json!({
            "group_id": "grp-mute",
            "from_node": "in",
            "from_port": "gain",
            "to_node": "amp",
            "to_port": "gain"
        }),
    );
    assert_eq!(disc.data["removed_count"], 1);
    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_DISCONNECT,
            json!({
                "group_id": "grp-mute",
                "from_node": "in",
                "from_port": "gain",
                "to_node": "amp",
                "to_port": "gain"
            })
        )
        .code(),
        "not_found"
    );
}

#[test]
fn group_set_interface_prunes_self_and_external_refs_and_reset_builtin() {
    let mut session = session_with_gain_copy("grp-child");
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_DUPLICATE,
        json!({
            "source_group_id": PRESET_FX_GAIN,
            "new_group_id": "grp-parent",
            "name": "父组"
        }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({
            "group_id": "grp-parent",
            "node_id": "child_inst",
            "type_id": "node.group",
            "group_ref": "grp-child",
            "params": { "gain": 1.2 }
        }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_CONNECT,
        json!({
            "group_id": "grp-parent",
            "from_node": "in",
            "from_port": "gain",
            "to_node": "child_inst",
            "to_port": "gain"
        }),
    );

    let iface = exec_ok(
        &mut session,
        cmd_ids::GROUP_SET_INTERFACE,
        json!({
            "group_id": "grp-child",
            "name": "无增益直通",
            "inputs": [{ "id": "audio", "name": "立体声输入", "socket_type": "audio_stereo" }]
        }),
    );
    assert_eq!(iface.data["input_count"], 1);

    let parent_gid = must_ok(GroupId::new("grp-parent"));
    let parent_group = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&parent_gid))
            .ok_or("missing"),
    );
    assert!(
        !parent_group
            .graph
            .connections
            .iter()
            .any(|c| c.to.node.as_str() == "child_inst" && c.to.port == "gain")
    );

    assert_eq!(
        exec_err(
            &mut session,
            cmd_ids::GROUP_RESET_BUILTIN,
            json!({ "group_id": "grp-child" })
        )
        .code(),
        "validation_failed"
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::GROUP_ADD_NODE,
        json!({ "group_id": PRESET_FX_REVERB, "node_id": "extra_val", "type_id": "value.float" }),
    );
    let reset = exec_ok(
        &mut session,
        cmd_ids::GROUP_RESET_BUILTIN,
        json!({ "group_id": PRESET_FX_REVERB }),
    );
    let rev_gid = must_ok(GroupId::new(PRESET_FX_REVERB));
    let rev_group = must_ok(
        session
            .project()
            .and_then(|p| p.groups.get(&rev_gid))
            .ok_or("missing"),
    );
    assert_eq!(
        reset.data["node_count"].as_u64(),
        Some(rev_group.graph.nodes.len() as u64)
    );
    assert!(
        !rev_group
            .graph
            .nodes
            .contains_key(&must_ok(NodeId::new("extra_val")))
    );
}
