use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids as id};
use aurtrack_core::{
    AssetId, DEFAULT_BLOCK_SIZE, GroupId, SampleRate, StereoBlock, Tempo, Tick, TimeSignature,
    TrackId,
};
use aurtrack_doc::{ClipContent, DeviceSlot, Project, resolve_media_path};
use aurtrack_graph::PRESET_PIANO_TRANSPARENT;
use aurtrack_media::{decode_file, export_midi_bytes};
use serde_json::{Value, json as j};

use crate::recording_tests::{must_ok as ok, must_some as some};
use crate::{RuntimeConfig, RuntimeError, RuntimeEvent, RuntimeSession};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn pstr(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn proj(s: &RuntimeSession) -> &Project {
    some(s.project(), "工程应存在")
}
fn frozen(s: &RuntimeSession, tid: &TrackId) -> bool {
    some(proj(s).find_track(tid), "轨道应存在").is_frozen()
}
fn exec(s: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    ok(s.execute(CommandRequest::new(cmd, args)), cmd)
}
fn dry(s: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    ok(
        s.execute(CommandRequest::new(cmd, args).with_dry_run(true)),
        cmd,
    )
}
fn err_val(s: &mut RuntimeSession, cmd: &str, args: Value) {
    let r = s.execute(CommandRequest::new(cmd, args));
    assert!(
        matches!(r, Err(CommandError::ValidationFailed(_))),
        "{cmd}: {r:?}"
    );
}
fn err_arg(s: &mut RuntimeSession, cmd: &str, args: Value) {
    let r = s.execute(CommandRequest::new(cmd, args));
    assert!(
        matches!(r, Err(CommandError::InvalidArgs(_))),
        "{cmd}: {r:?}"
    );
}
fn arr_len(v: &Value) -> usize {
    some(v.as_array(), "array").len()
}
fn frz(tid: &str, tail: f64) -> Value {
    j!({"track_id": tid, "tail_seconds": tail})
}
fn resp_aid(r: &CommandResponse) -> AssetId {
    ok(
        AssetId::new(some(r.data["asset_id"].as_str(), "aid")),
        "aid",
    )
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!("at-m32-{tag}-{}-{ns}-{seq}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        ok(fs::create_dir_all(&dir), "mkdir");
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn new_session(args: Value) -> RuntimeSession {
    let mut s = ok(RuntimeSession::new(RuntimeConfig::headless()), "session");
    exec(&mut s, id::PROJECT_CREATE, args);
    s
}
fn add_trk(s: &mut RuntimeSession, tid: &str, name: &str, kind: &str) {
    exec(
        s,
        id::TRACK_CREATE,
        j!({"id": tid, "name": name, "kind": kind}),
    );
}
fn note(p: u8, st: i64, dur: i64, vel: f32) -> Value {
    j!({"pitch": p, "start": st, "duration": dur, "velocity": vel})
}
fn add_clip(s: &mut RuntimeSession, tid: &str, cid: &str, st: i64, dur: i64, ns: &[Value]) {
    let c = j!({"id": cid, "track_id": tid, "name": cid, "start": st, "duration": dur});
    exec(s, id::CLIP_CREATE, c);
    exec(
        s,
        id::NOTE_ADD,
        j!({"track_id": tid, "clip_id": cid, "notes": ns}),
    );
}
fn add_piano(s: &mut RuntimeSession, tid: &str, dur: i64) -> TrackId {
    add_trk(s, tid, "Piano", "midi");
    let dev = j!({"id": format!("d-{tid}"), "track_id": tid, "group_id": PRESET_PIANO_TRANSPARENT});
    exec(s, id::DEVICE_ADD_GROUP, dev);
    let ns = [note(60, 0, 960, 0.9), note(64, 0, 960, 0.85)];
    add_clip(s, tid, &format!("c-{tid}"), 0, dur, &ns);
    ok(TrackId::new(tid), "tid")
}

fn peak_abs(s: &mut RuntimeSession, blocks: usize) -> f32 {
    exec(s, id::TRANSPORT_PLAY, j!({"from_tick": 0}));
    let mut blk = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut peak = 0.0_f32;
    for _ in 0..blocks {
        ok(s.process_headless_block(blk.as_slice_mut()), "render");
        for &v in blk.left().iter().chain(blk.right()) {
            peak = peak.max(v.abs());
        }
    }
    exec(s, id::TRANSPORT_STOP, j!({"rewind": true}));
    peak
}

fn check_f32_wav(b: &[u8]) {
    assert!(b.len() >= 58 && &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE");
    assert_eq!(u16::from_le_bytes([b[20], b[21]]), 3);
    assert_eq!(u16::from_le_bytes([b[34], b[35]]), 32);
}

fn build_midi_src() -> RuntimeSession {
    let cfg = j!({"name": "Src", "tempo": 132.0, "time_signature": {"numerator": 3, "denominator": 4}, "length_bars": 8});
    let mut s = new_session(cfg);
    add_trk(&mut s, "t-lead", "Lead", "midi");
    add_trk(&mut s, "t-bass", "Bass", "midi");
    add_trk(&mut s, "t-empty", "Empty", "midi");
    add_trk(&mut s, "t-aud", "Aud", "audio");
    // 含跨片段尾音（截断至 480）与越界音符（忽略）。
    let n1 = [
        note(60, 0, 480, 0.8),
        note(64, 480, 1200, 0.9),
        note(67, 960, 480, 0.7),
    ];
    add_clip(&mut s, "t-lead", "c1", 960, 960, &n1);
    // 3/4 拍每小节 2880 ticks，16000 超过默认 4 小节以验证扩充 length_bars。
    let n2 = [note(72, 0, 1600, 0.75)];
    add_clip(&mut s, "t-lead", "c2", 14_400, 1920, &n2);
    let n3 = [note(48, 0, 960, 0.85)];
    add_clip(&mut s, "t-bass", "c3", 0, 960, &n3);
    s
}

#[test]
fn midi_export_import_round_trip_and_single_undo() {
    let tmp = TempDir::new("midi-rt");
    let mp = pstr(&tmp.0.join("nested").join("song.mid"));
    let mut src = build_midi_src();
    err_val(
        &mut src,
        id::MIDI_EXPORT,
        j!({"output_path": mp, "track_id": "t-aud"}),
    );
    err_val(
        &mut src,
        id::MIDI_EXPORT,
        j!({"output_path": mp, "track_id": "t-empty"}),
    );

    let exp = exec(&mut src, id::MIDI_EXPORT, j!({"output_path": mp}));
    assert_eq!(exp.data["track_count"], 2);
    assert_eq!(exp.data["total_notes"], 4);
    assert!(some(exp.data["bytes_written"].as_u64(), "bytes") > 0);
    exec(&mut src, id::MIDI_EXPORT, j!({"output_path": mp}));

    let mut dst = new_session(j!({"name": "Dst", "length_bars": 4}));
    let (tx, rx) = mpsc::channel();
    dst.subscribe_events(tx);
    let imp = exec(&mut dst, id::MIDI_IMPORT, j!({"path": mp}));
    assert_eq!(arr_len(&imp.data["imported_tracks"]), 2);
    assert_eq!(arr_len(&imp.data["created_clip_ids"]), 2);
    assert_eq!(imp.data["total_notes"], 4);
    assert_eq!(imp.data["applied_tempo"], true);
    assert!(imp.undo_token.is_some());
    let evt = ok(rx.try_recv(), "evt");
    assert!(
        matches!(evt, RuntimeEvent::ProjectChanged { ref reason, .. } if reason == id::MIDI_IMPORT)
    );

    let p = proj(&dst);
    assert!((p.tempo.as_f64() - 132.0).abs() < 0.05);
    assert_eq!(p.time_signature, ok(TimeSignature::new(3, 4), "3/4"));
    assert_eq!(p.length_bars, 6);
    assert_eq!(p.tracks.len(), 2);
    let piano = ok(GroupId::new(PRESET_PIANO_TRANSPARENT), "piano");
    for t in &p.tracks {
        let d = t.devices.first();
        assert!(matches!(d, Some(DeviceSlot::NodeGroup { group_id, .. }) if group_id == &piano));
    }
    let ClipContent::Midi { notes, .. } = &p.tracks[0].clips[0].content else {
        panic!("expected midi");
    };
    let got: Vec<_> = notes
        .iter()
        .map(|n| (n.pitch.as_u8(), n.start.0, n.duration.0))
        .collect();
    assert_eq!(
        got,
        vec![(60, 960, 480), (64, 1440, 480), (72, 14_400, 1600)]
    );

    exec(&mut dst, id::HISTORY_UNDO, j!({}));
    assert_eq!(proj(&dst).tracks, []);
    assert!((proj(&dst).tempo.as_f64() - 120.0).abs() < 1e-6);
    assert_eq!(proj(&dst).time_signature, TimeSignature::default());
    assert_eq!(proj(&dst).length_bars, 4);
}

#[test]
fn midi_import_merge_and_rejections() {
    let tmp = TempDir::new("midi-m");
    let mp = pstr(&tmp.0.join("song.mid"));
    let mut src = build_midi_src();
    exec(&mut src, id::MIDI_EXPORT, j!({"output_path": mp}));

    let mut dst = new_session(j!({"name": "MDst", "length_bars": 4}));
    let tid = add_piano(&mut dst, "t-m", 960);
    add_trk(&mut dst, "t-a", "Aud", "audio");
    let args = j!({"path": mp, "target_track_id": "t-m", "start_tick": 960, "apply_tempo": false});
    let res = exec(&mut dst, id::MIDI_IMPORT, args);
    assert_eq!(res.data["applied_tempo"], false);
    assert_eq!(arr_len(&res.data["created_clip_ids"]), 1);
    assert!((proj(&dst).tempo.as_f64() - 120.0).abs() < 1e-6);
    let trk = some(proj(&dst).find_track(&tid), "trk");
    assert_eq!(trk.clips[1].start, Tick(960));
    assert!(matches!(&trk.clips[1].content, ClipContent::Midi { notes, .. } if notes.len() == 4));

    let ep = pstr(&tmp.0.join("empty.mid"));
    let raw = ok(
        export_midi_bytes(&[], Tempo::DEFAULT, TimeSignature::default()),
        "empty",
    );
    ok(fs::write(&ep, raw), "write");
    err_val(&mut dst, id::MIDI_IMPORT, j!({"path": ep}));
    err_val(
        &mut dst,
        id::MIDI_IMPORT,
        j!({"path": mp, "start_tick": -1}),
    );
    err_val(
        &mut dst,
        id::MIDI_IMPORT,
        j!({"path": mp, "target_track_id": "t-a"}),
    );
    exec(
        &mut dst,
        id::TRACK_FREEZE,
        j!({"track_id": "t-m", "tail_seconds": 0.0}),
    );
    err_val(
        &mut dst,
        id::MIDI_IMPORT,
        j!({"path": mp, "target_track_id": "t-m"}),
    );
}

#[test]
fn track_freeze_unsaved_guards_playback_unfreeze_and_undo() {
    let tmp = TempDir::new("frz-u");
    let mut s = new_session(j!({"name": "FU", "sample_rate": 48_000, "tempo": 120.0}));
    let tid = add_piano(&mut s, "tp", 1920);
    ok(s.set_armed_track(Some(tid.clone())), "arm");

    exec(&mut s, id::RECORD_START, j!({"track_id": "tp"}));
    err_val(&mut s, id::TRACK_FREEZE, j!({"track_id": "tp"}));
    exec(&mut s, id::RECORD_STOP, j!({}));

    let r = exec(&mut s, id::TRACK_FREEZE, frz("tp", 0.25));
    assert!(r.undo_token.is_some());
    assert!(some(r.data["peak_db"].as_f64(), "peak") > -60.0);
    assert_eq!(r.data["frames"], 60_000);
    assert_eq!(r.data["tail_frames"], 12_000);
    assert_eq!(r.data["sample_rate"], 48_000);
    let aid = resp_aid(&r);

    assert_eq!(s.recording_status().armed_track_id, None);
    let arm_res = s.set_armed_track(Some(tid.clone()));
    assert!(matches!(arm_res, Err(RuntimeError::InvalidState(_))));
    err_val(&mut s, id::RECORD_START, j!({"track_id": "tp"}));
    let dr = CommandRequest::new(id::RECORD_START, j!({"track_id": "tp"})).with_dry_run(true);
    let dr_res = s.execute(dr);
    assert!(matches!(dr_res, Err(CommandError::ValidationFailed(_))));
    err_val(&mut s, id::TRACK_FREEZE, j!({"track_id": "tp"}));

    let rel = some(proj(&s).assets.get(&aid), "asset")
        .relative_path
        .clone();
    check_f32_wav(some(s.pending_media_bytes.get(&rel), "pending wav").as_slice());
    assert!(frozen(&s, &tid) && peak_abs(&mut s, 64) > 0.001);

    exec(&mut s, id::TRACK_UNFREEZE, j!({"track_id": "tp"}));
    assert!(!frozen(&s, &tid));
    exec(&mut s, id::HISTORY_UNDO, j!({}));
    assert!(frozen(&s, &tid));

    let save = tmp.0.join("saved");
    exec(&mut s, id::PROJECT_SAVE, j!({"dir": pstr(&save)}));
    assert!(s.pending_media_bytes.is_empty());
    let asset = some(proj(&s).assets.get(&aid), "asset");
    let dec = ok(decode_file(ok(resolve_media_path(&save, asset), "p")), "d");
    assert_eq!(dec.frames(), 60_000);
    assert_eq!(dec.sample_rate, SampleRate::DEFAULT);
}

#[test]
fn track_freeze_saved_project_and_validation() {
    let tmp = TempDir::new("frz-s");
    let dir = tmp.0.join("proj");
    let mut s = new_session(j!({"name": "FS", "sample_rate": 48_000, "tempo": 120.0}));
    exec(&mut s, id::PROJECT_SAVE, j!({"dir": pstr(&dir)}));
    add_trk(&mut s, "te", "Empty", "midi");
    err_val(&mut s, id::TRACK_FREEZE, j!({"track_id": "te"}));
    let tid = add_piano(&mut s, "tk", 960);
    err_arg(&mut s, id::TRACK_FREEZE, frz("tk", -0.5));
    err_arg(&mut s, id::TRACK_FREEZE, frz("tk", 30.5));

    let r = exec(&mut s, id::TRACK_FREEZE, frz("tk", 0.1));
    let aid = resp_aid(&r);
    assert!(s.pending_media_bytes.is_empty());
    let asset = some(proj(&s).assets.get(&aid), "asset");
    let disk = ok(resolve_media_path(&dir, asset), "path");
    check_f32_wav(&ok(fs::read(&disk), "read"));
    assert_eq!(ok(decode_file(&disk), "decode").frames(), 28_800);

    exec(&mut s, id::PROJECT_SAVE, j!({}));
    let mut reopened = ok(RuntimeSession::new(RuntimeConfig::headless()), "reopen");
    exec(&mut reopened, id::PROJECT_OPEN, j!({"dir": pstr(&dir)}));
    assert!(frozen(&reopened, &tid) && peak_abs(&mut reopened, 64) > 0.001);
}

#[test]
fn dry_run_for_midi_import_export_and_track_freeze() {
    let tmp = TempDir::new("dry");
    let mid = tmp.0.join("p.mid");
    let mp = pstr(&mid);
    let mut s = new_session(j!({"name": "Dry", "sample_rate": 48_000, "tempo": 120.0}));
    let tid = add_piano(&mut s, "t1", 960);
    ok(s.set_armed_track(Some(tid.clone())), "arm");
    let rev = s.revision();

    let de = dry(&mut s, id::MIDI_EXPORT, j!({"output_path": mp}));
    assert!(de.dry_run && de.data["dry_run"] == true);
    assert!(de.data["track_count"] == 1 && de.data["total_notes"] == 2);
    assert!(!mid.exists() && s.revision() == rev);

    exec(&mut s, id::MIDI_EXPORT, j!({"output_path": mp}));
    let di = dry(&mut s, id::MIDI_IMPORT, j!({"path": mp}));
    assert!(di.dry_run && di.data["source_ppq"] == 960);
    assert!(di.data["track_count"] == 1 && di.data["total_notes"] == 2);
    assert!(proj(&s).tracks.len() == 1 && s.revision() == rev);

    let df = dry(&mut s, id::TRACK_FREEZE, frz("t1", 0.5));
    assert!(df.dry_run && df.data["frames"] == 48_000);
    assert!(df.data["tail_frames"] == 24_000 && df.data["sample_rate"] == 48_000);
    assert!(!frozen(&s, &tid) && s.recording_status().armed_track_id == Some(tid));
    assert!(proj(&s).assets.is_empty() && s.revision() == rev);
}
