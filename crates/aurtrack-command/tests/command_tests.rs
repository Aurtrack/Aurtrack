use std::collections::BTreeSet;
use std::fmt::Debug;

use aurtrack_command::args::{
    EmptyArgs, PresetExportArgs, PresetImportArgs, RecordStartArgs, TransportMetronomeSetArgs,
};
use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, CommandRoute, DocumentSession, UndoPolicy,
    cmd_ids, find_by_mcp_name, find_command, registry,
};
use aurtrack_core::{GroupId, NodeId, TrackId};
use aurtrack_doc::DeviceSlot;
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

fn new_project_session() -> DocumentSession {
    let mut session = DocumentSession::new();
    let _ = exec_ok(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "测试工程" }),
    );
    session
}

#[test]
fn registry_ids_and_mcp_names_are_unique_bijection_with_object_schemas() {
    let entries = registry();
    assert!(entries.len() >= 32, "命令注册表条目过少：{}", entries.len());

    let mut ids = BTreeSet::new();
    let mut mcp_names = BTreeSet::new();
    let mut doc_count = 0usize;
    let mut runtime_count = 0usize;

    for spec in entries {
        assert!(ids.insert(spec.id), "检测到重复命令 ID：{}", spec.id);
        assert!(
            mcp_names.insert(spec.mcp_name),
            "检测到重复 MCP 工具名：{}",
            spec.mcp_name
        );
        assert!(
            !spec.mcp_name.contains('.')
                && spec
                    .mcp_name
                    .bytes()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'_'),
            "非法 MCP 工具名格式：{}",
            spec.mcp_name
        );

        assert_eq!(find_command(spec.id).map(|item| item.id), Some(spec.id));
        assert_eq!(
            find_by_mcp_name(spec.mcp_name).map(|item| item.id),
            Some(spec.id)
        );

        match spec.route {
            CommandRoute::Document => doc_count += 1,
            CommandRoute::Runtime => runtime_count += 1,
            _ => panic!("未知命令路由变体"),
        }

        let schema_val = must_ok(serde_json::to_value(spec.args_schema()));
        assert!(
            schema_val.is_object(),
            "命令 {} Schema 必须是 JSON Object",
            spec.id
        );
        assert_eq!(
            schema_val.get("type").and_then(Value::as_str),
            Some("object"),
            "命令 {} 的顶层 Schema type 必须是 object",
            spec.id
        );
    }

    assert!(doc_count >= 30 && runtime_count >= 15);

    // 显式校验带下划线命令的精确双向查表，拒绝脆弱的 replace('_', ".") 猜想。
    for (id, mcp) in [
        ("device.add_group", "aurtrack_device_add_group"),
        ("device.add_clap", "aurtrack_device_add_clap"),
        ("device.set_param", "aurtrack_device_set_param"),
        ("device.set_bypass", "aurtrack_device_set_bypass"),
        ("device.set_polyphony", "aurtrack_device_set_polyphony"),
        ("group.set_graph", "aurtrack_group_set_graph"),
        ("track.send_set", "aurtrack_track_send_set"),
        ("project.export_archive", "aurtrack_project_export_archive"),
        ("project.import_archive", "aurtrack_project_import_archive"),
        ("system.node_types", "aurtrack_system_node_types"),
        ("system.project_schema", "aurtrack_system_project_schema"),
    ] {
        assert_eq!(find_by_mcp_name(mcp).map(|s| s.id), Some(id));
        assert_eq!(find_command(id).map(|s| s.mcp_name), Some(mcp));
    }
    assert!(find_command("device.add.group").is_none());
    assert!(find_command("project.export.archive").is_none());
    assert!(find_by_mcp_name("device_add_group").is_none());
}

