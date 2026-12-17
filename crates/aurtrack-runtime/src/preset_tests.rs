use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{BusId, GroupId, NodeId, SampleRate, TrackId};
use aurtrack_doc::{DeviceSlot, save_ui_layout};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SAMPLER_BASIC, PRESET_SYNTH_BASIC};
use aurtrack_media::write_wav_f32;
use serde_json::{Value, json};

use crate::{
    RuntimeConfig, RuntimeEvent, RuntimeSession, default_preset_directory, list_user_presets_in,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    result.unwrap_or_else(|err| panic!("{ctx}：{err}"))
}

fn must_some<T>(option: Option<T>, ctx: &str) -> T {
    option.unwrap_or_else(|| panic!("{ctx}"))
}

fn pstr(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn exec(s: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(
        s.execute(CommandRequest::new(cmd, args)),
        &format!("执行 {cmd} 失败"),
    )
}

fn exec_dry(s: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(
        s.execute(CommandRequest::new(cmd, args).with_dry_run(true)),
        &format!("dry_run {cmd} 失败"),
    )
}

fn new_session(name: &str) -> RuntimeSession {
    let mut s = must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建会话失败",
    );
    exec(
        &mut s,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": name, "sample_rate": 48_000 }),
    );
    s
}

fn add_midi_track(s: &mut RuntimeSession, id: &str) {
    exec(
        s,
        cmd_ids::TRACK_CREATE,
        json!({ "id": id, "name": id, "kind": "midi" }),
    );
}

fn dup_group(s: &mut RuntimeSession, src: &str, dst: &str, name: &str) {
    exec(
        s,
        cmd_ids::GROUP_DUPLICATE,
        json!({ "source_group_id": src, "new_group_id": dst, "name": name }),
    );
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-rt-preset-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建临时目录失败");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_test_wav(path: &Path, sample_rate: SampleRate, frames: usize) {
    let sr = sample_rate.as_f32();
    let left: Vec<f32> = (0..frames)
        .map(|i| 0.5 * (TAU * 220.0 * i as f32 / sr).sin())
        .collect();
    let right: Vec<f32> = (0..frames)
        .map(|i| 0.4 * (TAU * 440.0 * i as f32 / sr).sin())
        .collect();
    must_ok(
        write_wav_f32(path, sample_rate, &left, &right),
        "写 WAV 失败",
    );
}

fn setup_lead_session() -> RuntimeSession {
    let mut s = new_session("PresetSource");
    add_midi_track(&mut s, "trk-src");
    dup_group(&mut s, PRESET_SYNTH_BASIC, "grp-lead", "Warm Lead");
    let args = json!({
        "id": "dev-src", "track_id": "trk-src", "group_id": "grp-lead",
        "params": { "cutoff": 920.0 }, "polyphony": 6
    });
    exec(&mut s, cmd_ids::DEVICE_ADD_GROUP, args);
    s
}

