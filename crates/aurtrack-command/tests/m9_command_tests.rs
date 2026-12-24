use std::collections::BTreeSet;
use std::fmt::Debug;

use aurtrack_command::args::{
    BusCreateArgs, BusUpdateArgs, ClipUpdateArgs, ProjectUpdateArgs, TrackCreateArgs,
    TrackUpdateArgs,
};
use aurtrack_command::{
    ClipConsolidateArgs, ClipDuplicateArgs, CommandError, CommandRequest, CommandResponse,
    CommandRoute, DocumentSession, TrackDuplicateArgs, TrackReorderArgs, UndoPolicy, cmd_ids as c,
    find_by_mcp_name, find_command, registry,
};
use aurtrack_core::{
    AssetId, BusId, ClipId, GroupId, MidiExpressionId, MidiPitch, NodeId, NoteId, SampleRate, Tick,
    TrackId,
};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, FadeCurve, MASTER_BUS_ID, MediaAsset, MidiExpressionPoint, Note,
    Project, Track, TrackFreezeState, TrackKind,
};
use aurtrack_graph::{PRESET_FX_COMPRESSOR, PRESET_SYNTH_BASIC};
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

fn find_clip<'a>(s: &'a DocumentSession, tid: &str, cid: &str) -> &'a Clip {
    let (t, cl) = (ok(TrackId::new(tid)), ok(ClipId::new(cid)));
    let track = ok(s.project().and_then(|p| p.find_track(&t)).ok_or("miss trk"));
    ok(track.clips.iter().find(|x| x.id == cl).ok_or("miss clp"))
}

fn clip_fixture() -> DocumentSession {
    let mut p = Project::new("M9 片段测试");
    let aid = add_asset(&mut p, "ast-a", 240_000);
    let faid = add_asset(&mut p, "ast-f", 96_000);
    let nid = ok(NoteId::new("nte-1"));
    let note = Note::new(nid, ok(MidiPitch::new(60)), Tick(120), Tick(480));
    let eid = ok(MidiExpressionId::new("mcc-1"));
    let cc = MidiExpressionPoint::cc(eid, Tick(240), 1, 0.75);
    let m_content = ClipContent::midi(vec![note]).with_cc_events(vec![cc]);
    let mc = Clip::new(
        ok(ClipId::new("clp-m")),
        "主旋律",
        Tick(480),
        Tick(1_920),
        m_content,
    );
    let a_content = ClipContent::audio(aid)
        .with_source_offset_frames(512)
        .with_reversed(true)
        .with_playback_rate(1.5)
        .with_pitch_semitones(2.5)
        .with_preserve_pitch(true);
    let ac = Clip::new(
        ok(ClipId::new("clp-a")),
        "鼓环",
        Tick(960),
        Tick(1_920),
        a_content,
    )
    .with_fades(1_024, 2_048, FadeCurve::EqualPower, FadeCurve::Logarithmic);
    let fc = Clip::new_midi(
        ok(ClipId::new("clp-f")),
        "冻",
        Tick::ZERO,
        Tick(960),
        vec![],
    );
    let frz = TrackFreezeState::new(faid, 96_000, SampleRate::DEFAULT, 4_800);
    p.tracks.extend([
        Track::new(ok(TrackId::new("trk-m")), "合成器", TrackKind::Midi).with_clip(mc),
        Track::new(ok(TrackId::new("trk-a")), "采样", TrackKind::Audio).with_clip(ac),
        Track::new(ok(TrackId::new("trk-f")), "冻结轨", TrackKind::Midi)
            .with_clip(fc)
            .with_freeze(frz),
    ]);
    DocumentSession::with_project(p)
}