fn assert_runtime_command(
    session: &mut DocumentSession,
    const_id: &str,
    raw_id: &str,
    mcp: &str,
) -> Value {
    assert_eq!(const_id, raw_id);
    let Some(spec) = find_command(raw_id) else {
        panic!("缺少运行时命令：{raw_id}");
    };
    assert_eq!(spec.mcp_name, mcp);
    assert_eq!(spec.route, CommandRoute::Runtime);
    assert_eq!(spec.undo, UndoPolicy::None);
    assert_ne!(spec.summary, "");
    assert_eq!(find_by_mcp_name(mcp).map(|item| item.id), Some(raw_id));

    let schema = must_ok(serde_json::to_value(spec.args_schema()));
    assert_eq!(schema.get("type").and_then(Value::as_str), Some("object"));
    assert_eq!(
        schema.get("additionalProperties"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        exec_err(session, raw_id, json!({})).code(),
        "validation_failed"
    );
    schema
}

#[test]
fn metronome_and_record_commands_registered_as_runtime_with_object_schemas() {
    let expected = [
        (
            cmd_ids::TRANSPORT_METRONOME_SET,
            "transport.metronome_set",
            "aurtrack_transport_metronome_set",
        ),
        (
            cmd_ids::RECORD_START,
            "record.start",
            "aurtrack_record_start",
        ),
        (cmd_ids::RECORD_STOP, "record.stop", "aurtrack_record_stop"),
        (
            cmd_ids::RECORD_STATE,
            "record.state",
            "aurtrack_record_state",
        ),
    ];
    let mut session = new_project_session();

    for (const_id, raw_id, mcp) in expected {
        let _ = assert_runtime_command(&mut session, const_id, raw_id, mcp);
    }

    assert!(find_command("transport.metronome.set").is_none());
    assert!(find_by_mcp_name("transport_metronome_set").is_none());

    let metro: TransportMetronomeSetArgs = must_ok(serde_json::from_value(json!({})));
    assert_eq!(metro.enabled, None);
    assert_eq!(metro.gain, None);
    let _ = must_err(serde_json::from_value::<TransportMetronomeSetArgs>(json!({
        "unknown": true
    })));

    let rec: RecordStartArgs = must_ok(serde_json::from_value(json!({ "track_id": "trk-1" })));
    assert_eq!(rec.track_id.as_str(), "trk-1");
    assert_eq!(rec.count_in_bars, None);
    assert_eq!(rec.input_device, None);
    let _ = must_err(serde_json::from_value::<RecordStartArgs>(json!({
        "track_id": "trk-1",
        "extra": 1
    })));
    let _ = must_ok(serde_json::from_value::<EmptyArgs>(json!({})));
    let _ = must_err(serde_json::from_value::<EmptyArgs>(json!({ "extra": 1 })));

    let Some(metro_spec) = find_command(cmd_ids::TRANSPORT_METRONOME_SET) else {
        panic!("缺少 transport.metronome_set");
    };
    let metro_schema = must_ok(serde_json::to_value(metro_spec.args_schema()));
    assert!(metro_schema["properties"]["enabled"].is_object());
    assert!(metro_schema["properties"]["gain"].is_object());

    let Some(rec_spec) = find_command(cmd_ids::RECORD_START) else {
        panic!("缺少 record.start");
    };
    let rec_schema = must_ok(serde_json::to_value(rec_spec.args_schema()));
    assert_eq!(rec_schema["required"], json!(["track_id"]));
    assert_eq!(rec_schema["properties"]["count_in_bars"]["minimum"], 0.0);
    assert_eq!(rec_schema["properties"]["count_in_bars"]["maximum"], 4.0);
    assert!(rec_schema["properties"]["track_id"].is_object());
    assert!(rec_schema["properties"]["input_device"].is_object());

    for id in [cmd_ids::RECORD_STOP, cmd_ids::RECORD_STATE] {
        let Some(spec) = find_command(id) else {
            panic!("缺少 {id}");
        };
        let schema = must_ok(serde_json::to_value(spec.args_schema()));
        assert_eq!(schema["title"], "EmptyArgs");
    }
}

#[test]
fn preset_commands_registered_as_runtime_with_strict_object_schemas() {
    let mut session = new_project_session();
    let export_schema = assert_runtime_command(
        &mut session,
        cmd_ids::PRESET_EXPORT,
        "preset.export",
        "aurtrack_preset_export",
    );
    assert_eq!(
        export_schema["required"],
        json!(["group_id", "output_path"])
    );
    let import_schema = assert_runtime_command(
        &mut session,
        cmd_ids::PRESET_IMPORT,
        "preset.import",
        "aurtrack_preset_import",
    );
    assert_eq!(import_schema["required"], json!(["archive_path"]));
    assert!(find_by_mcp_name("preset_export").is_none());
    assert!(find_by_mcp_name("preset_import").is_none());

    let export: PresetExportArgs = must_ok(serde_json::from_value(
        json!({ "group_id": "grp-1", "output_path": "a.zip" }),
    ));
    assert_eq!(
        (export.group_id.as_str(), export.output_path.as_str()),
        ("grp-1", "a.zip")
    );
    assert!(export.include_samples && export.device_id.is_none() && export.tags.is_empty());
    assert!(export.name.is_none() && export.description.is_none() && export.author.is_none());
    assert!(export.ui_layout_json.is_none());
    let _ = must_err(serde_json::from_value::<PresetExportArgs>(
        json!({ "group_id": "grp-1", "output_path": "a.zip", "extra": 1 }),
    ));

    let import: PresetImportArgs =
        must_ok(serde_json::from_value(json!({ "archive_path": "a.zip" })));
    assert_eq!(import.archive_path, "a.zip");
    assert_eq!(import.mount_target_id, None);
    let _ = must_err(serde_json::from_value::<PresetImportArgs>(
        json!({ "archive_path": "a.zip", "extra": true }),
    ));
}

#[test]
fn transaction_batch_creates_track_and_ten_notes_and_undoes_in_one_step() {
    let mut session = new_project_session();
    let notes: Vec<Value> = (0..10)
        .map(|i| json!({ "pitch": 60 + i, "start": i * 480, "duration": 420, "velocity": 0.85 }))
        .collect();

    let resp = exec_ok(
        &mut session,
        cmd_ids::TRANSACTION_BATCH,
        json!({
            "label": "建立主奏轨并写入10个音符",
            "commands": [
                { "cmd": "track.create", "args": { "id": "trk-lead", "name": "主奏", "kind": "midi" } },
                { "cmd": "clip.create", "args": { "id": "clp-lead-1", "track_id": "trk-lead", "name": "乐句 A", "start": 0, "duration": 7680 } },
                { "cmd": "note.add", "args": { "track_id": "trk-lead", "clip_id": "clp-lead-1", "notes": notes } }
            ]
        }),
    );
    assert!(resp.ok && resp.undo_token.is_some());
    assert_eq!(session.history_status().undo_depth, 1);

    let summary = exec_ok(&mut session, cmd_ids::PROJECT_SUMMARY, json!({}));
    assert_eq!(summary.data["counts"]["tracks"], 1);
    assert_eq!(summary.data["counts"]["clips"], 1);
    assert_eq!(summary.data["counts"]["notes"], 10);

    // 一次 undo 原子回滚整批建轨 + 建片段 + 10 个音符。
    let _ = exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    let after_undo = exec_ok(&mut session, cmd_ids::PROJECT_SUMMARY, json!({}));
    assert_eq!(after_undo.data["counts"]["tracks"], 0);
    assert_eq!(after_undo.data["counts"]["notes"], 0);
    assert_eq!(session.history_status().undo_depth, 0);
    assert_eq!(session.history_status().redo_depth, 1);

    // 一次 redo 完整恢复。
    let _ = exec_ok(&mut session, cmd_ids::HISTORY_REDO, json!({}));
    let after_redo = exec_ok(&mut session, cmd_ids::PROJECT_SUMMARY, json!({}));
    assert_eq!(after_redo.data["counts"]["tracks"], 1);
    assert_eq!(after_redo.data["counts"]["notes"], 10);
}

#[test]
fn transaction_batch_atomic_rollback_on_third_invalid_step_preserves_history() {
    let mut session = new_project_session();
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-a", "name": "轨 A", "kind": "midi" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-b", "name": "轨 B", "kind": "midi" }),
    );
    let _ = exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));

    assert_eq!(session.history_status().undo_depth, 1);
    assert_eq!(session.history_status().redo_depth, 1);
    let rev_before = session.revision();
    let snapshot_before = session.project().cloned();

    // 第 3 条音符时长非法（duration = 0），整批必须原子回滚且不污染 history/redo。
    let err = exec_err(
        &mut session,
        cmd_ids::TRANSACTION_BATCH,
        json!({
            "commands": [
                { "cmd": "track.create", "args": { "id": "trk-tmp", "name": "临时", "kind": "midi" } },
                { "cmd": "clip.create", "args": { "id": "clp-tmp", "track_id": "trk-tmp", "name": "段", "start": 0, "duration": 1920 } },
                { "cmd": "note.add", "args": { "track_id": "trk-tmp", "clip_id": "clp-tmp", "note": { "pitch": 60, "start": 0, "duration": 0 } } }
            ]
        }),
    );
    assert_eq!(err.code(), "validation_failed");
    assert_eq!(session.revision(), rev_before);
    assert_eq!(session.project().cloned(), snapshot_before);
    assert_eq!(session.history_status().undo_depth, 1);
    assert_eq!(session.history_status().redo_depth, 1);
}

