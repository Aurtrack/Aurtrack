use std::collections::BTreeSet;
use std::fmt::Debug;

use aurtrack_command::{
    ClipSliceTransientsArgs, CommandError, CommandRequest, CommandResponse, CommandRoute,
    DocumentSession, MidiCcAddArgs, MidiCcDeleteArgs, MidiCcUpdateArgs,
    ProjectCreateFromTemplateArgs, ProjectTemplatesArgs, UndoPolicy, cmd_ids as c,
    find_by_mcp_name, find_command, registry,
};
use aurtrack_core::{AssetId, ClipId, SampleRate, Tick, TrackId};
use aurtrack_doc::{
    Clip, ClipContent, MediaAsset, MidiExpressionKind, MidiExpressionPoint, Project, Track,
    TrackFreezeState, TrackKind,
};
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

fn add_asset(p: &mut Project, id: &str, frames: u64) -> AssetId {
    let aid = ok(AssetId::new(id));
    let hash = "0123456789abcdef".repeat(4);
    let path = format!("media/{id}.wav");
    let asset = MediaAsset::new(aid.clone(), id, path, hash, SampleRate::DEFAULT, frames, 2);
    p.assets.insert(aid.clone(), asset);
    aid
}

fn cc_events_of(s: &DocumentSession, tid: &str, cid: &str) -> Vec<MidiExpressionPoint> {
    let (t, cl) = (ok(TrackId::new(tid)), ok(ClipId::new(cid)));
    let clip = s
        .project()
        .and_then(|p| p.find_track(&t))
        .and_then(|tr| tr.clips.iter().find(|x| x.id == cl));
    match clip.map(|x| &x.content) {
        Some(ClipContent::Midi { cc_events, .. }) => cc_events.clone(),
        other => panic!("预期 MIDI 片段，实际：{other:?}"),
    }
}

fn midi_cc_fixture() -> DocumentSession {
    let mut p = Project::new("M8 MIDI CC 测试");
    let aid = add_asset(&mut p, "ast-a", 96_000);
    let faid = add_asset(&mut p, "ast-f", 96_000);
    let mc = Clip::new_midi(
        ok(ClipId::new("clp-m")),
        "旋律",
        Tick(480),
        Tick(1_920),
        vec![],
    );
    let ac = Clip::new_audio(ok(ClipId::new("clp-a")), "音", Tick::ZERO, Tick(1_920), aid);
    let fc = Clip::new_midi(
        ok(ClipId::new("clp-f")),
        "冻",
        Tick::ZERO,
        Tick(1_920),
        vec![],
    );
    let frz = TrackFreezeState::new(faid, 96_000, SampleRate::DEFAULT, 4_800);
    p.tracks.extend([
        Track::new(ok(TrackId::new("trk-m")), "合成", TrackKind::Midi).with_clip(mc),
        Track::new(ok(TrackId::new("trk-a")), "人声", TrackKind::Audio).with_clip(ac),
        Track::new(ok(TrackId::new("trk-f")), "冻结", TrackKind::Midi)
            .with_clip(fc)
            .with_freeze(frz),
    ]);
    DocumentSession::with_project(p)
}

fn check_spec(
    s: &mut DocumentSession,
    row: (&str, &str, &str, CommandRoute, UndoPolicy, Option<&str>),
) {
    let (cid, raw_id, mcp, route, undo, req) = row;
    assert_eq!(cid, raw_id);
    let spec = ok(find_command(raw_id).ok_or(raw_id));
    assert_eq!((spec.mcp_name, spec.route, spec.undo), (mcp, route, undo));
    assert_eq!(find_by_mcp_name(mcp).map(|x| x.id), Some(raw_id));
    let schema = ok(serde_json::to_value(spec.args_schema()));
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema.get("required").cloned(), req.map(j));
    if route == CommandRoute::Runtime {
        fail(s, raw_id, "{}", "validation_failed");
    }
}