#[test]
fn preset_export_import_mount_and_single_undo() {
    let temp = TempDirGuard::new("roundtrip");
    let archive = temp.path().join("warm_lead.aurpreset");
    let mut source = setup_lead_session();
    let layout = json!({
        "version": 1,
        "groups": {
            "grp-lead": { "nodes": { "osc": { "x": 120, "y": 80 } } },
            "grp-other": { "nodes": {} }
        }
    })
    .to_string();
    let exp_args = json!({
        "group_id": "grp-lead", "output_path": pstr(&archive),
        "device_id": "dev-src", "name": "Warm Lead", "author": "Tester",
        "tags": ["lead"], "ui_layout_json": layout
    });
    let exported = exec(&mut source, cmd_ids::PRESET_EXPORT, exp_args);
    assert_eq!(exported.data["group_id"], "grp-lead");
    assert_eq!(exported.data["has_ui_layout"], true);
    assert!(archive.is_file());

    let mut target = new_session("PresetTarget");
    add_midi_track(&mut target, "trk-dest");
    let (tx, rx) = mpsc::channel();
    target.subscribe_events(tx);

    let imp_args = json!({ "archive_path": pstr(&archive), "mount_target_id": "trk-dest" });
    let imported = exec(&mut target, cmd_ids::PRESET_IMPORT, imp_args);
    assert!(imported.undo_token.is_some());
    assert_eq!(imported.data["root_group_id"], "grp-lead");
    assert_eq!(imported.data["original_root_group_id"], "grp-lead");
    assert_eq!(imported.data["is_instrument"], true);
    let raw_dev = must_some(imported.data["mounted_device_id"].as_str(), "缺少槽位 ID");
    let mounted_id = must_ok(NodeId::new(raw_dev), "解析槽位 ID 失败");
    let ret_layout = must_some(imported.data["ui_layout_json"].as_str(), "缺少布局");
    assert!(ret_layout.contains("grp-lead") && !ret_layout.contains("grp-other"));

    let gid = must_ok(GroupId::new("grp-lead"), "构造 GroupId 失败");
    let tid = must_ok(TrackId::new("trk-dest"), "构造 TrackId 失败");
    let proj = must_some(target.project(), "工程不存在");
    assert!(proj.groups.contains_key(&gid));
    let track = must_some(proj.find_track(&tid), "轨道不存在");
    assert_eq!(track.devices.len(), 1);
    match &track.devices[0] {
        DeviceSlot::NodeGroup {
            id,
            group_id,
            params,
            polyphony,
            bypassed,
            ..
        } => {
            assert_eq!(id, &mounted_id);
            assert_eq!(group_id, &gid);
            assert_eq!(params.get("cutoff").copied(), Some(920.0));
            assert_eq!(*polyphony, 6);
            assert!(!bypassed);
        },
        other => panic!("期望 NodeGroup，实际：{other:?}"),
    }
    let changed = rx.try_iter().any(|ev| {
        matches!(ev, RuntimeEvent::ProjectChanged { reason, .. } if reason == cmd_ids::PRESET_IMPORT)
    });
    assert!(changed);

    // 单次撤销必须同时移除挂载设备槽与导入的节点组。
    exec(&mut target, cmd_ids::HISTORY_UNDO, json!({}));
    let undone = must_some(target.project(), "撤销后工程不存在");
    assert!(!undone.groups.contains_key(&gid));
    assert_eq!(
        must_some(undone.find_track(&tid), "轨道不存在").devices,
        Vec::new()
    );
}

#[test]
fn preset_export_import_with_bundled_wav_on_unsaved_project() {
    let temp = TempDirGuard::new("sample");
    let wav = temp.path().join("kick_44k.wav");
    let archive = temp.path().join("sampler.aurpreset");
    let saved_dir = temp.path().join("saved_project");
    let sr44 = must_ok(SampleRate::new(44_100), "采样率失败");
    write_test_wav(&wav, sr44, 1024);
    let raw_wav = must_ok(fs::read(&wav), "读取 WAV 失败");

    let mut source = new_session("UnsavedSource");
    let mresp = exec(
        &mut source,
        cmd_ids::MEDIA_IMPORT,
        json!({ "source_path": pstr(&wav) }),
    );
    let src_asset = must_some(mresp.data["asset_id"].as_str(), "缺少 asset_id");
    add_midi_track(&mut source, "trk-s");
    dup_group(&mut source, PRESET_SAMPLER_BASIC, "grp-kick", "Kick");
    let add_args = json!({
        "id": "dev-s", "track_id": "trk-s", "group_id": "grp-kick", "asset_ref": src_asset
    });
    exec(&mut source, cmd_ids::DEVICE_ADD_GROUP, add_args);
    let exp_args = json!({
        "group_id": "grp-kick", "device_id": "dev-s",
        "output_path": pstr(&archive), "include_samples": true
    });
    assert_eq!(
        exec(&mut source, cmd_ids::PRESET_EXPORT, exp_args).data["asset_count"],
        1
    );

    let mut target = new_session("UnsavedTarget");
    add_midi_track(&mut target, "trk-t");
    let imp_args = json!({ "archive_path": pstr(&archive), "mount_target_id": "trk-t" });
    assert_eq!(
        exec(&mut target, cmd_ids::PRESET_IMPORT, imp_args).data["asset_count"],
        1
    );
    assert!(target.project_dir().is_none());

    let tid = must_ok(TrackId::new("trk-t"), "构造 TrackId 失败");
    let (asset_id, rel_path, slot_asset) = {
        let proj = must_some(target.project(), "工程不存在");
        assert_eq!(proj.assets.len(), 1);
        let (id, asset) = must_some(proj.assets.iter().next(), "缺少素材");
        let slot_ref = match &must_some(proj.find_track(&tid), "轨道不存在").devices[0] {
            DeviceSlot::NodeGroup { asset_ref, .. } => asset_ref.clone(),
            other => panic!("期望 NodeGroup，实际：{other:?}"),
        };
        (id.clone(), asset.relative_path.clone(), slot_ref)
    };
    assert_eq!(slot_asset.as_ref(), Some(&asset_id));
    assert_eq!(
        target.pending_media_bytes.get(&rel_path).map(Vec::as_slice),
        Some(raw_wav.as_slice())
    );
    let loaded = must_some(target.media_bank().get(&asset_id), "缺少解码素材");
    assert_eq!(loaded.sample_rate.as_u32(), 48_000);
    assert!(target.waveform_cache.contains_key(&asset_id));

    exec(
        &mut target,
        cmd_ids::PROJECT_SAVE,
        json!({ "dir": pstr(&saved_dir) }),
    );
    assert!(saved_dir.join(&rel_path).is_file());
}