#[test]
fn m9_registry_100_bijection_schemas_and_strict_args() {
    let entries = registry();
    assert_eq!(entries.len(), 100);

    let (mut ids, mut mcps) = (BTreeSet::new(), BTreeSet::new());
    for spec in entries {
        assert!(ids.insert(spec.id), "重复命令 ID：{}", spec.id);
        assert!(mcps.insert(spec.mcp_name), "重复 MCP 名：{}", spec.mcp_name);
        assert_eq!(find_command(spec.id).map(|x| x.id), Some(spec.id));
        assert_eq!(find_by_mcp_name(spec.mcp_name).map(|x| x.id), Some(spec.id));
        let sc = ok(serde_json::to_value(spec.args_schema()));
        assert_eq!(sc["type"], "object");
        assert_eq!(sc["additionalProperties"], false);
    }

    let mut s = DocumentSession::with_project(Project::new("M9 注册表"));
    let (doc, rt) = (CommandRoute::Document, CommandRoute::Runtime);
    let sn = UndoPolicy::Snapshot;
    let rows = [
        (
            c::CLIP_DUPLICATE,
            "clip.duplicate",
            "aurtrack_clip_duplicate",
            doc,
            r#"["clip_id","track_id"]"#,
        ),
        (
            c::CLIP_CONSOLIDATE,
            "clip.consolidate",
            "aurtrack_clip_consolidate",
            rt,
            r#"["clip_ids","track_id"]"#,
        ),
        (
            c::TRACK_DUPLICATE,
            "track.duplicate",
            "aurtrack_track_duplicate",
            doc,
            r#"["track_id"]"#,
        ),
        (
            c::TRACK_REORDER,
            "track.reorder",
            "aurtrack_track_reorder",
            doc,
            r#"["to_index","track_id"]"#,
        ),
    ];
    for (cid, raw_id, mcp, route, req) in rows {
        assert_eq!(cid, raw_id);
        let spec = ok(find_command(raw_id).ok_or(raw_id));
        assert_eq!((spec.mcp_name, spec.route, spec.undo), (mcp, route, sn));
        assert_eq!(find_by_mcp_name(mcp).map(|x| x.id), Some(raw_id));
        let sc = ok(serde_json::to_value(spec.args_schema()));
        assert_eq!(sc["required"], j(req));
        if route == CommandRoute::Runtime {
            fail(&mut s, raw_id, "{}", "validation_failed");
        }
    }

    let cons = ok(find_command(c::CLIP_CONSOLIDATE).ok_or("missing")).args_schema();
    let cons_v = ok(serde_json::to_value(cons));
    assert_eq!(cons_v["properties"]["clip_ids"]["minItems"], 1);

    reject::<ClipDuplicateArgs>(r#"{"track_id":"t","clip_id":"c","extra":1}"#);
    reject::<ClipConsolidateArgs>(r#"{"track_id":"t","clip_ids":["c"],"extra":1}"#);
    reject::<TrackDuplicateArgs>(r#"{"track_id":"t","extra":1}"#);
    reject::<TrackReorderArgs>(r#"{"track_id":"t","to_index":0,"extra":1}"#);
    reject::<ClipUpdateArgs>(r#"{"track_id":"t","clip_id":"c","extra":1}"#);
    reject::<ProjectUpdateArgs>(r#"{"auto_crossfade":false,"extra":1}"#);
    reject::<TrackCreateArgs>(r#"{"name":"T","kind":"midi","extra":1}"#);
    reject::<TrackUpdateArgs>(r#"{"track_id":"t","extra":1}"#);
    reject::<BusCreateArgs>(r#"{"name":"B","extra":1}"#);
    reject::<BusUpdateArgs>(r#"{"bus_id":"b","extra":1}"#);
}

#[test]
fn clip_update_muted_loop_and_clip_split_semantics() {
    let mut s = clip_fixture();
    let u_m = r#"{"track_id":"trk-m","clip_id":"clp-m","muted":true,"loop_enabled":true,"loop_length":960}"#;
    let u_a = r#"{"track_id":"trk-a","clip_id":"clp-a","muted":true,"loop_enabled":true,"loop_length":480}"#;
    let r_m = exec(&mut s, c::CLIP_UPDATE, u_m);
    assert_eq!(r_m.data["muted"], true);
    assert_eq!(r_m.data["loop_enabled"], true);
    assert_eq!(r_m.data["loop_length"], 960);
    assert_eq!(exec(&mut s, c::CLIP_UPDATE, u_a).data["loop_length"], 480);

    let q_m = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/tracks/trk-m/clips/clp-m"}"#,
    );
    assert_eq!(q_m.data["clip"]["muted"], true);
    assert_eq!(q_m.data["clip"]["loop_enabled"], true);
    assert_eq!(q_m.data["clip"]["loop_length"], 960);

    // 冲突与非法 loop_length <= 0 必须被拒绝且不污染历史与状态。
    let (rev0, depth0) = (s.revision(), s.history_status().undo_depth);
    let bad_cases = [
        (
            r#"{"track_id":"trk-m","clip_id":"clp-m","loop_length":480,"clear_loop_length":true}"#,
            "invalid_args",
        ),
        (
            r#"{"track_id":"trk-m","clip_id":"clp-m","loop_length":0}"#,
            "validation_failed",
        ),
        (
            r#"{"track_id":"trk-m","clip_id":"clp-m","loop_length":-480}"#,
            "validation_failed",
        ),
    ];
    for (raw, code) in bad_cases {
        fail(&mut s, c::CLIP_UPDATE, raw, code);
    }
    assert_eq!(
        (s.revision(), s.history_status().undo_depth),
        (rev0, depth0)
    );
    assert_eq!(find_clip(&s, "trk-m", "clp-m").loop_length, Some(Tick(960)));

    let clr = r#"{"track_id":"trk-a","clip_id":"clp-a","clear_loop_length":true}"#;
    assert!(exec(&mut s, c::CLIP_UPDATE, clr).data["loop_length"].is_null());
    assert_eq!(find_clip(&s, "trk-a", "clp-a").loop_length, None);

    // clip.split：左右均保留 muted；左保留 loop_enabled/loop_length，右重置 loop 为 false/None。
    let sm = r#"{"track_id":"trk-m","clip_id":"clp-m","split_tick":1440,"right_clip_id":"clp-mr"}"#;
    let sa = r#"{"track_id":"trk-a","clip_id":"clp-a","split_tick":1920,"right_clip_id":"clp-ar"}"#;
    let _ = exec(&mut s, c::CLIP_SPLIT, sm);
    let (lm, rm) = (
        find_clip(&s, "trk-m", "clp-m"),
        find_clip(&s, "trk-m", "clp-mr"),
    );
    assert_eq!(
        (lm.muted, lm.loop_enabled, lm.loop_length),
        (true, true, Some(Tick(960)))
    );
    assert_eq!(
        (rm.muted, rm.loop_enabled, rm.loop_length),
        (true, false, None)
    );

    let _ = exec(&mut s, c::CLIP_SPLIT, sa);
    let (la, ra) = (
        find_clip(&s, "trk-a", "clp-a"),
        find_clip(&s, "trk-a", "clp-ar"),
    );
    assert_eq!((la.muted, la.loop_enabled), (true, true));
    assert_eq!(
        (ra.muted, ra.loop_enabled, ra.loop_length),
        (true, false, None)
    );
}

#[test]
fn project_auto_crossfade_and_track_bus_colors() {
    let mut s = DocumentSession::with_project(Project::new("M9 颜色与交叉淡变"));
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["auto_crossfade"],
        true
    );
    let upd = exec(&mut s, c::PROJECT_UPDATE, r#"{"auto_crossfade":false}"#);
    assert_eq!(upd.data["auto_crossfade"], false);
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(s.project().map(|p| p.auto_crossfade), Some(true));
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(s.project().map(|p| p.auto_crossfade), Some(false));

    let tc_raw = r#"{"id":"trk-c","name":"主唱","kind":"audio","color":"teal"}"#;
    let bc_raw = r#"{"id":"bus-c","name":"人声组","color":"amber"}"#;
    assert_eq!(exec(&mut s, c::TRACK_CREATE, tc_raw).data["color"], "teal");
    assert_eq!(exec(&mut s, c::BUS_CREATE, bc_raw).data["color"], "amber");

    let sum = exec(&mut s, c::PROJECT_SUMMARY, "{}");
    assert_eq!(sum.data["tracks"][0]["color"], "teal");
    assert_eq!(sum.data["buses"][0]["color"], "amber");

    let tu_raw = r#"{"track_id":"trk-c","color":"rose"}"#;
    let bu_raw = r#"{"bus_id":"bus-c","color":"violet"}"#;
    assert_eq!(exec(&mut s, c::TRACK_UPDATE, tu_raw).data["color"], "rose");
    assert_eq!(exec(&mut s, c::BUS_UPDATE, bu_raw).data["color"], "violet");

    // 非法色名、冲突参数与主总线色名编辑均拒绝且零状态污染。
    let (rev0, depth0) = (s.revision(), s.history_status().undo_depth);
    let long_color = "a".repeat(33);
    for bad in ["", "   ", "#ff0000", "bad color", &long_color] {
        let tr = format!(r#"{{"track_id":"trk-c","color":"{bad}"}}"#);
        let bs = format!(r#"{{"bus_id":"bus-c","color":"{bad}"}}"#);
        fail(&mut s, c::TRACK_UPDATE, &tr, "validation_failed");
        fail(&mut s, c::BUS_UPDATE, &bs, "validation_failed");
    }
    let m_col = format!(r#"{{"bus_id":"{MASTER_BUS_ID}","color":"teal"}}"#);
    let m_clr = format!(r#"{{"bus_id":"{MASTER_BUS_ID}","clear_color":true}}"#);
    let rejects = [
        (
            c::TRACK_CREATE,
            r##"{"name":"坏","kind":"midi","color":"#123456"}"##,
            "validation_failed",
        ),
        (
            c::BUS_CREATE,
            r#"{"name":"空","color":"   "}"#,
            "validation_failed",
        ),
        (
            c::TRACK_UPDATE,
            r#"{"track_id":"trk-c","color":"teal","clear_color":true}"#,
            "invalid_args",
        ),
        (
            c::BUS_UPDATE,
            r#"{"bus_id":"bus-c","color":"teal","clear_color":true}"#,
            "invalid_args",
        ),
        (c::BUS_UPDATE, m_col.as_str(), "invalid_args"),
        (c::BUS_UPDATE, m_clr.as_str(), "invalid_args"),
    ];
    for (cmd, raw, code) in rejects {
        fail(&mut s, cmd, raw, code);
    }
    assert_eq!(
        (s.revision(), s.history_status().undo_depth),
        (rev0, depth0)
    );

    let t_clr = r#"{"track_id":"trk-c","clear_color":true}"#;
    let b_clr = r#"{"bus_id":"bus-c","clear_color":true}"#;
    assert!(exec(&mut s, c::TRACK_UPDATE, t_clr).data["color"].is_null());
    assert!(exec(&mut s, c::BUS_UPDATE, b_clr).data["color"].is_null());
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    let bid = ok(BusId::new("bus-c"));
    let col = s
        .project()
        .and_then(|p| p.find_bus(&bid))
        .and_then(|b| b.color.as_deref());
    assert_eq!(col, Some("violet"));
}

#[test]
fn clip_duplicate_midi_audio_fresh_ids_frozen_guard_and_undo() {
    let mut s = clip_fixture();
    for raw in [
        r#"{"track_id":"trk-m","clip_id":"clp-m","muted":true,"loop_enabled":true,"loop_length":960}"#,
        r#"{"track_id":"trk-a","clip_id":"clp-a","muted":true,"loop_enabled":true,"loop_length":480}"#,
    ] {
        let _ = exec(&mut s, c::CLIP_UPDATE, raw);
    }

    let bad = [
        (
            r#"{"track_id":"trk-f","clip_id":"clp-f"}"#,
            "validation_failed",
        ),
        (
            r#"{"track_id":"trk-m","clip_id":"clp-m","new_clip_id":"clp-a"}"#,
            "validation_failed",
        ),
        (
            r#"{"track_id":"trk-m","clip_id":"clp-m","target_start":-10}"#,
            "validation_failed",
        ),
        (
            r#"{"track_id":"trk-m","clip_id":"clp-missing"}"#,
            "not_found",
        ),
    ];
    for (raw, code) in bad {
        fail(&mut s, c::CLIP_DUPLICATE, raw, code);
    }

    // 默认复制 MIDI 片段：起点紧接原片段 end() = 2400，音符与 CC 获得全新 ID。
    let dm_req = r#"{"track_id":"trk-m","clip_id":"clp-m"}"#;
    let dm = exec(&mut s, c::CLIP_DUPLICATE, dm_req);
    let new_mid = ok(dm.data["clip_id"].as_str().ok_or("缺少 clip_id")).to_owned();
    assert_eq!(dm.data["source_clip_id"], "clp-m");
    assert_eq!(
        (&dm.data["start"], &dm.data["duration"]),
        (&j("2400"), &j("1920"))
    );
    assert_eq!(dm.data["name"], "主旋律 副本");

    let dup_m = find_clip(&s, "trk-m", &new_mid);
    assert_eq!(
        (dup_m.muted, dup_m.loop_enabled, dup_m.loop_length),
        (true, true, Some(Tick(960)))
    );
    match &dup_m.content {
        ClipContent::Midi { notes, cc_events } => {
            assert_eq!((notes.len(), cc_events.len()), (1, 1));
            assert_ne!(notes[0].id.as_str(), "nte-1");
            assert_eq!((notes[0].pitch.as_u8(), notes[0].start), (60, Tick(120)));
            assert_ne!(cc_events[0].id.as_str(), "mcc-1");
            assert_eq!(cc_events[0].tick, Tick(240));
        },
        other => panic!("预期 MIDI 片段：{other:?}"),
    }

    // 复制音频片段并验证淡变、变速移调、循环与撤销/重做。
    let a_req = r#"{"track_id":"trk-a","clip_id":"clp-a","target_start":3840,"new_clip_id":"clp-a2","name":"鼓环 B"}"#;
    let da = exec(&mut s, c::CLIP_DUPLICATE, a_req);
    assert_eq!(da.data["clip_id"], "clp-a2");
    assert_eq!(da.data["start"], 3_840);
    assert_eq!(da.data["name"], "鼓环 B");
    let dup_a = find_clip(&s, "trk-a", "clp-a2");
    assert_eq!(
        (dup_a.muted, dup_a.loop_enabled, dup_a.loop_length),
        (true, true, Some(Tick(480)))
    );
    assert_eq!(dup_a.content, find_clip(&s, "trk-a", "clp-a").content);

    let tid_a = ok(TrackId::new("trk-a"));
    let clip_cnt = |ses: &DocumentSession| {
        ses.project()
            .and_then(|p| p.find_track(&tid_a))
            .map(|t| t.clips.len())
    };
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(clip_cnt(&s), Some(1));
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(clip_cnt(&s), Some(2));
}

#[test]
fn track_duplicate_clones_devices_clips_clears_freeze_and_undoes() {
    let mut s = clip_fixture();
    let add_grp =
        format!(r#"{{"id":"nde-syn","track_id":"trk-m","group_id":"{PRESET_SYNTH_BASIC}"}}"#);
    for (cmd, raw) in [
        (c::BUS_CREATE, r#"{"id":"bus-sub","name":"子组"}"#),
        (c::BUS_CREATE, r#"{"id":"bus-fx","name":"混响"}"#),
        (
            c::TRACK_UPDATE,
            r#"{"track_id":"trk-m","output_bus":"bus-sub","color":"teal","gain":0.7,"pan":-0.25,"muted":true}"#,
        ),
        (
            c::TRACK_SEND_SET,
            r#"{"track_id":"trk-m","target_bus":"bus-fx","gain":0.4,"pre_fader":true}"#,
        ),
        (c::DEVICE_ADD_GROUP, add_grp.as_str()),
        (
            c::DEVICE_ADD_CLAP,
            r#"{"id":"nde-cl","track_id":"trk-m","plugin_id":"org.ex.eq","plugin_path":"/p/eq.clap","name":"EQ"}"#,
        ),
        (
            c::DEVICE_SET_SIDECHAIN,
            r#"{"device_id":"nde-cl","source":{"type":"track","track_id":"trk-a","pre_fader":true}}"#,
        ),
    ] {
        let _ = exec(&mut s, cmd, raw);
    }

    // 1. 全量克隆：紧接 trk-m 插入索引 1，设备、片段、音符与 CC 全新 ID。
    let d_req = r#"{"track_id":"trk-m","new_track_id":"trk-m2"}"#;
    let dup = exec(&mut s, c::TRACK_DUPLICATE, d_req);
    assert_eq!(dup.data["source_track_id"], "trk-m");
    assert_eq!(dup.data["track_id"], "trk-m2");
    assert_eq!(dup.data["index"], 1);
    assert_eq!(dup.data["name"], "合成器 副本");
    assert_eq!(
        (&dup.data["clip_count"], &dup.data["device_count"]),
        (&j("1"), &j("2"))
    );

    let cloned = &ok(s.project().ok_or("缺少工程")).tracks[1];
    assert_eq!(cloned.id.as_str(), "trk-m2");
    assert_eq!(cloned.color.as_deref(), Some("teal"));
    assert_eq!(cloned.output_bus.as_str(), "bus-sub");
    assert_eq!((cloned.sends.len(), cloned.devices.len()), (1, 2));
    assert_ne!(cloned.devices[0].id().as_str(), "nde-syn");
    assert_ne!(cloned.devices[1].id().as_str(), "nde-cl");
    assert!(cloned.devices[1].sidechain_source().is_some());
    assert_ne!(cloned.clips[0].id.as_str(), "clp-m");
    match &cloned.clips[0].content {
        ClipContent::Midi { notes, cc_events } => {
            assert_ne!(notes[0].id.as_str(), "nte-1");
            assert_ne!(cc_events[0].id.as_str(), "mcc-1");
        },
        other => panic!("预期 MIDI 片段：{other:?}"),
    }

    // 2. include_clips: false 与克隆冻结轨道清除 freeze。
    let nc_req = r#"{"track_id":"trk-m","include_clips":false,"name":"空轨副本"}"#;
    let nc = exec(&mut s, c::TRACK_DUPLICATE, nc_req);
    assert_eq!(
        (&nc.data["clip_count"], &nc.data["device_count"]),
        (&j("0"), &j("2"))
    );
    assert_eq!(nc.data["name"], "空轨副本");

    let fd_req = r#"{"track_id":"trk-f","new_track_id":"trk-f2"}"#;
    assert_eq!(
        exec(&mut s, c::TRACK_DUPLICATE, fd_req).data["clip_count"],
        1
    );
    let (tf, tf2) = (ok(TrackId::new("trk-f")), ok(TrackId::new("trk-f2")));
    let proj = ok(s.project().ok_or("缺少工程"));
    assert!(ok(proj.find_track(&tf).ok_or("miss")).is_frozen());
    assert!(!ok(proj.find_track(&tf2).ok_or("miss")).is_frozen());

    let n = proj.tracks.len();
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(s.project().map(|x| x.tracks.len()), Some(n - 1));
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(s.project().map(|x| x.tracks.len()), Some(n));

    for (raw, code) in [
        (r#"{"track_id":"trk-missing"}"#, "not_found"),
        (
            r#"{"track_id":"trk-m","new_track_id":"trk-m2"}"#,
            "validation_failed",
        ),
        (r#"{"track_id":"trk-m","name":"   "}"#, "validation_failed"),
    ] {
        fail(&mut s, c::TRACK_DUPLICATE, raw, code);
    }
}

#[test]
fn track_reorder_forward_backward_bounds_and_undo() {
    let mut p = Project::new("M9 轨道重排");
    let gid = ok(GroupId::new(PRESET_FX_COMPRESSOR));
    let comp = DeviceSlot::node_group(ok(NodeId::new("nde-c")), gid);
    p.tracks.extend([
        Track::new(ok(TrackId::new("trk-0")), "零", TrackKind::Midi).with_device(comp),
        Track::new(ok(TrackId::new("trk-1")), "一", TrackKind::Midi),
        Track::new(ok(TrackId::new("trk-2")), "二", TrackKind::Audio),
    ]);
    let mut s = DocumentSession::with_project(p);
    let order = |ses: &DocumentSession| -> Vec<String> {
        let proj = ok(ses.project().ok_or("miss"));
        proj.tracks.iter().map(|t| t.id.to_string()).collect()
    };

    let f_req = r#"{"track_id":"trk-0","to_index":2}"#;
    let fwd = exec(&mut s, c::TRACK_REORDER, f_req);
    assert_eq!(
        (&fwd.data["from_index"], &fwd.data["to_index"]),
        (&j("0"), &j("2"))
    );
    assert_eq!(order(&s), vec!["trk-1", "trk-2", "trk-0"]);

    let b_req = r#"{"track_id":"trk-0","to_index":0}"#;
    let bwd = exec(&mut s, c::TRACK_REORDER, b_req);
    assert_eq!(
        (&bwd.data["from_index"], &bwd.data["to_index"]),
        (&j("2"), &j("0"))
    );
    assert_eq!(order(&s), vec!["trk-0", "trk-1", "trk-2"]);

    let (rev0, depth0) = (s.revision(), s.history_status().undo_depth);
    let oob = r#"{"track_id":"trk-0","to_index":3}"#;
    let mis = r#"{"track_id":"trk-missing","to_index":0}"#;
    fail(&mut s, c::TRACK_REORDER, oob, "validation_failed");
    fail(&mut s, c::TRACK_REORDER, mis, "not_found");
    assert_eq!(
        (s.revision(), s.history_status().undo_depth),
        (rev0, depth0)
    );

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(order(&s), vec!["trk-1", "trk-2", "trk-0"]);
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(order(&s), vec!["trk-0", "trk-1", "trk-2"]);
}
