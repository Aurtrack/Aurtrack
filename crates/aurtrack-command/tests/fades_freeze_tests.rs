use std::fmt::Debug;

use aurtrack_command::args::{MidiExportArgs, MidiImportArgs, TrackFreezeArgs, TrackUnfreezeArgs};
use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, CommandRoute, DocumentSession, UndoPolicy,
    cmd_ids as c, find_by_mcp_name, find_command,
};
use aurtrack_core::{
    AssetId, BusId, ClipId, GroupId, MidiPitch, NodeId, NoteId, SampleRate, Tick, TrackId,
};
use aurtrack_doc::{
    Bus, Clip, ClipContent, DeviceSlot, FadeCurve, MediaAsset, Note, Project, Track,
    TrackFreezeState, TrackKind,
};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SYNTH_BASIC};
use serde::de::DeserializeOwned;
use serde_json::Value;

fn ok_val<T, E: Debug>(res: Result<T, E>) -> T {
    match res {
        Ok(val) => val,
        Err(err) => panic!("预期成功，实际失败：{err:?}"),
    }
}

fn err_val<T: Debug, E>(res: Result<T, E>) -> E {
    match res {
        Ok(val) => panic!("预期失败，实际成功：{val:?}"),
        Err(err) => err,
    }
}

fn j(raw: &str) -> Value {
    ok_val(serde_json::from_str(raw))
}

fn exec(s: &mut DocumentSession, cmd: &str, raw: &str) -> CommandResponse {
    ok_val(s.execute(CommandRequest::new(cmd, j(raw))))
}

fn fail(s: &mut DocumentSession, cmd: &str, raw: &str) -> CommandError {
    err_val(s.execute(CommandRequest::new(cmd, j(raw))))
}

fn run_line(s: &mut DocumentSession, line: &str) -> Result<CommandResponse, CommandError> {
    let Some((cmd, raw)) = line.split_once(' ') else {
        panic!("命令测试行缺少空格分隔：{line}");
    };
    s.execute(CommandRequest::new(cmd, j(raw)))
}

fn parse<T: DeserializeOwned>(raw: &str) -> T {
    ok_val(serde_json::from_str(raw))
}

fn reject<T: DeserializeOwned + Debug>(raw: &str) {
    let _ = err_val(serde_json::from_str::<T>(raw));
}

fn assert_validation(error: CommandError, expected: &str) {
    assert_eq!(error.code(), "validation_failed");
    match error {
        CommandError::ValidationFailed(msg) => assert_eq!(msg, expected),
        other => panic!("预期 ValidationFailed({expected:?})，实际：{other:?}"),
    }
}

fn add_asset(project: &mut Project, id: &str) -> AssetId {
    let aid = ok_val(AssetId::new(id));
    let hash = "0123456789abcdef".repeat(4);
    let path = format!("media/{id}.wav");
    let asset = MediaAsset::new(aid.clone(), id, path, hash, SampleRate::DEFAULT, 96_000, 2);
    project.assets.insert(aid.clone(), asset);
    aid
}

fn read_fades(s: &DocumentSession) -> (u64, u64, FadeCurve, FadeCurve) {
    let (tid, cid) = (ok_val(TrackId::new("trk-a")), ok_val(ClipId::new("clp-a")));
    let clip = s
        .project()
        .and_then(|p| p.find_track(&tid))
        .and_then(|t| t.clips.iter().find(|x| x.id == cid));
    match clip.map(|x| &x.content) {
        Some(ClipContent::Audio {
            fade_in_frames: fi,
            fade_out_frames: fo,
            fade_in_curve: fic,
            fade_out_curve: foc,
            ..
        }) => (*fi, *fo, *fic, *foc),
        other => panic!("预期音频片段，实际：{other:?}"),
    }
}

fn frozen_session() -> (DocumentSession, TrackFreezeState) {
    let mut p = Project::new("冻结测试");
    let aid = add_asset(&mut p, "ast-f");
    p.buses.push(Bus::new(ok_val(BusId::new("bus-fx")), "FX"));
    let pitch = ok_val(MidiPitch::new(60));
    let note = Note::new(ok_val(NoteId::new("nte-1")), pitch, Tick::ZERO, Tick(480));
    let cid = ok_val(ClipId::new("clp-1"));
    let clip = Clip::new_midi(cid, "句", Tick::ZERO, Tick(1920), vec![note]);
    let g1 = ok_val(GroupId::new(PRESET_SYNTH_BASIC));
    let g2 = ok_val(GroupId::new(PRESET_FX_GAIN));
    let d1 = DeviceSlot::node_group(ok_val(NodeId::new("nde-1")), g1);
    let d2 = DeviceSlot::node_group(ok_val(NodeId::new("nde-2")), g2);
    let freeze = TrackFreezeState::new(aid, 96_000, SampleRate::DEFAULT, 9_600);
    let t_f = Track::new(ok_val(TrackId::new("trk-f")), "主奏", TrackKind::Midi)
        .with_clip(clip)
        .with_device(d1)
        .with_device(d2)
        .with_freeze(freeze.clone());
    let t_l = Track::new(ok_val(TrackId::new("trk-l")), "伴奏", TrackKind::Midi);
    p.tracks.extend([t_f, t_l]);
    (DocumentSession::with_project(p), freeze)
}