fn export_fx_with_sidecar(temp: &TempDirGuard) -> PathBuf {
    let proj_dir = temp.path().join("proj");
    let dry_out = temp.path().join("nope.aurpreset");
    let real_out = temp.path().join("fx.aurpreset");
    let mut s = new_session("DryRunTest");
    exec(
        &mut s,
        cmd_ids::BUS_CREATE,
        json!({ "id": "bus-fx", "name": "FX" }),
    );
    dup_group(&mut s, PRESET_FX_GAIN, "grp-fx", "Clean Gain");
    exec(
        &mut s,
        cmd_ids::PROJECT_SAVE,
        json!({ "dir": pstr(&proj_dir) }),
    );
    let sidecar = json!({ "version": 1, "groups": { "grp-fx": { "nodes": {} } } }).to_string();
    must_ok(save_ui_layout(&proj_dir, &sidecar), "写布局边车失败");
    let clap_args = json!({
        "id": "dev-clap", "bus_id": "bus-fx",
        "plugin_id": "com.example.fake", "plugin_path": "fake.clap", "name": "Fake"
    });
    exec(&mut s, cmd_ids::DEVICE_ADD_CLAP, clap_args);

    let rev = s.revision();
    let dry = exec_dry(
        &mut s,
        cmd_ids::PRESET_EXPORT,
        json!({ "group_id": "grp-fx", "output_path": pstr(&dry_out) }),
    );
    assert!(dry.dry_run && dry.data["dry_run"] == true && !dry_out.exists());
    assert_eq!(s.revision(), rev);

    let clap_req = CommandRequest::new(
        cmd_ids::PRESET_EXPORT,
        json!({ "group_id": "grp-fx", "device_id": "dev-clap", "output_path": pstr(&dry_out) }),
    );
    assert!(matches!(
        s.execute(clap_req),
        Err(CommandError::ValidationFailed(_))
    ));
    let miss_req = CommandRequest::new(
        cmd_ids::PRESET_EXPORT,
        json!({ "group_id": "grp-none", "output_path": pstr(&dry_out) }),
    );
    assert!(matches!(
        s.execute(miss_req),
        Err(CommandError::NotFound(_))
    ));

    let exported = exec(
        &mut s,
        cmd_ids::PRESET_EXPORT,
        json!({ "group_id": "grp-fx", "output_path": pstr(&real_out) }),
    );
    assert_eq!(exported.data["has_ui_layout"], true);
    real_out
}