#[test]
fn m8_registry_100_bijection_and_strict_schemas() {
    let entries = registry();
    assert_eq!(entries.len(), 100);

    let (mut ids, mut mcps) = (BTreeSet::new(), BTreeSet::new());
    for spec in entries {
        assert!(ids.insert(spec.id), "重复命令 ID：{}", spec.id);
        assert!(mcps.insert(spec.mcp_name), "重复 MCP 名：{}", spec.mcp_name);
        assert_eq!(find_command(spec.id).map(|x| x.id), Some(spec.id));
        assert_eq!(find_by_mcp_name(spec.mcp_name).map(|x| x.id), Some(spec.id));
        assert_eq!(
            ok(serde_json::to_value(spec.args_schema()))["type"],
            "object"
        );
    }

    let mut s = DocumentSession::with_project(Project::new("注册表检查"));
    let (doc, rt) = (CommandRoute::Document, CommandRoute::Runtime);
    let (sn, co, no) = (
        UndoPolicy::Snapshot,
        UndoPolicy::CoalesceByGesture,
        UndoPolicy::None,
    );
    let r_add = Some(r#"["clip_id","kind","tick","track_id","value"]"#);
    let r_upd = Some(r#"["clip_id","event_id","track_id"]"#);
    let r_clip = Some(r#"["clip_id","track_id"]"#);
    let r_tpl = Some(r#"["template_id"]"#);
    for row in [
        (
            c::MIDI_CC_ADD,
            "midi_cc.add",
            "aurtrack_midi_cc_add",
            doc,
            sn,
            r_add,
        ),
        (
            c::MIDI_CC_UPDATE,
            "midi_cc.update",
            "aurtrack_midi_cc_update",
            doc,
            co,
            r_upd,
        ),
        (
            c::MIDI_CC_DELETE,
            "midi_cc.delete",
            "aurtrack_midi_cc_delete",
            doc,
            sn,
            r_clip,
        ),
        (
            c::CLIP_SLICE_TRANSIENTS,
            "clip.slice_transients",
            "aurtrack_clip_slice_transients",
            rt,
            no,
            r_clip,
        ),
        (
            c::PROJECT_TEMPLATES,
            "project.templates",
            "aurtrack_project_templates",
            rt,
            no,
            None,
        ),
        (
            c::PROJECT_CREATE_FROM_TEMPLATE,
            "project.create_from_template",
            "aurtrack_project_create_from_template",
            rt,
            no,
            r_tpl,
        ),
    ] {
        check_spec(&mut s, row);
    }
}

#[test]
fn m8_arg_structs_enforce_defaults_and_deny_unknown_fields() {
    assert_eq!(
        ok(serde_json::from_str::<ProjectTemplatesArgs>("{}")),
        ProjectTemplatesArgs::default()
    );
    let slice: ClipSliceTransientsArgs =
        ok(serde_json::from_str(r#"{"track_id":"t","clip_id":"c"}"#));
    assert!(slice.sensitivity.is_none() && slice.min_gap_ms.is_none() && slice.mode.is_none());
    let tpl: ProjectCreateFromTemplateArgs =
        ok(serde_json::from_str(r#"{"template_id":"electronic"}"#));
    assert_eq!((tpl.template_id.as_str(), tpl.name), ("electronic", None));

    reject::<MidiCcAddArgs>(
        r#"{"track_id":"t","clip_id":"c","tick":0,"kind":{"type":"pitch_bend"},"value":0.0,"x":1}"#,
    );
    reject::<MidiCcUpdateArgs>(r#"{"track_id":"t","clip_id":"c","event_id":"e","x":1}"#);
    reject::<MidiCcDeleteArgs>(r#"{"track_id":"t","clip_id":"c","event_id":"e","x":1}"#);
    reject::<ClipSliceTransientsArgs>(r#"{"track_id":"t","clip_id":"c","x":1}"#);
    reject::<ProjectTemplatesArgs>(r#"{"x":1}"#);
    reject::<ProjectCreateFromTemplateArgs>(r#"{"template_id":"tpl","x":1}"#);
}

#[test]
fn midi_cc_crud_gesture_coalesce_query_summary_and_undo() {
    let mut s = midi_cc_fixture();
    let r1 = exec(
        &mut s,
        c::MIDI_CC_ADD,
        r#"{"id":"mcc-b","track_id":"trk-m","clip_id":"clp-m","tick":480,"kind":{"type":"cc","controller":1},"value":0.75}"#,
    );
    assert_eq!(r1.data["event_id"], "mcc-b");
    assert_eq!(r1.data["kind"], j(r#"{"type":"cc","controller":1}"#));
    assert_eq!(
        (&r1.data["tick"], &r1.data["value"]),
        (&j("480"), &j("0.75"))
    );

    let _ = exec(
        &mut s,
        c::MIDI_CC_ADD,
        r#"{"id":"mcc-a","track_id":"trk-m","clip_id":"clp-m","tick":480,"kind":{"type":"pitch_bend"},"value":-0.25}"#,
    );
    let r3 = exec(
        &mut s,
        c::MIDI_CC_ADD,
        r#"{"track_id":"trk-m","clip_id":"clp-m","tick":120,"kind":{"type":"cc","controller":64},"value":1.0}"#,
    );
    let auto_id = ok(r3.data["event_id"].as_str().ok_or("缺少 event_id")).to_owned();

    // 验证稳定排序 (tick, id) 以及 summary/query 输出。
    let ids: Vec<String> = cc_events_of(&s, "trk-m", "clp-m")
        .into_iter()
        .map(|ev| ev.id.to_string())
        .collect();
    assert_eq!(ids, vec![auto_id.clone(), "mcc-a".into(), "mcc-b".into()]);
    let clips_q = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/tracks/trk-m/clips"}"#,
    );
    assert_eq!(clips_q.data["items"][0]["cc_event_count"], 3);
    let clip_q = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/tracks/trk-m/clips/clp-m"}"#,
    );
    assert_eq!(
        clip_q.data["clip"]["cc_events"].as_array().map(Vec::len),
        Some(3)
    );
    assert_eq!(clip_q.data["clip"]["cc_events"][1]["id"], "mcc-a");

    // 连续手势更新 mcc-b：合并为单条撤销记录并触发重新排序。
    let depth0 = s.history_status().undo_depth;
    let mut tok = None;
    for (tick, val) in [(240_i64, 0.5_f32), (60, 0.2), (0, 0.1)] {
        let raw = format!(
            r#"{{"track_id":"trk-m","clip_id":"clp-m","event_id":"mcc-b","tick":{tick},"value":{val}}}"#
        );
        let resp = exec_g(&mut s, c::MIDI_CC_UPDATE, &raw, "drag-cc");
        match &tok {
            None => tok = resp.undo_token.clone(),
            Some(prev) => assert_eq!(resp.undo_token.as_ref(), Some(prev)),
        }
    }
    assert_eq!(s.history_status().undo_depth, depth0 + 1);
    let dragged = cc_events_of(&s, "trk-m", "clp-m");
    assert_eq!(
        (dragged[0].id.as_str(), dragged[0].tick),
        ("mcc-b", Tick::ZERO)
    );
    assert!((dragged[0].value - 0.1).abs() < 1e-6);

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(cc_events_of(&s, "trk-m", "clp-m")[2].tick, Tick(480));
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(cc_events_of(&s, "trk-m", "clp-m")[0].id.as_str(), "mcc-b");

    // 单个与批量删除，以及撤销恢复。
    let d1 = exec(
        &mut s,
        c::MIDI_CC_DELETE,
        r#"{"track_id":"trk-m","clip_id":"clp-m","event_id":"mcc-b"}"#,
    );
    assert_eq!(d1.data["deleted_ids"], j(r#"["mcc-b"]"#));
    assert_eq!(d1.data["remaining_count"], 2);
    let d2_raw =
        format!(r#"{{"track_id":"trk-m","clip_id":"clp-m","event_ids":["mcc-a","{auto_id}"]}}"#);
    assert_eq!(
        exec(&mut s, c::MIDI_CC_DELETE, &d2_raw).data["remaining_count"],
        0
    );
    assert_eq!(cc_events_of(&s, "trk-m", "clp-m").len(), 0);
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(cc_events_of(&s, "trk-m", "clp-m").len(), 2);
}

#[test]
fn midi_cc_rejects_invalid_values_non_midi_clips_frozen_and_missing() {
    let mut s = midi_cc_fixture();
    for raw in [
        r#"{"id":"mcc-ok","track_id":"trk-m","clip_id":"clp-m","tick":100,"kind":{"type":"cc","controller":74},"value":0.5}"#,
        r#"{"id":"mcc-pb","track_id":"trk-m","clip_id":"clp-m","tick":200,"kind":{"type":"pitch_bend"},"value":0.0}"#,
    ] {
        let _ = exec(&mut s, c::MIDI_CC_ADD, raw);
    }
    let (rev0, depth0) = (s.revision(), s.history_status().undo_depth);

    let (add, upd, del) = (c::MIDI_CC_ADD, c::MIDI_CC_UPDATE, c::MIDI_CC_DELETE);
    for raw in [
        r#"{"track_id":"trk-m","clip_id":"clp-m","tick":0,"kind":{"type":"cc","controller":128},"value":0.5}"#,
        r#"{"track_id":"trk-m","clip_id":"clp-m","tick":0,"kind":{"type":"cc","controller":1},"value":-0.1}"#,
        r#"{"track_id":"trk-m","clip_id":"clp-m","tick":0,"kind":{"type":"cc","controller":1},"value":1.1}"#,
        r#"{"track_id":"trk-m","clip_id":"clp-m","tick":0,"kind":{"type":"pitch_bend"},"value":-1.2}"#,
        r#"{"track_id":"trk-m","clip_id":"clp-m","tick":-10,"kind":{"type":"pitch_bend"},"value":0.0}"#,
        r#"{"id":"mcc-ok","track_id":"trk-m","clip_id":"clp-m","tick":0,"kind":{"type":"pitch_bend"},"value":0.0}"#,
        r#"{"track_id":"trk-f","clip_id":"clp-f","tick":0,"kind":{"type":"cc","controller":1},"value":0.5}"#,
    ] {
        fail(&mut s, add, raw, "validation_failed");
    }
    for raw in [
        r#"{"track_id":"trk-m","clip_id":"clp-m","event_id":"mcc-ok","value":1.5}"#,
        r#"{"track_id":"trk-m","clip_id":"clp-m","event_id":"mcc-pb","value":1.5}"#,
        r#"{"track_id":"trk-f","clip_id":"clp-f","event_id":"mcc-ok","value":0.5}"#,
    ] {
        fail(&mut s, upd, raw, "validation_failed");
    }
    let f_del = r#"{"track_id":"trk-f","clip_id":"clp-f","event_id":"mcc-ok"}"#;
    fail(&mut s, del, f_del, "validation_failed");

    // 非 MIDI（音频）片段拒绝为 invalid_args；缺失 ID 拒绝为 not_found；空删除拒绝为 invalid_args。
    let a_add = r#"{"track_id":"trk-a","clip_id":"clp-a","tick":0,"kind":{"type":"cc","controller":1},"value":0.5}"#;
    let a_upd = r#"{"track_id":"trk-a","clip_id":"clp-a","event_id":"mcc-ok","value":0.5}"#;
    let a_del = r#"{"track_id":"trk-a","clip_id":"clp-a","event_id":"mcc-ok"}"#;
    let m_upd = r#"{"track_id":"trk-m","clip_id":"clp-m","event_id":"mcc-missing","value":0.2}"#;
    let empty_del = r#"{"track_id":"trk-m","clip_id":"clp-m"}"#;
    let miss_del = r#"{"track_id":"trk-m","clip_id":"clp-m","event_ids":["mcc-ok","mcc-missing"]}"#;
    for (cmd, raw, code) in [
        (add, a_add, "invalid_args"),
        (upd, a_upd, "invalid_args"),
        (del, a_del, "invalid_args"),
        (upd, m_upd, "not_found"),
        (del, empty_del, "invalid_args"),
        (del, miss_del, "not_found"),
    ] {
        fail(&mut s, cmd, raw, code);
    }

    assert_eq!(
        (s.revision(), s.history_status().undo_depth),
        (rev0, depth0)
    );
    assert_eq!(cc_events_of(&s, "trk-m", "clp-m").len(), 2);
}

#[test]
fn clip_split_splits_and_shifts_midi_cc_events_with_fresh_ids_and_undo() {
    let mut s = midi_cc_fixture();
    for raw in [
        r#"{"id":"mcc-0","track_id":"trk-m","clip_id":"clp-m","tick":0,"kind":{"type":"cc","controller":1},"value":0.2}"#,
        r#"{"id":"mcc-480","track_id":"trk-m","clip_id":"clp-m","tick":480,"kind":{"type":"pitch_bend"},"value":-0.5}"#,
        r#"{"id":"mcc-960","track_id":"trk-m","clip_id":"clp-m","tick":960,"kind":{"type":"cc","controller":64},"value":1.0}"#,
        r#"{"id":"mcc-1440","track_id":"trk-m","clip_id":"clp-m","tick":1440,"kind":{"type":"pitch_bend"},"value":0.75}"#,
    ] {
        let _ = exec(&mut s, c::MIDI_CC_ADD, raw);
    }

    // 片段起始 480、时长 1920；在绝对刻 1440 拆分 -> split_offset = 960。
    let resp = exec(
        &mut s,
        c::CLIP_SPLIT,
        r#"{"track_id":"trk-m","clip_id":"clp-m","split_tick":1440,"right_clip_id":"clp-r"}"#,
    );
    assert_eq!(resp.data["left_duration"], 960);
    assert_eq!(resp.data["right_duration"], 960);

    let (left, right) = (
        cc_events_of(&s, "trk-m", "clp-m"),
        cc_events_of(&s, "trk-m", "clp-r"),
    );
    assert_eq!(left.len(), 2);
    assert_eq!(
        (left[0].id.as_str(), left[0].tick, left[0].kind),
        ("mcc-0", Tick(0), MidiExpressionKind::Cc { controller: 1 })
    );
    assert_eq!(
        (left[1].id.as_str(), left[1].tick, left[1].kind),
        ("mcc-480", Tick(480), MidiExpressionKind::PitchBend)
    );

    assert_eq!(right.len(), 2);
    assert_ne!(right[0].id.as_str(), "mcc-960");
    assert_ne!(right[1].id.as_str(), "mcc-1440");
    assert_ne!(right[0].id, right[1].id);
    assert_eq!(
        (right[0].tick, right[0].kind),
        (Tick(0), MidiExpressionKind::Cc { controller: 64 })
    );
    assert!((right[0].value - 1.0).abs() < 1e-6);
    assert_eq!(
        (right[1].tick, right[1].kind),
        (Tick(480), MidiExpressionKind::PitchBend)
    );
    assert!((right[1].value - 0.75).abs() < 1e-6);

    let clips_q = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/tracks/trk-m/clips"}"#,
    );
    assert_eq!(clips_q.data["items"][0]["cc_event_count"], 2);
    assert_eq!(clips_q.data["items"][1]["cc_event_count"], 2);

    // 单步撤销完整恢复原始片段及全部 4 条原 ID 表情事件。
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    let restored = cc_events_of(&s, "trk-m", "clp-m");
    assert_eq!(restored.len(), 4);
    assert_eq!(restored[2].id.as_str(), "mcc-960");
    assert_eq!(restored[3].id.as_str(), "mcc-1440");

    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(cc_events_of(&s, "trk-m", "clp-m").len(), 2);
    assert_eq!(cc_events_of(&s, "trk-m", "clp-r").len(), 2);
}