#[test]
fn clip_update_sets_audio_fades_and_rejects_midi_fades() {
    let mut p = Project::new("淡变测试");
    let _ = add_asset(&mut p, "ast-1");
    let mut s = DocumentSession::with_project(p);
    for line in [
        r#"track.create {"id":"trk-a","name":"音","kind":"audio"}"#,
        r#"clip.create {"id":"clp-a","track_id":"trk-a","name":"段","start":0,"duration":1920,"asset_id":"ast-1"}"#,
        r#"track.create {"id":"trk-m","name":"M","kind":"midi"}"#,
        r#"clip.create {"id":"clp-m","track_id":"trk-m","name":"段","start":0,"duration":960}"#,
    ] {
        let _ = ok_val(run_line(&mut s, line));
    }
    assert_eq!(read_fades(&s), (0, 0, FadeCurve::Linear, FadeCurve::Linear));

    let full = r#"{"track_id":"trk-a","clip_id":"clp-a","fade_in_frames":2400,"fade_out_frames":4800,"fade_in_curve":"equal_power","fade_out_curve":"logarithmic"}"#;
    let _ = exec(&mut s, c::CLIP_UPDATE, full);
    assert_eq!(
        read_fades(&s),
        (2400, 4800, FadeCurve::EqualPower, FadeCurve::Logarithmic)
    );

    let partial = r#"{"track_id":"trk-a","clip_id":"clp-a","fade_in_frames":512,"fade_in_curve":"exponential"}"#;
    let _ = exec(&mut s, c::CLIP_UPDATE, partial);
    assert_eq!(
        read_fades(&s),
        (512, 4800, FadeCurve::Exponential, FadeCurve::Logarithmic)
    );
    let q = exec(
        &mut s,
        c::PROJECT_QUERY,
        r#"{"path":"/tracks/trk-a/clips/clp-a"}"#,
    );
    assert_eq!(q.data["clip"]["fade_in_frames"], 512);
    assert_eq!(q.data["clip"]["fade_out_curve"], "logarithmic");

    for extra in [
        r#""fade_in_frames":100"#,
        r#""fade_out_frames":100"#,
        r#""fade_in_curve":"linear""#,
        r#""fade_out_curve":"equal_power""#,
        r#""gain":0.5,"fade_in_frames":64"#,
    ] {
        let raw = format!(r#"{{"track_id":"trk-m","clip_id":"clp-m",{extra}}}"#);
        let e = fail(&mut s, c::CLIP_UPDATE, &raw);
        assert_validation(e, "MIDI 片段不支持音频淡入淡出参数");
    }
}

#[test]
fn track_unfreeze_clears_state_retains_asset_and_undoes_cleanly() {
    let (mut s, expected) = frozen_session();
    let (tid, aid) = (ok_val(TrackId::new("trk-f")), ok_val(AssetId::new("ast-f")));
    let sum = exec(&mut s, c::PROJECT_SUMMARY, "{}");
    assert_eq!(sum.data["tracks"][0]["frozen"], true);
    assert_eq!(sum.data["tracks"][1]["frozen"], false);

    let nf = "轨道当前未处于冻结状态";
    assert_validation(
        fail(&mut s, c::TRACK_UNFREEZE, r#"{"track_id":"trk-l"}"#),
        nf,
    );
    let miss = fail(&mut s, c::TRACK_UNFREEZE, r#"{"track_id":"trk-x"}"#);
    assert_eq!(miss.code(), "not_found");

    let resp = exec(&mut s, c::TRACK_UNFREEZE, r#"{"track_id":"trk-f"}"#);
    assert!(resp.undo_token.is_some());
    let freeze_of = |ses: &DocumentSession| {
        ses.project()
            .and_then(|p| p.find_track(&tid))
            .and_then(|t| t.freeze.clone())
    };
    assert_eq!(freeze_of(&s), None);
    assert!(s.project().is_some_and(|p| p.assets.contains_key(&aid)));
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["tracks"][0]["frozen"],
        false
    );

    let _ = exec(&mut s, c::HISTORY_UNDO, "{}");
    assert_eq!(freeze_of(&s), Some(expected));
    assert_eq!(
        exec(&mut s, c::PROJECT_SUMMARY, "{}").data["tracks"][0]["frozen"],
        true
    );

    let _ = exec(&mut s, c::HISTORY_REDO, "{}");
    assert_validation(
        fail(&mut s, c::TRACK_UNFREEZE, r#"{"track_id":"trk-f"}"#),
        nf,
    );
}

#[test]
fn frozen_track_guard_blocks_edits_but_allows_mixer_unfreeze_and_delete() {
    let (mut s, _) = frozen_session();
    let msg = "轨道「主奏」已冻结，请先解冻后再编辑";
    let add_grp =
        format!(r#"device.add_group {{"track_id":"trk-f","group_id":"{PRESET_FX_GAIN}"}}"#);
    for line in [
        r#"clip.create {"track_id":"trk-f","name":"a","start":0,"duration":960}"#,
        r#"clip.delete {"track_id":"trk-f","clip_id":"clp-1"}"#,
        r#"clip.update {"track_id":"trk-f","clip_id":"clp-1","name":"b"}"#,
        r#"note.add {"track_id":"trk-f","clip_id":"clp-1","note":{"pitch":64,"start":0,"duration":240}}"#,
        r#"note.update {"track_id":"trk-f","clip_id":"clp-1","note_id":"nte-1","pitch":62}"#,
        r#"note.delete {"track_id":"trk-f","clip_id":"clp-1","note_id":"nte-1"}"#,
        &add_grp,
        r#"device.add_clap {"track_id":"trk-f","plugin_id":"x","plugin_path":"x.clap","name":"P"}"#,
        r#"device.remove {"device_id":"nde-1"}"#,
        r#"device.set_param {"device_id":"nde-1","param":"cutoff","value":1000.0}"#,
        r#"device.set_bypass {"device_id":"nde-1","bypassed":true}"#,
        r#"device.set_polyphony {"device_id":"nde-1","polyphony":8}"#,
        r#"device.rebind_group {"node_id":"nde-1","make_single_user":true}"#,
        r#"device.reorder {"target_id":"trk-f","node_id":"nde-2","new_index":0}"#,
    ] {
        assert_validation(err_val(run_line(&mut s, line)), msg);
    }

    let bus_grp =
        format!(r#"device.add_group {{"bus_id":"bus-fx","group_id":"{PRESET_FX_GAIN}"}}"#);
    for line in [
        r#"track.update {"track_id":"trk-f","gain":0.6,"pan":-0.2,"muted":true,"solo":true}"#,
        r#"track.send_set {"track_id":"trk-f","target_bus":"bus-fx","gain":0.5}"#,
        &bus_grp,
        r#"automation.lane_create {"target":{"type":"track_gain","track_id":"trk-f"}}"#,
        r#"track.unfreeze {"track_id":"trk-f"}"#,
        r#"device.set_bypass {"device_id":"nde-1","bypassed":true}"#,
        "history.undo {}",
        "history.undo {}",
        r#"track.delete {"track_id":"trk-f"}"#,
    ] {
        let _ = ok_val(run_line(&mut s, line));
    }
}

#[test]
fn midi_and_freeze_commands_have_bijection_and_strict_object_schemas() {
    let mut s = DocumentSession::with_project(Project::new("注册表测试"));
    let specs = [
        (
            c::MIDI_IMPORT,
            "midi.import",
            "aurtrack_midi_import",
            true,
            "path",
        ),
        (
            c::MIDI_EXPORT,
            "midi.export",
            "aurtrack_midi_export",
            true,
            "output_path",
        ),
        (
            c::TRACK_FREEZE,
            "track.freeze",
            "aurtrack_track_freeze",
            true,
            "track_id",
        ),
        (
            c::TRACK_UNFREEZE,
            "track.unfreeze",
            "aurtrack_track_unfreeze",
            false,
            "track_id",
        ),
    ];
    for (cid, raw, mcp, is_rt, req) in specs {
        assert_eq!(cid, raw);
        let Some(spec) = find_command(raw) else {
            panic!("缺少命令：{raw}");
        };
        let (route, undo) = if is_rt {
            (CommandRoute::Runtime, UndoPolicy::None)
        } else {
            (CommandRoute::Document, UndoPolicy::Snapshot)
        };
        assert_eq!((spec.mcp_name, spec.route, spec.undo), (mcp, route, undo));
        assert_eq!(find_by_mcp_name(mcp).map(|x| x.id), Some(raw));
        let schema = ok_val(serde_json::to_value(spec.args_schema()));
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], j(&format!(r#"["{req}"]"#)));
        if is_rt {
            assert_eq!(fail(&mut s, raw, "{}").code(), "validation_failed");
        }
    }
    let Some(fs) = find_command(c::TRACK_FREEZE) else {
        panic!("缺少 track.freeze");
    };
    let tail = &ok_val(serde_json::to_value(fs.args_schema()))["properties"]["tail_seconds"];
    assert_eq!(tail["minimum"], 0.0);
    assert_eq!(tail["maximum"], 30.0);

    let imp: MidiImportArgs = parse(r#"{"path":"a.mid"}"#);
    let exp: MidiExportArgs = parse(r#"{"output_path":"b.mid"}"#);
    let frz: TrackFreezeArgs = parse(r#"{"track_id":"t"}"#);
    let unf: TrackUnfreezeArgs = parse(r#"{"track_id":"t"}"#);
    assert!(imp.apply_tempo && imp.target_track_id.is_none() && imp.start_tick.is_none());
    assert!(exp.track_id.is_none() && frz.tail_seconds.is_none() && unf.track_id.as_str() == "t");
    reject::<MidiImportArgs>(r#"{"path":"a","x":1}"#);
    reject::<MidiExportArgs>(r#"{"output_path":"a","x":1}"#);
    reject::<TrackFreezeArgs>(r#"{"track_id":"t","x":1}"#);
    reject::<TrackUnfreezeArgs>(r#"{"track_id":"t","x":1}"#);
}
