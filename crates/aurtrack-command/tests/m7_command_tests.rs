use std::collections::BTreeSet;
use std::fmt::Debug;

use aurtrack_command::args::ClipUpdateArgs;
use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, CommandRoute, DeviceSetSidechainArgs,
    DocumentSession, TempoCreateArgs, TempoDeleteArgs, TempoUpdateArgs, TimeSigSetArgs, UndoPolicy,
    cmd_ids as c, find_by_mcp_name, find_command, registry,
};
use aurtrack_core::{AssetId, BusId, ClipId, GroupId, NodeId, SampleRate, Tick, TrackId};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, FadeCurve, MASTER_BUS_ID, MediaAsset, Project, SidechainSource,
    Track, TrackFreezeState, TrackKind,
};
use aurtrack_graph::PRESET_FX_COMPRESSOR;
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

fn device_sidechain(s: &DocumentSession, device_id: &str) -> Option<SidechainSource> {
    let nid = ok(NodeId::new(device_id));
    let p = ok(s.project().ok_or("缺少工程"));
    let all = p
        .tracks
        .iter()
        .flat_map(|t| t.devices.iter())
        .chain(p.buses.iter().flat_map(|b| b.devices.iter()))
        .chain(p.master_devices.iter());
    ok(all.into_iter().find(|d| *d.id() == nid).ok_or("缺少设备"))
        .sidechain_source()
        .cloned()
}

fn audio_warp_tuple(clip: &Clip) -> (u64, u64, u64, bool, f64, f64, bool) {
    match &clip.content {
        ClipContent::Audio {
            source_offset_frames: off,
            fade_in_frames: fi,
            fade_out_frames: fo,
            reversed: rev,
            playback_rate: rate,
            pitch_semitones: pitch,
            preserve_pitch: keep,
            ..
        } => (*off, *fi, *fo, *rev, *rate, *pitch, *keep),
        other => panic!("预期音频片段，实际：{other:?}"),
    }
}

