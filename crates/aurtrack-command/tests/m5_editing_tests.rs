use std::fmt::Debug;

use aurtrack_command::args::{
    ClipSplitArgs, MarkerCreateArgs, MarkerDeleteArgs, MarkerUpdateArgs, NoteQuantizeArgs,
};
use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, CommandRoute, DocumentSession, UndoPolicy,
    cmd_ids as c, find_by_mcp_name, find_command, registry,
};
use aurtrack_core::{
    AssetId, ClipId, Gain, MarkerId, MidiPitch, NoteId, SampleRate, Tick, TrackId,
};
use aurtrack_doc::{
    Clip, ClipContent, FadeCurve, MediaAsset, Note, Project, Track, TrackFreezeState, TrackKind,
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

fn fail_code(s: &mut DocumentSession, cmd: &str, raw: &str, expected: &str) {
    let e: CommandError = err(s.execute(CommandRequest::new(cmd, j(raw))));
    assert_eq!(e.code(), expected);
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

fn notes_of(s: &DocumentSession, tid: &str, cid: &str) -> Vec<Note> {
    let (t, cl) = (ok(TrackId::new(tid)), ok(ClipId::new(cid)));
    let clip = s
        .project()
        .and_then(|p| p.find_track(&t))
        .and_then(|tr| tr.clips.iter().find(|x| x.id == cl));
    match clip.map(|x| &x.content) {
        Some(ClipContent::Midi { notes, .. }) => notes.clone(),
        other => panic!("预期 MIDI 片段，实际：{other:?}"),
    }
}

fn audio_props(clip: &Clip) -> (u64, Gain, u64, u64, FadeCurve, FadeCurve) {
    match &clip.content {
        ClipContent::Audio {
            source_offset_frames: off,
            gain,
            fade_in_frames: fi,
            fade_out_frames: fo,
            fade_in_curve: fic,
            fade_out_curve: foc,
            ..
        } => (*off, *gain, *fi, *fo, *fic, *foc),
        other => panic!("预期音频片段，实际：{other:?}"),
    }
}

#[test]
fn m5_registry_bijection_total_100_and_strict_object_schemas() {
    assert_eq!(registry().len(), 100);
    let specs = [
        (
            c::CLIP_SPLIT,
            "clip.split",
            "aurtrack_clip_split",
            UndoPolicy::Snapshot,
            r#"["clip_id","split_tick","track_id"]"#,
        ),
        (
            c::MARKER_CREATE,
            "marker.create",
            "aurtrack_marker_create",
            UndoPolicy::Snapshot,
            r#"["name","tick"]"#,
        ),
        (
            c::MARKER_UPDATE,
            "marker.update",
            "aurtrack_marker_update",
            UndoPolicy::CoalesceByGesture,
            r#"["marker_id"]"#,
        ),
        (
            c::MARKER_DELETE,
            "marker.delete",
            "aurtrack_marker_delete",
            UndoPolicy::Snapshot,
            r#"["marker_id"]"#,
        ),
        (
            c::NOTE_QUANTIZE,
            "note.quantize",
            "aurtrack_note_quantize",
            UndoPolicy::Snapshot,
            r#"["clip_id","grid_ticks","track_id"]"#,
        ),
    ];

    for (cid, raw_id, mcp, undo, req) in specs {
        assert_eq!(cid, raw_id);
        let Some(spec) = find_command(raw_id) else {
            panic!("缺少命令：{raw_id}");
        };
        assert_eq!(
            (spec.mcp_name, spec.route, spec.undo),
            (mcp, CommandRoute::Document, undo)
        );
        assert_eq!(find_by_mcp_name(mcp).map(|x| x.id), Some(raw_id));
        let schema = ok(serde_json::to_value(spec.args_schema()));
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], j(req));
    }

    let Some(qs) = find_command(c::NOTE_QUANTIZE) else {
        panic!("缺少 note.quantize");
    };
    let props = &ok(serde_json::to_value(qs.args_schema()))["properties"];
    assert_eq!(props["grid_ticks"]["minimum"], 1.0);
    assert_eq!(props["strength"]["maximum"], 1.0);
    assert_eq!(props["swing"]["maximum"], 0.75);
    assert_eq!(props["humanize_tick"]["maximum"], 120.0);
    assert_eq!(props["humanize_velocity"]["maximum"], 0.5);

    reject::<ClipSplitArgs>(r#"{"track_id":"t","clip_id":"c","split_tick":1,"x":1}"#);
    reject::<MarkerCreateArgs>(r#"{"name":"A","tick":0,"x":1}"#);
    reject::<MarkerUpdateArgs>(r#"{"marker_id":"m","x":1}"#);
    reject::<MarkerDeleteArgs>(r#"{"marker_id":"m","x":1}"#);
    reject::<NoteQuantizeArgs>(r#"{"track_id":"t","clip_id":"c","grid_ticks":480,"x":1}"#);
}

#[test]
fn clip_split_audio_advances_offset_clamps_fades_guards_frozen_and_undoes() {
    let mut p = Project::new("音频拆分测试");
    let aid = add_asset(&mut p, "ast-a", 120_000);
    let faid = add_asset(&mut p, "ast-f", 96_000);
    let content = ClipContent::audio(aid)
        .with_source_offset_frames(1_000)
        .with_gain(Gain::new(0.75));
    let clip = Clip::new(
        ok(ClipId::new("clp-a")),
        "人声",
        Tick(960),
        Tick(1_920),
        content,
    )
    .with_fades(
        30_000,
        30_000,
        FadeCurve::EqualPower,
        FadeCurve::Logarithmic,
    );
    let t_a = Track::new(ok(TrackId::new("trk-a")), "人声", TrackKind::Audio).with_clip(clip);
    let f_clip = Clip::new_midi(
        ok(ClipId::new("clp-f")),
        "冻",
        Tick::ZERO,
        Tick(1_920),
        vec![],
    );
    let frz = TrackFreezeState::new(faid, 96_000, SampleRate::DEFAULT, 4_800);
    let t_f = Track::new(ok(TrackId::new("trk-f")), "冻", TrackKind::Midi)
        .with_clip(f_clip)
        .with_freeze(frz);
    p.tracks.extend([t_a, t_f]);
    let mut s = DocumentSession::with_project(p);

    let f_req = r#"{"track_id":"trk-f","clip_id":"clp-f","split_tick":960}"#;
    let d_req =
        r#"{"track_id":"trk-a","clip_id":"clp-a","split_tick":1920,"right_clip_id":"clp-f"}"#;
    fail_code(&mut s, c::CLIP_SPLIT, f_req, "validation_failed");
    fail_code(&mut s, c::CLIP_SPLIT, d_req, "validation_failed");

    // 120 BPM / 48 kHz 下 960 ticks = 24_000 frames。
    let req = r#"{"track_id":"trk-a","clip_id":"clp-a","split_tick":1920,"right_clip_id":"clp-r"}"#;
    let resp = exec(&mut s, c::CLIP_SPLIT, req);
    assert_eq!(resp.data["left_clip_id"], "clp-a");
    assert_eq!(resp.data["right_clip_id"], "clp-r");
    assert_eq!(resp.data["left_duration"], 960);
    assert_eq!(resp.data["right_duration"], 960);

    let tid = ok(TrackId::new("trk-a"));
    let clips = &ok(s.project().and_then(|x| x.find_track(&tid)).ok_or("miss")).clips;
    assert_eq!(clips.len(), 2);
    assert_eq!((clips[0].start, clips[0].duration), (Tick(960), Tick(960)));
    assert_eq!((clips[1].start, clips[1].duration), (Tick(1920), Tick(960)));
    assert_eq!(clips[1].name, "人声");

    let g = Gain::new(0.75);
    assert_eq!(
        audio_props(&clips[0]),
        (
            1_000,
            g,
            24_000,
            0,
            FadeCurve::EqualPower,
            FadeCurve::Logarithmic
        )
    );
    assert_eq!(
        audio_props(&clips[1]),
        (
            25_000,
            g,
            0,
            24_000,
            FadeCurve::EqualPower,
            FadeCurve::Logarithmic
        )
    );

    let count = |ses: &DocumentSession| {
        ses.project()
            .and_then(|x| x.find_track(&tid))
            .map(|t| t.clips.len())
    };
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(count(&s), Some(1));
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(count(&s), Some(2));
}

#[test]
fn clip_split_midi_handles_before_crossing_after_notes_and_invalid_ticks() {
    let mut s = DocumentSession::with_project(Project::new("MIDI 拆分测试"));
    let _ = exec(
        &mut s,
        c::TRACK_CREATE,
        r#"{"id":"trk-m","name":"钢琴","kind":"midi"}"#,
    );
    let c_args = r#"{"id":"clp-m","track_id":"trk-m","name":"句","start":480,"duration":1920}"#;
    let _ = exec(&mut s, c::CLIP_CREATE, c_args);
    let n_args = r#"{"track_id":"trk-m","clip_id":"clp-m","notes":[
        {"id":"nte-b","pitch":60,"start":0,"duration":480,"velocity":0.7},
        {"id":"nte-c","pitch":64,"start":480,"duration":960,"velocity":0.65},
        {"id":"nte-a","pitch":67,"start":1200,"duration":240,"velocity":0.9}
    ]}"#;
    let _ = exec(&mut s, c::NOTE_ADD, n_args);

    for bad in [0, 480, 2400, 3000] {
        let raw = format!(r#"{{"track_id":"trk-m","clip_id":"clp-m","split_tick":{bad}}}"#);
        fail_code(&mut s, c::CLIP_SPLIT, &raw, "validation_failed");
    }

    let req = r#"{"track_id":"trk-m","clip_id":"clp-m","split_tick":1440}"#;
    let resp = exec(&mut s, c::CLIP_SPLIT, req);
    let Some(rid) = resp.data["right_clip_id"].as_str() else {
        panic!("缺少 right_clip_id");
    };
    assert_eq!(resp.data["left_duration"], 960);
    assert_eq!(resp.data["right_duration"], 960);

    let (left, right) = (notes_of(&s, "trk-m", "clp-m"), notes_of(&s, "trk-m", rid));
    assert_eq!(left.len(), 2);
    assert_eq!(
        (left[0].id.as_str(), left[0].start, left[0].duration),
        ("nte-b", Tick(0), Tick(480))
    );
    assert_eq!(
        (left[1].id.as_str(), left[1].start, left[1].duration),
        ("nte-c", Tick(480), Tick(480))
    );
    assert_eq!(right.len(), 2);
    assert_ne!(right[0].id.as_str(), "nte-c");
    assert_eq!(
        (right[0].pitch.as_u8(), right[0].start, right[0].duration),
        (64, Tick(0), Tick(480))
    );
    assert!((right[0].velocity.as_f32() - 0.65).abs() < 1e-6);
    assert_ne!(right[1].id.as_str(), "nte-a");
    assert_eq!(
        (right[1].pitch.as_u8(), right[1].start, right[1].duration),
        (67, Tick(240), Tick(240))
    );
    assert!((right[1].velocity.as_f32() - 0.9).abs() < 1e-6);

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(notes_of(&s, "trk-m", "clp-m").len(), 3);
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(notes_of(&s, "trk-m", rid).len(), 2);
}

#[test]
fn markers_crud_gesture_coalescing_sorting_query_and_summary() {
    let mut s = DocumentSession::with_project(Project::new("段落标记测试"));
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["marker_count"],
        0
    );

    for raw in [
        r#"{"id":"mrk-chorus","name":"Chorus","tick":7680,"color":"teal"}"#,
        r#"{"id":"mrk-intro","name":"Intro","tick":0}"#,
        r#"{"id":"mrk-verse","name":"Verse","tick":3840,"color":"amber"}"#,
    ] {
        let _ = exec(&mut s, c::MARKER_CREATE, raw);
    }

    for bad in [
        r#"{"id":"mrk-intro","name":"Dup","tick":960}"#,
        r#"{"name":"   ","tick":960}"#,
        r#"{"name":"Neg","tick":-1}"#,
        r##"{"name":"Hex","tick":0,"color":"#ff0000"}"##,
    ] {
        fail_code(&mut s, c::MARKER_CREATE, bad, "validation_failed");
    }
    let conflict = r#"{"marker_id":"mrk-verse","color":"rose","clear_color":true}"#;
    fail_code(&mut s, c::MARKER_UPDATE, conflict, "invalid_args");

    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["marker_count"],
        3
    );
    let page = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/markers","offset":1,"limit":1}"#,
    );
    assert_eq!(page.data["total"], 3);
    assert_eq!(page.data["items"][0]["id"], "mrk-verse");
    let one = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/markers/mrk-chorus"}"#,
    );
    assert_eq!(one.data["marker"]["color"], "teal");
    fail_code(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/markers/mrk-x"}"#,
        "not_found",
    );

    // 连续手势拖动 mrk-verse 跨越 Chorus 并清除颜色，验证单步撤销恢复。
    let depth = s.history_status().undo_depth;
    let mut tok = None;
    for tick in [5760_i64, 8000, 9600] {
        let raw = format!(r#"{{"marker_id":"mrk-verse","tick":{tick},"clear_color":true}}"#);
        let req = CommandRequest::new(c::MARKER_UPDATE, j(&raw)).with_gesture_id("drag-mrk");
        let resp = ok(s.execute(req));
        match &tok {
            None => tok = resp.undo_token.clone(),
            Some(prev) => assert_eq!(resp.undo_token.as_ref(), Some(prev)),
        }
    }
    assert_eq!(s.history_status().undo_depth, depth + 1);
    let dragged = exec(&mut s, c::PROJECT_QUERY, r#"{"path":"/markers"}"#);
    assert_eq!(dragged.data["items"][1]["id"], "mrk-chorus");
    assert_eq!(dragged.data["items"][2]["id"], "mrk-verse");
    assert!(dragged.data["items"][2].get("color").is_none());

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    let vid = ok(MarkerId::new("mrk-verse"));
    let restored = s.project().and_then(|p| p.find_marker(&vid));
    assert_eq!(restored.map(|m| m.tick), Some(Tick(3840)));
    assert_eq!(restored.and_then(|m| m.color.as_deref()), Some("amber"));

    let del = exec(&mut s, c::MARKER_DELETE, r#"{"marker_id":"mrk-verse"}"#);
    assert_eq!(del.data["deleted"], true);
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["marker_count"],
        2
    );
    fail_code(
        &mut s,
        c::MARKER_DELETE,
        r#"{"marker_id":"mrk-verse"}"#,
        "not_found",
    );
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["marker_count"],
        3
    );
}

fn quantize_fixture() -> DocumentSession {
    let mut p = Project::new("量化测试");
    let aid = add_asset(&mut p, "ast-q", 96_000);
    let faid = add_asset(&mut p, "ast-qf", 96_000);
    let mk = |id, pitch, st, dur| {
        Note::new(
            ok(NoteId::new(id)),
            ok(MidiPitch::new(pitch)),
            Tick(st),
            Tick(dur),
        )
    };
    let notes = vec![
        mk("nte-1", 60, 100, 300),
        mk("nte-2", 62, 460, 420),
        mk("nte-3", 64, 980, 410),
    ];
    let mc = Clip::new_midi(
        ok(ClipId::new("clp-q")),
        "节奏",
        Tick::ZERO,
        Tick(1_920),
        notes,
    );
    let ac = Clip::new_audio(ok(ClipId::new("clp-a")), "音", Tick::ZERO, Tick(1_920), aid);
    let fc = Clip::new_midi(
        ok(ClipId::new("clp-f")),
        "冻",
        Tick::ZERO,
        Tick(960),
        vec![],
    );
    let frz = TrackFreezeState::new(faid, 96_000, SampleRate::DEFAULT, 4_800);
    p.tracks.extend([
        Track::new(ok(TrackId::new("trk-q")), "钢", TrackKind::Midi).with_clip(mc),
        Track::new(ok(TrackId::new("trk-a")), "音", TrackKind::Audio).with_clip(ac),
        Track::new(ok(TrackId::new("trk-f")), "冻", TrackKind::Midi)
            .with_clip(fc)
            .with_freeze(frz),
    ]);
    DocumentSession::with_project(p)
}

#[test]
fn note_quantize_grid_strength_swing_end_subset_and_guards() {
    let mut s = quantize_fixture();
    let orig = notes_of(&s, "trk-q", "clp-q");
    let starts = |ses: &DocumentSession| -> Vec<i64> {
        notes_of(ses, "trk-q", "clp-q")
            .iter()
            .map(|n| n.start.as_i64())
            .collect()
    };

    // 1. 满强度网格对齐（空 note_ids 等价全量）+ 1 步撤销。
    let r1 = r#"{"track_id":"trk-q","clip_id":"clp-q","note_ids":[],"grid_ticks":480}"#;
    assert_eq!(
        exec(&mut s, c::NOTE_QUANTIZE, r1).data["quantized_count"],
        3
    );
    assert_eq!(starts(&s), vec![0, 480, 960]);
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(notes_of(&s, "trk-q", "clp-q"), orig);

    // 2. 部分强度 strength = 0.5：100 -> 50，460 -> 470，980 -> 970。
    let r2 = r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":480,"strength":0.5}"#;
    let _ = exec(&mut s, c::NOTE_QUANTIZE, r2);
    assert_eq!(starts(&s), vec![50, 470, 970]);
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");

    // 3. swing = 0.5 + quantize_end = true。
    let r3 = r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":480,"swing":0.5,"quantize_end":true}"#;
    let _ = exec(&mut s, c::NOTE_QUANTIZE, r3);
    let spans: Vec<(i64, i64)> = notes_of(&s, "trk-q", "clp-q")
        .iter()
        .map(|n| (n.start.as_i64(), n.duration.as_i64()))
        .collect();
    assert_eq!(spans, vec![(0, 600), (600, 360), (960, 600)]);
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");

    // 4. 子集 note_ids 与缺失音符报错。
    let r4 = r#"{"track_id":"trk-q","clip_id":"clp-q","note_ids":["nte-2"],"grid_ticks":480}"#;
    assert_eq!(
        exec(&mut s, c::NOTE_QUANTIZE, r4).data["quantized_count"],
        1
    );
    assert_eq!(starts(&s), vec![100, 480, 980]);
    let miss = r#"{"track_id":"trk-q","clip_id":"clp-q","note_ids":["nte-x"],"grid_ticks":480}"#;
    fail_code(&mut s, c::NOTE_QUANTIZE, miss, "not_found");

    // 5. 音频片段、冻结轨道与越界参数拒绝。
    for bad in [
        r#"{"track_id":"trk-a","clip_id":"clp-a","grid_ticks":480}"#,
        r#"{"track_id":"trk-f","clip_id":"clp-f","grid_ticks":480}"#,
        r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":0}"#,
        r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":480,"strength":1.2}"#,
        r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":480,"swing":0.8}"#,
        r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":480,"humanize_tick":121}"#,
        r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":480,"humanize_velocity":0.6}"#,
    ] {
        fail_code(&mut s, c::NOTE_QUANTIZE, bad, "validation_failed");
    }
}

#[test]
fn note_quantize_humanize_is_deterministic_and_bounded() {
    let (mut s1, mut s2) = (quantize_fixture(), quantize_fixture());
    let req = r#"{"track_id":"trk-q","clip_id":"clp-q","grid_ticks":480,"humanize_tick":30,"humanize_velocity":0.2}"#;
    let _ = exec(&mut s1, c::NOTE_QUANTIZE, req);
    let _ = exec(&mut s2, c::NOTE_QUANTIZE, req);

    let (n1, n2) = (
        notes_of(&s1, "trk-q", "clp-q"),
        notes_of(&s2, "trk-q", "clp-q"),
    );
    assert_eq!(n1, n2);

    let mut vel_changed = false;
    for (note, grid) in n1.iter().zip([0_i64, 480, 960]) {
        assert!((note.start.as_i64() - grid).abs() <= 30);
        let v = note.velocity.as_f32();
        assert!((0.01..=1.0).contains(&v) && (v - 0.8).abs() <= 0.2 + 1e-5);
        vel_changed |= (v - 0.8).abs() > 1e-4;
    }
    assert!(vel_changed);
}