#[test]
fn dry_run_validates_without_mutating_project_or_history() {
    let mut session = new_project_session();
    let rev_before = session.revision();
    let snapshot_before = session.project().cloned();

    let dry_resp = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::TRACK_CREATE,
                json!({ "id": "trk-dry", "name": "预演轨道", "kind": "midi" }),
            )
            .with_dry_run(true),
        ),
    );
    assert!(dry_resp.ok && dry_resp.dry_run && dry_resp.undo_token.is_none());
    assert_eq!(dry_resp.revision, rev_before);
    assert_eq!(session.revision(), rev_before);
    assert_eq!(session.project().cloned(), snapshot_before);
    assert_eq!(session.history_status().undo_depth, 0);

    let dry_err = must_err(session.execute(
        CommandRequest::new(cmd_ids::PROJECT_UPDATE, json!({ "tempo": 5.0 })).with_dry_run(true),
    ));
    assert_eq!(dry_err.code(), "validation_failed");
    assert_eq!(session.revision(), rev_before);
}

#[test]
fn gesture_id_coalesces_five_param_updates_into_single_undo() {
    let mut session = new_project_session();
    let _ = exec_ok(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-synth", "name": "合成器", "kind": "midi" }),
    );
    let _ = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "nde-synth", "track_id": "trk-synth", "group_id": PRESET_SYNTH_BASIC }),
    );

    let depth_before = session.history_status().undo_depth;
    let mut first_token = None;

    for cutoff in [800.0, 1200.0, 1600.0, 2400.0, 3200.0] {
        let resp = must_ok(
            session.execute(
                CommandRequest::new(
                    cmd_ids::DEVICE_SET_PARAM,
                    json!({ "device_id": "nde-synth", "param": "cutoff", "value": cutoff }),
                )
                .with_gesture_id("drag-cutoff-1"),
            ),
        );
        match &first_token {
            None => first_token = resp.undo_token.clone(),
            Some(expected) => assert_eq!(resp.undo_token.as_ref(), Some(expected)),
        }
    }

    assert_eq!(session.history_status().undo_depth, depth_before + 1);
    assert!(read_synth_cutoff(&session).is_some_and(|val| (val - 3200.0).abs() < 1e-6));

    // 一次撤销直接回到拖拽前状态（尚未设置 cutoff 覆盖）。
    let _ = exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(session.history_status().undo_depth, depth_before);
    assert_eq!(read_synth_cutoff(&session), None);
}

fn read_synth_cutoff(session: &DocumentSession) -> Option<f64> {
    let project = session.project()?;
    let track_id = TrackId::new("trk-synth").ok()?;
    let device_id = NodeId::new("nde-synth").ok()?;
    let synth_group = GroupId::new(PRESET_SYNTH_BASIC).ok()?;
    let track = project.find_track(&track_id)?;
    for slot in &track.devices {
        if let DeviceSlot::NodeGroup {
            id,
            group_id,
            params,
            ..
        } = slot
            && *id == device_id
            && *group_id == synth_group
        {
            return params.get("cutoff").copied();
        }
    }
    None
}