#[test]
fn preset_dry_run_validation_and_bus_mount() {
    let temp = TempDirGuard::new("dryrun");
    let archive = export_fx_with_sidecar(&temp);
    let mut target = new_session("ImportDry");
    exec(
        &mut target,
        cmd_ids::BUS_CREATE,
        json!({ "id": "bus-dest", "name": "DestFX" }),
    );

    let miss_file = CommandRequest::new(
        cmd_ids::PRESET_IMPORT,
        json!({ "archive_path": pstr(&temp.path().join("missing.aurpreset")) }),
    );
    assert!(matches!(
        target.execute(miss_file),
        Err(CommandError::NotFound(_))
    ));
    let bad_mount = CommandRequest::new(
        cmd_ids::PRESET_IMPORT,
        json!({ "archive_path": pstr(&archive), "mount_target_id": "trk-missing" }),
    );
    assert!(matches!(
        target.execute(bad_mount),
        Err(CommandError::NotFound(_))
    ));

    let rev = target.revision();
    let dry = exec_dry(
        &mut target,
        cmd_ids::PRESET_IMPORT,
        json!({ "archive_path": pstr(&archive), "mount_target_id": "bus-dest" }),
    );
    assert!(dry.dry_run && dry.data["dry_run"] == true);
    assert_eq!(dry.data["name"], "Clean Gain");
    assert_eq!(dry.data["is_instrument"], false);
    assert_eq!(dry.data["group_count"], 1);
    assert_eq!(dry.data["has_samples"], false);
    assert_eq!(target.revision(), rev);
    let gid = must_ok(GroupId::new("grp-fx"), "构造 GroupId 失败");
    assert!(
        !must_some(target.project(), "工程不存在")
            .groups
            .contains_key(&gid)
    );

    exec(
        &mut target,
        cmd_ids::PRESET_IMPORT,
        json!({ "archive_path": pstr(&archive), "mount_target_id": "bus-dest" }),
    );
    let bid = must_ok(BusId::new("bus-dest"), "构造 BusId 失败");
    let bus = must_some(
        must_some(target.project(), "工程不存在").find_bus(&bid),
        "总线不存在",
    );
    assert_eq!(bus.devices.len(), 1);
}

#[test]
fn list_user_presets_in_sorts_valid_and_skips_corrupt() {
    let temp = TempDirGuard::new("scan");
    assert_eq!(
        list_user_presets_in(&temp.path().join("missing")),
        Vec::new()
    );

    let mut source = setup_lead_session();
    for (file, name) in [
        ("zeta.aurpreset", "Zeta Pad"),
        ("alpha.AURPRESET", "alpha bass"),
        ("beta_b.aurpreset", "Beta"),
        ("beta_a.aurpreset", "Beta"),
    ] {
        let out = temp.path().join(file);
        exec(
            &mut source,
            cmd_ids::PRESET_EXPORT,
            json!({ "group_id": "grp-lead", "output_path": pstr(&out), "name": name }),
        );
    }
    must_ok(
        fs::write(temp.path().join("broken.aurpreset"), b"bad"),
        "写坏文件失败",
    );
    must_ok(
        fs::write(temp.path().join("notes.txt"), b"ignore"),
        "写文本失败",
    );
    must_ok(
        fs::create_dir_all(temp.path().join("dir.aurpreset")),
        "建子目录失败",
    );

    let list = list_user_presets_in(temp.path());
    let keys: Vec<(&str, &str)> = list
        .iter()
        .map(|item| {
            let file = item.path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            (item.name.as_str(), file)
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("alpha bass", "alpha.AURPRESET"),
            ("Beta", "beta_a.aurpreset"),
            ("Beta", "beta_b.aurpreset"),
            ("Zeta Pad", "zeta.aurpreset"),
        ]
    );
    let expected = aurtrack_host::default_plugin_directory()
        .and_then(|dir| dir.parent().map(|parent| parent.join("presets")));
    assert_eq!(default_preset_directory(), expected);
}
