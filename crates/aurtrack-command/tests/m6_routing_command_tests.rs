use std::collections::BTreeSet;
use std::fmt::Debug;

use aurtrack_command::args::{BusUpdateArgs, RenderWavArgs};
use aurtrack_command::{
    BusSendSetArgs, CommandError, CommandRequest, CommandResponse, CommandRoute, DocumentSession,
    ExtensionListArgs, ExtensionRunArgs, RenderStemsArgs, UndoPolicy, cmd_ids as c,
    find_by_mcp_name, find_command, registry,
};
use aurtrack_core::{BusId, GroupId};
use aurtrack_doc::{DeviceSlot, MASTER_BUS_ID, Project};
use aurtrack_graph::{PRESET_FX_COMPRESSOR, PRESET_FX_EQ3, PRESET_FX_GAIN, PRESET_FX_SATURATOR};
use serde::de::DeserializeOwned;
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

fn reject<T: DeserializeOwned + Debug>(raw: &str) {
    let _ = err(serde_json::from_str::<T>(raw));
}

fn new_session() -> DocumentSession {
    let mut s = DocumentSession::new();
    let _ = exec(&mut s, c::PROJECT_CREATE, r#"{"name":"M6 路由测试"}"#);
    s
}

fn lane_ids(s: &DocumentSession) -> Vec<String> {
    let Some(p) = s.project() else {
        panic!("工程不存在");
    };
    p.automation.iter().map(|l| l.id.to_string()).collect()
}

fn master_ids(s: &DocumentSession) -> Vec<String> {
    let Some(p) = s.project() else {
        panic!("工程不存在");
    };
    p.master_devices
        .iter()
        .map(|d| d.id().to_string())
        .collect()
}

fn add_lane(s: &mut DocumentSession, id: &str, target_json: &str) {
    let body = format!(r#"{{"lane_id":"{id}","target":{target_json}}}"#);
    let _ = exec(s, c::AUTOMATION_LANE_CREATE, &body);
}

#[test]
fn m6_registry_100_unique_ids_mcp_names_and_schemas() {
    let entries = registry();
    assert_eq!(entries.len(), 100);

    let (mut ids, mut mcps) = (BTreeSet::new(), BTreeSet::new());
    for spec in entries {
        assert!(ids.insert(spec.id), "重复命令 ID：{}", spec.id);
        assert!(mcps.insert(spec.mcp_name), "重复 MCP 名：{}", spec.mcp_name);
        assert_eq!(find_command(spec.id).map(|x| x.id), Some(spec.id));
        assert_eq!(find_by_mcp_name(spec.mcp_name).map(|x| x.id), Some(spec.id));
    }

    let m6_specs = [
        (
            c::BUS_SEND_SET,
            "bus.send_set",
            "aurtrack_bus_send_set",
            CommandRoute::Document,
            UndoPolicy::CoalesceByGesture,
            Some(r#"["bus_id","target_bus_id"]"#),
        ),
        (
            c::RENDER_STEMS,
            "render.stems",
            "aurtrack_render_stems",
            CommandRoute::Runtime,
            UndoPolicy::None,
            Some(r#"["output_dir"]"#),
        ),
        (
            c::EXTENSION_LIST,
            "extension.list",
            "aurtrack_extension_list",
            CommandRoute::Runtime,
            UndoPolicy::None,
            None,
        ),
        (
            c::EXTENSION_RUN,
            "extension.run",
            "aurtrack_extension_run",
            CommandRoute::Runtime,
            UndoPolicy::None,
            Some(r#"["action_id","extension_id"]"#),
        ),
    ];

    let mut s = new_session();
    for (cid, raw_id, mcp, route, undo, req) in m6_specs {
        assert_eq!(cid, raw_id);
        let Some(spec) = find_command(raw_id) else {
            panic!("缺少命令：{raw_id}");
        };
        assert_eq!((spec.mcp_name, spec.route, spec.undo), (mcp, route, undo));
        assert_eq!(find_by_mcp_name(mcp).map(|x| x.id), Some(raw_id));

        let schema = ok(serde_json::to_value(spec.args_schema()));
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema.get("required").cloned(), req.map(j));
        if route == CommandRoute::Runtime {
            fail(&mut s, raw_id, "{}", "validation_failed");
        }
    }

    let Some(wav_spec) = find_command(c::RENDER_WAV) else {
        panic!("缺少 render.wav");
    };
    let wav_props = &ok(serde_json::to_value(wav_spec.args_schema()))["properties"];
    assert!(wav_props.get("bit_depth").is_some());
    assert!(wav_props.get("normalize_mode").is_some());
    assert!(wav_props.get("normalize_target_db").is_some());

    let legacy: RenderWavArgs = ok(serde_json::from_str(r#"{"output_path":"mix.wav"}"#));
    assert!(legacy.analyze && legacy.bit_depth.is_none() && legacy.normalize_mode.is_none());
    let full: RenderWavArgs = ok(serde_json::from_str(
        r#"{"output_path":"mix.wav","bit_depth":"i24","normalize_mode":"lufs","normalize_target_db":-14.0}"#,
    ));
    assert_eq!(
        (
            full.bit_depth.as_deref(),
            full.normalize_mode.as_deref(),
            full.normalize_target_db,
        ),
        (Some("i24"), Some("lufs"), Some(-14.0))
    );

    let stems: RenderStemsArgs = ok(serde_json::from_str(r#"{"output_dir":"out/stems"}"#));
    assert_eq!((stems.track_ids.len(), stems.bus_ids.len()), (0, 0));
    assert!(!stems.include_master && !stems.pre_fader && stems.analyze);
    assert_eq!(
        ok(serde_json::from_str::<ExtensionListArgs>("{}")),
        ExtensionListArgs::default()
    );

    let run: ExtensionRunArgs = ok(serde_json::from_str(
        r#"{"extension_id":"builtin.mastering_chain","action_id":"apply_mastering_chain","params":{"style":"warm"}}"#,
    ));
    assert_eq!(run.params.get("style"), Some(&j(r#""warm""#)));

    reject::<BusUpdateArgs>(r#"{"bus_id":"bus-1","unknown":1}"#);
    reject::<BusSendSetArgs>(r#"{"bus_id":"bus-1","target_bus_id":"bus-2","extra":true}"#);
    reject::<RenderWavArgs>(r#"{"output_path":"a.wav","extra":1}"#);
    reject::<RenderStemsArgs>(r#"{"output_dir":"out","extra":1}"#);
    reject::<ExtensionListArgs>(r#"{"extra":1}"#);
    reject::<ExtensionRunArgs>(r#"{"extension_id":"e","action_id":"a","extra":1}"#);
}

fn session_with_master_devices() -> DocumentSession {
    let mut legacy = Project::new("旧工程主总线测试");
    let eq_gid = ok(GroupId::new(PRESET_FX_EQ3));
    legacy.groups.remove(&eq_gid);
    let mut s = DocumentSession::with_project(legacy);
    let eq_args = format!(
        r#"{{"id":"mdev-eq","bus_id":"{MASTER_BUS_ID}","group_id":"{PRESET_FX_EQ3}","params":{{"low_gain_db":1.5}}}}"#
    );
    assert_eq!(exec(&mut s, c::DEVICE_ADD_GROUP, &eq_args).data["index"], 0);
    assert!(s.project().is_some_and(|p| p.groups.contains_key(&eq_gid)));
    let gain_args = format!(
        r#"{{"id":"mdev-gain","bus_id":"{MASTER_BUS_ID}","group_id":"{PRESET_FX_GAIN}","params":{{"gain":0.9}}}}"#
    );
    let _ = exec(&mut s, c::DEVICE_ADD_GROUP, &gain_args);
    let clap_args = format!(
        r#"{{"id":"mdev-clap","bus_id":"{MASTER_BUS_ID}","plugin_id":"com.ex.lim","plugin_path":"/p/lim.clap","name":"Limiter","index":1}}"#
    );
    let _ = exec(&mut s, c::DEVICE_ADD_CLAP, &clap_args);
    s
}

fn session_with_four_buses() -> DocumentSession {
    let mut s = new_session();
    for raw in [
        r#"{"id":"bus-a","name":"A"}"#,
        r#"{"id":"bus-b","name":"B"}"#,
        r#"{"id":"bus-c","name":"C"}"#,
        r#"{"id":"bus-fx","name":"FX"}"#,
    ] {
        let _ = exec(&mut s, c::BUS_CREATE, raw);
    }
    s
}

#[test]
fn master_devices_mount_query_summary_reorder_and_params() {
    let mut s = session_with_master_devices();
    assert_eq!(master_ids(&s), vec!["mdev-eq", "mdev-clap", "mdev-gain"]);

    let summary = exec(&mut s, c::PROJECT_SUMMARY, "{}");
    assert_eq!(summary.data["master_device_count"], 3);
    assert_eq!(summary.data["counts"]["devices"], 3);

    let page = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/master_devices","offset":1,"limit":2}"#,
    );
    assert_eq!(page.data["total"], 3);
    assert_eq!(page.data["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(page.data["items"][0]["id"], "mdev-clap");

    let one = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/master_devices/mdev-gain"}"#,
    );
    assert_eq!(one.data["device"]["id"], "mdev-gain");
    fail(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/master_devices/missing"}"#,
        "not_found",
    );

    let mbus = exec(&mut s, c::PROJECT_QUERY, r#"{"path":"/buses/bus-master"}"#);
    assert_eq!(
        mbus.data["bus"]["devices"].as_array().map(Vec::len),
        Some(3)
    );

    let _ = exec(
        &mut s,
        c::DEVICE_REORDER,
        r#"{"target_id":"bus-master","node_id":"mdev-gain","new_index":0}"#,
    );
    assert_eq!(master_ids(&s), vec!["mdev-gain", "mdev-eq", "mdev-clap"]);
    fail(
        &mut s,
        c::DEVICE_REORDER,
        r#"{"target_id":"bus-master","node_id":"mdev-gain","new_index":9}"#,
        "invalid_args",
    );

    let _ = exec_g(
        &mut s,
        c::DEVICE_SET_PARAM,
        r#"{"device_id":"mdev-gain","param":"gain","value":0.5}"#,
        "g-mg",
    );
    let _ = exec_g(
        &mut s,
        c::DEVICE_SET_PARAM,
        r#"{"device_id":"mdev-gain","param":"gain","value":0.75}"#,
        "g-mg",
    );
    let _ = exec(
        &mut s,
        c::DEVICE_SET_PARAM,
        r#"{"device_id":"mdev-clap","param":"0","value":0.4}"#,
    );
    let _ = exec(
        &mut s,
        c::DEVICE_SET_BYPASS,
        r#"{"device_id":"mdev-clap","bypassed":true}"#,
    );
    let _ = exec(
        &mut s,
        c::DEVICE_SET_POLYPHONY,
        r#"{"device_id":"mdev-gain","polyphony":4}"#,
    );

    let Some(p) = s.project() else {
        panic!("工程不存在");
    };
    match &p.master_devices[0] {
        DeviceSlot::NodeGroup {
            params, polyphony, ..
        } => assert!((params.get("gain") == Some(&0.75)) && (*polyphony == 4)),
        other => panic!("预期节点组设备槽：{other:?}"),
    }
    match &p.master_devices[2] {
        DeviceSlot::ClapPlugin {
            bypassed, params, ..
        } => assert!(*bypassed && params.get(&0) == Some(&0.4)),
        other => panic!("预期 CLAP 设备槽：{other:?}"),
    }
}

#[test]
fn master_devices_rebind_remove_automation_cascade_and_batch_undo() {
    let mut s = session_with_master_devices();
    add_lane(
        &mut s,
        "aml-meq",
        r#"{"type":"device_param","device_id":"mdev-eq","param_key":"low_gain_db"}"#,
    );
    add_lane(
        &mut s,
        "aml-mg",
        r#"{"type":"device_param","device_id":"mdev-gain","param_key":"gain"}"#,
    );
    assert_eq!(lane_ids(&s), vec!["aml-meq", "aml-mg"]);

    let rebind = format!(r#"{{"node_id":"mdev-eq","group_id":"{PRESET_FX_GAIN}"}}"#);
    let _ = exec(&mut s, c::DEVICE_REBIND_GROUP, &rebind);
    assert_eq!(lane_ids(&s), vec!["aml-mg"]);

    let _ = exec(
        &mut s,
        c::DEVICE_REBIND_GROUP,
        r#"{"node_id":"mdev-eq","make_single_user":true,"group_id":"grp-m"}"#,
    );
    let _ = exec(
        &mut s,
        c::GROUP_DISCONNECT,
        r#"{"group_id":"grp-m","from_node":"in","from_port":"gain","to_node":"amp","to_port":"gain"}"#,
    );
    add_lane(
        &mut s,
        "aml-meq2",
        r#"{"type":"device_param","device_id":"mdev-eq","param_key":"gain"}"#,
    );
    let _ = exec(
        &mut s,
        c::GROUP_SET_INTERFACE,
        r#"{"group_id":"grp-m","inputs":[{"id":"audio","name":"输入","socket_type":"audio_stereo"}]}"#,
    );
    assert_eq!(lane_ids(&s), vec!["aml-mg"]);

    let rem = exec(&mut s, c::DEVICE_REMOVE, r#"{"device_id":"mdev-gain"}"#);
    assert_eq!(rem.data["owner_kind"], "master");
    assert_eq!(rem.data["owner_id"], MASTER_BUS_ID);
    assert_eq!(master_ids(&s), vec!["mdev-eq", "mdev-clap"]);
    assert_eq!(lane_ids(&s).len(), 0);

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(master_ids(&s), vec!["mdev-eq", "mdev-clap", "mdev-gain"]);
    assert_eq!(lane_ids(&s), vec!["aml-mg"]);

    let batch = format!(
        r#"{{"label":"mastering","commands":[
            {{"cmd":"device.add_group","args":{{"id":"m-b1","bus_id":"{MASTER_BUS_ID}","group_id":"{PRESET_FX_EQ3}"}}}},
            {{"cmd":"device.add_group","args":{{"id":"m-b2","bus_id":"{MASTER_BUS_ID}","group_id":"{PRESET_FX_COMPRESSOR}"}}}},
            {{"cmd":"device.add_group","args":{{"id":"m-b3","bus_id":"{MASTER_BUS_ID}","group_id":"{PRESET_FX_SATURATOR}"}}}}
        ]}}"#
    );
    let _ = exec(&mut s, c::TRANSACTION_BATCH, &batch);
    assert_eq!(master_ids(&s).len(), 6);
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(master_ids(&s).len(), 3);
}

#[test]
fn bus_update_output_routing_chain_and_cycle_rejection() {
    let mut s = new_session();
    for raw in [
        r#"{"id":"bus-drums","name":"Drums"}"#,
        r#"{"id":"bus-music","name":"Music"}"#,
        r#"{"id":"bus-sub","name":"Submix"}"#,
    ] {
        let _ = exec(&mut s, c::BUS_CREATE, raw);
    }

    let upd = exec(
        &mut s,
        c::BUS_UPDATE,
        r#"{"bus_id":"bus-drums","output_bus":"bus-sub"}"#,
    );
    assert_eq!(upd.data["output_bus"], "bus-sub");
    let _ = exec(
        &mut s,
        c::BUS_UPDATE,
        r#"{"bus_id":"bus-music","output_bus":"bus-sub"}"#,
    );
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["buses"][0]["output_bus"],
        "bus-sub"
    );

    let (rev0, undo0) = (s.revision(), s.history_status().undo_depth);
    for (raw, code) in [
        (
            r#"{"bus_id":"bus-master","output_bus":"bus-sub"}"#,
            "invalid_args",
        ),
        (
            r#"{"bus_id":"bus-sub","output_bus":"bus-drums"}"#,
            "validation_failed",
        ),
        (
            r#"{"bus_id":"bus-drums","output_bus":"bus-drums"}"#,
            "validation_failed",
        ),
        (
            r#"{"bus_id":"bus-drums","output_bus":"bus-missing"}"#,
            "validation_failed",
        ),
    ] {
        fail(&mut s, c::BUS_UPDATE, raw, code);
    }

    assert_eq!((s.revision(), s.history_status().undo_depth), (rev0, undo0));
    let sub = ok(BusId::new("bus-sub"));
    assert_eq!(
        s.project()
            .and_then(|p| p.find_bus(&sub))
            .map(|b| b.output_bus.as_str()),
        Some(MASTER_BUS_ID)
    );
}

#[test]
fn bus_send_set_create_coalesce_cycles_and_remove() {
    let mut s = session_with_four_buses();
    for (raw, code) in [
        (
            r#"{"bus_id":"bus-master","target_bus_id":"bus-fx"}"#,
            "invalid_args",
        ),
        (
            r#"{"bus_id":"bus-a","target_bus_id":"bus-a"}"#,
            "validation_failed",
        ),
        (
            r#"{"bus_id":"bus-nope","target_bus_id":"bus-fx"}"#,
            "not_found",
        ),
        (
            r#"{"bus_id":"bus-a","target_bus_id":"bus-nope"}"#,
            "not_found",
        ),
    ] {
        fail(&mut s, c::BUS_SEND_SET, raw, code);
    }

    let created = exec(
        &mut s,
        c::BUS_SEND_SET,
        r#"{"bus_id":"bus-a","target_bus_id":"bus-fx"}"#,
    );
    assert_eq!(created.data["removed"], false);
    assert_eq!(created.data["send"]["gain"], 1.0);
    assert_eq!(created.data["send"]["pre_fader"], false);
    let _ = exec(
        &mut s,
        c::BUS_SEND_SET,
        r#"{"bus_id":"bus-a","target_bus_id":"bus-master","gain":0.5}"#,
    );

    let depth0 = s.history_status().undo_depth;
    let _ = exec_g(
        &mut s,
        c::BUS_SEND_SET,
        r#"{"bus_id":"bus-a","target_bus_id":"bus-fx","gain":0.3,"pre_fader":true}"#,
        "g-bs",
    );
    let _ = exec_g(
        &mut s,
        c::BUS_SEND_SET,
        r#"{"bus_id":"bus-a","target_bus_id":"bus-fx","gain":0.65}"#,
        "g-bs",
    );
    assert_eq!(s.history_status().undo_depth, depth0 + 1);
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");

    let (ba, bfx) = (ok(BusId::new("bus-a")), ok(BusId::new("bus-fx")));
    let send = s
        .project()
        .and_then(|p| p.find_bus(&ba))
        .and_then(|b| b.sends.iter().find(|x| x.target == bfx));
    assert_eq!(
        send.map(|x| (x.gain.linear(), x.pre_fader)),
        Some((1.0, false))
    );

    let _ = exec(
        &mut s,
        c::BUS_UPDATE,
        r#"{"bus_id":"bus-a","output_bus":"bus-b"}"#,
    );
    fail(
        &mut s,
        c::BUS_SEND_SET,
        r#"{"bus_id":"bus-b","target_bus_id":"bus-a","gain":0.5}"#,
        "validation_failed",
    );

    add_lane(
        &mut s,
        "aml-a-fx",
        r#"{"type":"bus_send_gain","bus_id":"bus-a","target_bus_id":"bus-fx"}"#,
    );
    let _ = exec(
        &mut s,
        c::BUS_SEND_SET,
        r#"{"bus_id":"bus-a","target_bus_id":"bus-fx","remove":true}"#,
    );
    assert_eq!(lane_ids(&s).len(), 0);
    fail(
        &mut s,
        c::BUS_SEND_SET,
        r#"{"bus_id":"bus-a","target_bus_id":"bus-fx","remove":true}"#,
        "not_found",
    );
}

#[test]
fn bus_delete_cascades_routing_sends_and_automation() {
    let mut s = session_with_four_buses();
    let _ = exec(
        &mut s,
        c::BUS_UPDATE,
        r#"{"bus_id":"bus-a","output_bus":"bus-b"}"#,
    );
    for raw in [
        r#"{"bus_id":"bus-c","target_bus_id":"bus-b","gain":0.4}"#,
        r#"{"bus_id":"bus-b","target_bus_id":"bus-fx","gain":0.7}"#,
        r#"{"bus_id":"bus-a","target_bus_id":"bus-fx","gain":0.8}"#,
    ] {
        let _ = exec(&mut s, c::BUS_SEND_SET, raw);
    }
    for (lid, target) in [
        (
            "aml-c-b",
            r#"{"type":"bus_send_gain","bus_id":"bus-c","target_bus_id":"bus-b"}"#,
        ),
        (
            "aml-b-fx",
            r#"{"type":"bus_send_gain","bus_id":"bus-b","target_bus_id":"bus-fx"}"#,
        ),
        (
            "aml-a-fx2",
            r#"{"type":"bus_send_gain","bus_id":"bus-a","target_bus_id":"bus-fx"}"#,
        ),
        ("aml-b-gain", r#"{"type":"bus_gain","bus_id":"bus-b"}"#),
    ] {
        add_lane(&mut s, lid, target);
    }

    fail(
        &mut s,
        c::BUS_DELETE,
        r#"{"bus_id":"bus-b"}"#,
        "validation_failed",
    );
    assert_eq!(lane_ids(&s).len(), 4);

    let _ = exec(
        &mut s,
        c::BUS_DELETE,
        r#"{"bus_id":"bus-b","reassign_to_master":true}"#,
    );
    let (ba, bc) = (ok(BusId::new("bus-a")), ok(BusId::new("bus-c")));
    let Some(p) = s.project() else {
        panic!("工程不存在");
    };
    assert_eq!(
        p.find_bus(&ba).map(|b| b.output_bus.as_str()),
        Some(MASTER_BUS_ID)
    );
    assert_eq!(p.find_bus(&bc).map(|b| b.sends.len()), Some(0));
    assert_eq!(lane_ids(&s), vec!["aml-a-fx2"]);
}