#[test]
fn m7_registry_100_unique_ids_mcp_bijection_and_strict_schemas() {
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

    let m7_specs = [
        (
            c::DEVICE_SET_SIDECHAIN,
            "device.set_sidechain",
            "aurtrack_device_set_sidechain",
            UndoPolicy::Snapshot,
            r#"["device_id"]"#,
        ),
        (
            c::TEMPO_CREATE,
            "tempo.create",
            "aurtrack_tempo_create",
            UndoPolicy::Snapshot,
            r#"["bpm","tick"]"#,
        ),
        (
            c::TEMPO_UPDATE,
            "tempo.update",
            "aurtrack_tempo_update",
            UndoPolicy::CoalesceByGesture,
            r#"["event_id"]"#,
        ),
        (
            c::TEMPO_DELETE,
            "tempo.delete",
            "aurtrack_tempo_delete",
            UndoPolicy::Snapshot,
            r#"["event_id"]"#,
        ),
        (
            c::TIMESIG_SET,
            "timesig.set",
            "aurtrack_timesig_set",
            UndoPolicy::Snapshot,
            r#"["tick"]"#,
        ),
    ];
    for (cid, raw_id, mcp, undo, req) in m7_specs {
        assert_eq!(cid, raw_id);
        let spec = ok(find_command(raw_id).ok_or(raw_id));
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

    let clip_spec = ok(find_command(c::CLIP_UPDATE).ok_or("clip.update"));
    let props = &ok(serde_json::to_value(clip_spec.args_schema()))["properties"];
    for k in [
        "reversed",
        "playback_rate",
        "pitch_semitones",
        "preserve_pitch",
    ] {
        assert!(props.get(k).is_some(), "缺少 ClipUpdateArgs.{k}");
    }
    reject::<ClipUpdateArgs>(r#"{"track_id":"t","clip_id":"c","extra":1}"#);
    reject::<DeviceSetSidechainArgs>(r#"{"device_id":"d","extra":1}"#);
    reject::<TempoCreateArgs>(r#"{"tick":0,"bpm":120,"extra":1}"#);
    reject::<TempoUpdateArgs>(r#"{"event_id":"e","extra":1}"#);
    reject::<TempoDeleteArgs>(r#"{"event_id":"e","extra":1}"#);
    reject::<TimeSigSetArgs>(r#"{"tick":0,"extra":1}"#);
}

#[test]
fn clip_update_and_split_preserve_warp_fields_and_use_tempo_map() {
    let mut p = Project::new("M7 片段变速移调与拆分");
    let aid = add_asset(&mut p, "ast-w", 240_000);
    let clip_a = Clip::new(
        ok(ClipId::new("clp-a")),
        "主音",
        Tick(960),
        Tick(1_920),
        ClipContent::audio(aid).with_source_offset_frames(1_000),
    )
    .with_fades(30_000, 30_000, FadeCurve::EqualPower, FadeCurve::Linear);
    let clip_m = Clip::new_midi(
        ok(ClipId::new("clp-m")),
        "M",
        Tick::ZERO,
        Tick(1_920),
        vec![],
    );
    p.tracks.extend([
        Track::new(ok(TrackId::new("trk-a")), "音频", TrackKind::Audio).with_clip(clip_a),
        Track::new(ok(TrackId::new("trk-m")), "MIDI", TrackKind::Midi).with_clip(clip_m),
    ]);
    let mut s = DocumentSession::with_project(p);

    for extra in [
        r#""reversed":true"#,
        r#""playback_rate":1.5"#,
        r#""pitch_semitones":3.0"#,
        r#""preserve_pitch":true"#,
    ] {
        let body = format!(r#"{{"track_id":"trk-m","clip_id":"clp-m",{extra}}}"#);
        fail(&mut s, c::CLIP_UPDATE, &body, "invalid_args");
    }
    for bad in [
        r#"{"track_id":"trk-a","clip_id":"clp-a","playback_rate":0.2}"#,
        r#"{"track_id":"trk-a","clip_id":"clp-a","playback_rate":4.5}"#,
        r#"{"track_id":"trk-a","clip_id":"clp-a","pitch_semitones":-25.0}"#,
        r#"{"track_id":"trk-a","clip_id":"clp-a","pitch_semitones":24.1}"#,
    ] {
        fail(&mut s, c::CLIP_UPDATE, bad, "validation_failed");
    }

    // 在 tick 1920 处切换为 240 BPM：960..1920 为 24_000 帧，1920..2880 为 12_000 帧。
    let _ = exec(
        &mut s,
        c::TEMPO_CREATE,
        r#"{"id":"tmp-fast","tick":1920,"bpm":240.0}"#,
    );
    let _ = exec(
        &mut s,
        c::CLIP_UPDATE,
        r#"{"track_id":"trk-a","clip_id":"clp-a","reversed":false,"playback_rate":2.0,"pitch_semitones":3.5,"preserve_pitch":true}"#,
    );
    let q = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/tracks/trk-a/clips/clp-a"}"#,
    );
    assert_eq!(q.data["clip"]["playback_rate"], 2.0);
    assert_eq!(q.data["clip"]["pitch_semitones"], 3.5);
    assert_eq!(q.data["clip"]["preserve_pitch"], true);

    let _ = exec(
        &mut s,
        c::CLIP_SPLIT,
        r#"{"track_id":"trk-a","clip_id":"clp-a","split_tick":1920,"right_clip_id":"clp-r"}"#,
    );
    let tid = ok(TrackId::new("trk-a"));
    let clips = &ok(s.project().and_then(|x| x.find_track(&tid)).ok_or("miss")).clips;
    assert_eq!(clips.len(), 2);
    assert_eq!(
        audio_warp_tuple(&clips[0]),
        (1_000, 24_000, 0, false, 2.0, 3.5, true)
    );
    assert_eq!(
        audio_warp_tuple(&clips[1]),
        (49_000, 0, 12_000, false, 2.0, 3.5, true)
    );

    // 撤销拆分，切换为反向 1.5x 并再次在 1920 处拆分。
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    let _ = exec(
        &mut s,
        c::CLIP_UPDATE,
        r#"{"track_id":"trk-a","clip_id":"clp-a","source_offset_frames":2000,"reversed":true,"playback_rate":1.5,"pitch_semitones":-5.0,"preserve_pitch":true}"#,
    );
    let _ = exec(
        &mut s,
        c::CLIP_SPLIT,
        r#"{"track_id":"trk-a","clip_id":"clp-a","split_tick":1920,"right_clip_id":"clp-r2"}"#,
    );
    let rev = &ok(s.project().and_then(|x| x.find_track(&tid)).ok_or("miss")).clips;
    assert_eq!(
        audio_warp_tuple(&rev[0]),
        (20_000, 24_000, 0, true, 1.5, -5.0, true)
    );
    assert_eq!(
        audio_warp_tuple(&rev[1]),
        (2_000, 0, 12_000, true, 1.5, -5.0, true)
    );

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(
        s.project()
            .and_then(|x| x.find_track(&tid))
            .map(|t| t.clips.len()),
        Some(1)
    );
    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_eq!(
        s.project()
            .and_then(|x| x.find_track(&tid))
            .map(|t| t.clips.len()),
        Some(2)
    );
}

fn sidechain_fixture() -> DocumentSession {
    let mut p = Project::new("M7 侧链测试");
    let faid = add_asset(&mut p, "ast-frz", 96_000);
    let comp = DeviceSlot::node_group(
        ok(NodeId::new("nde-frz")),
        ok(GroupId::new(PRESET_FX_COMPRESSOR)),
    );
    let frz = TrackFreezeState::new(faid, 96_000, SampleRate::DEFAULT, 4_800);
    p.tracks.push(
        Track::new(ok(TrackId::new("trk-frz")), "冻", TrackKind::Midi)
            .with_device(comp)
            .with_freeze(frz),
    );
    let mut s = DocumentSession::with_project(p);
    for raw in [
        r#"{"id":"trk-kick","name":"底鼓","kind":"midi"}"#,
        r#"{"id":"trk-bass","name":"贝斯","kind":"midi"}"#,
        r#"{"id":"trk-pad","name":"铺底","kind":"midi"}"#,
    ] {
        let _ = exec(&mut s, c::TRACK_CREATE, raw);
    }
    for raw in [
        r#"{"id":"bus-drums","name":"鼓总线"}"#,
        r#"{"id":"bus-sub","name":"子混音"}"#,
    ] {
        let _ = exec(&mut s, c::BUS_CREATE, raw);
    }
    let _ = exec(
        &mut s,
        c::TRACK_UPDATE,
        r#"{"track_id":"trk-pad","output_bus":"bus-sub"}"#,
    );
    for raw in [
        format!(
            r#"{{"id":"nde-kick-comp","track_id":"trk-kick","group_id":"{PRESET_FX_COMPRESSOR}"}}"#
        ),
        format!(
            r#"{{"id":"nde-bass-comp","track_id":"trk-bass","group_id":"{PRESET_FX_COMPRESSOR}"}}"#
        ),
        format!(
            r#"{{"id":"nde-pad-comp","track_id":"trk-pad","group_id":"{PRESET_FX_COMPRESSOR}"}}"#
        ),
        format!(
            r#"{{"id":"nde-sub-comp","bus_id":"bus-sub","group_id":"{PRESET_FX_COMPRESSOR}"}}"#
        ),
        format!(
            r#"{{"id":"nde-master-comp","bus_id":"{MASTER_BUS_ID}","group_id":"{PRESET_FX_COMPRESSOR}"}}"#
        ),
    ] {
        let _ = exec(&mut s, c::DEVICE_ADD_GROUP, &raw);
    }
    let _ = exec(
        &mut s,
        c::DEVICE_ADD_CLAP,
        r#"{"id":"nde-bass-clap","track_id":"trk-bass","plugin_id":"org.ex.c","plugin_path":"/p/c.clap","name":"C"}"#,
    );
    let _ = exec(
        &mut s,
        c::DEVICE_ADD_CLAP,
        &format!(
            r#"{{"id":"nde-master-clap","bus_id":"{MASTER_BUS_ID}","plugin_id":"org.ex.l","plugin_path":"/p/l.clap","name":"L"}}"#
        ),
    );
    s
}

#[test]
fn device_set_sidechain_routing_cycles_rollback_and_cascade_cleanup() {
    let mut s = sidechain_fixture();
    let kick_pre = SidechainSource::track(ok(TrackId::new("trk-kick")), true);
    let kick_post = SidechainSource::track(ok(TrackId::new("trk-kick")), false);
    let drums_bus = SidechainSource::bus(ok(BusId::new("bus-drums")));

    let r1 = exec(
        &mut s,
        c::DEVICE_SET_SIDECHAIN,
        r#"{"device_id":"nde-bass-comp","source":{"type":"track","track_id":"trk-kick","pre_fader":true}}"#,
    );
    assert_eq!(
        (
            &r1.data["device_id"],
            &r1.data["sidechain_source"]["pre_fader"]
        ),
        (&j(r#""nde-bass-comp""#), &j("true"))
    );
    for raw in [
        r#"{"device_id":"nde-bass-clap","source":{"type":"bus","bus_id":"bus-drums"}}"#,
        r#"{"device_id":"nde-sub-comp","source":{"type":"track","track_id":"trk-kick"}}"#,
        r#"{"device_id":"nde-master-comp","source":{"type":"bus","bus_id":"bus-drums"}}"#,
        r#"{"device_id":"nde-master-clap","source":{"type":"track","track_id":"trk-kick"}}"#,
    ] {
        let _ = exec(&mut s, c::DEVICE_SET_SIDECHAIN, raw);
    }

    let cleared = exec(
        &mut s,
        c::DEVICE_SET_SIDECHAIN,
        r#"{"device_id":"nde-bass-comp","source":null}"#,
    );
    assert!(cleared.data["sidechain_source"].is_null());
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(
        device_sidechain(&s, "nde-bass-comp"),
        Some(kick_pre.clone())
    );

    let (rev0, hist0, snap0) = (s.revision(), s.history_status(), s.project().cloned());
    assert_eq!(hist0.redo_depth, 1);
    fail(
        &mut s,
        c::DEVICE_SET_SIDECHAIN,
        r#"{"device_id":"nde-missing","source":null}"#,
        "not_found",
    );
    for bad in [
        r#"{"device_id":"nde-frz","source":{"type":"track","track_id":"trk-kick"}}"#,
        r#"{"device_id":"nde-pad-comp","source":{"type":"track","track_id":"trk-nope"}}"#,
        r#"{"device_id":"nde-pad-comp","source":{"type":"bus","bus_id":"bus-nope"}}"#,
        &format!(
            r#"{{"device_id":"nde-pad-comp","source":{{"type":"bus","bus_id":"{MASTER_BUS_ID}"}}}}"#
        ),
        r#"{"device_id":"nde-bass-comp","source":{"type":"track","track_id":"trk-bass"}}"#,
        r#"{"device_id":"nde-sub-comp","source":{"type":"bus","bus_id":"bus-sub"}}"#,
        r#"{"device_id":"nde-kick-comp","source":{"type":"track","track_id":"trk-bass"}}"#,
        r#"{"device_id":"nde-pad-comp","source":{"type":"bus","bus_id":"bus-sub"}}"#,
    ] {
        fail(&mut s, c::DEVICE_SET_SIDECHAIN, bad, "validation_failed");
    }
    assert_eq!(
        (
            s.revision(),
            s.history_status().undo_depth,
            s.history_status().redo_depth
        ),
        (rev0, hist0.undo_depth, 1)
    );
    assert_eq!(s.project().cloned(), snap0);

    // 删除 trk-kick 与 bus-drums 级联清理所有跨轨道/总线/主总线的侧链引用，且撤销可还原。
    let _ = exec(&mut s, c::TRACK_DELETE, r#"{"track_id":"trk-kick"}"#);
    assert_eq!(device_sidechain(&s, "nde-bass-comp"), None);
    assert_eq!(device_sidechain(&s, "nde-sub-comp"), None);
    assert_eq!(device_sidechain(&s, "nde-master-clap"), None);
    assert_eq!(
        device_sidechain(&s, "nde-bass-clap"),
        Some(drums_bus.clone())
    );
    assert_eq!(
        device_sidechain(&s, "nde-master-comp"),
        Some(drums_bus.clone())
    );

    let _ = exec(&mut s, c::BUS_DELETE, r#"{"bus_id":"bus-drums"}"#);
    assert_eq!(device_sidechain(&s, "nde-bass-clap"), None);
    assert_eq!(device_sidechain(&s, "nde-master-comp"), None);

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(
        device_sidechain(&s, "nde-bass-clap"),
        Some(drums_bus.clone())
    );
    assert_eq!(device_sidechain(&s, "nde-master-comp"), Some(drums_bus));
    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(device_sidechain(&s, "nde-bass-comp"), Some(kick_pre));
    assert_eq!(
        device_sidechain(&s, "nde-sub-comp"),
        Some(kick_post.clone())
    );
    assert_eq!(device_sidechain(&s, "nde-master-clap"), Some(kick_post));
}
