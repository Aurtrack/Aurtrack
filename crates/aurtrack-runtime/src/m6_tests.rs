//! Milestone 6 运行时回归测试：主总线设备、位深/归一化渲染、批量分轨导出与扩展执行。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{NodeId, SampleRate};
use aurtrack_doc::MASTER_BUS_ID;
use aurtrack_extension::{
    ACTION_APPLY_MASTERING_CHAIN, ACTION_CREATE_MIX_TEMPLATE, ACTION_GENERATE_CHORDS,
    EXT_CHORD_PROGRESSION, EXT_MASTERING_CHAIN, EXT_MIX_TEMPLATE,
};
use aurtrack_graph::{
    PRESET_FX_COMPRESSOR, PRESET_FX_EQ3, PRESET_FX_REVERB, PRESET_FX_SATURATOR,
    PRESET_PIANO_TRANSPARENT, PRESET_SYNTH_BASIC,
};
use aurtrack_media::decode_file;
use serde_json::{Value, json};

use crate::stems::sanitize_stem_filename;
use crate::{RuntimeConfig, RuntimeSession};

static M6_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    result.unwrap_or_else(|err| panic!("{ctx}：{err}"))
}

fn must_some<T>(option: Option<T>, ctx: &str) -> T {
    option.unwrap_or_else(|| panic!("{ctx}"))
}

fn pstr(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn exec(session: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(
        session.execute(CommandRequest::new(cmd, args)),
        &format!("执行命令 `{cmd}` 失败"),
    )
}

fn new_session(name: &str) -> RuntimeSession {
    let mut session = must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建无头运行时会话失败",
    );
    exec(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": name, "sample_rate": 48_000, "tempo": 120.0, "length_bars": 2 }),
    );
    session
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let seq = M6_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-rt-m6-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建 M6 临时测试目录失败");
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

fn seed_audible_synth_project(session: &mut RuntimeSession) {
    exec(
        session,
        cmd_ids::BUS_CREATE,
        json!({ "id": "bus-fx", "name": "FX/Reverb" }),
    );
    exec(
        session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "dev-rev", "bus_id": "bus-fx", "group_id": PRESET_FX_REVERB }),
    );
    exec(
        session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-lead", "name": "主奏/Lead:01", "kind": "midi" }),
    );
    exec(
        session,
        cmd_ids::TRACK_SEND_SET,
        json!({ "track_id": "trk-lead", "target_bus": "bus-fx", "gain": 0.5 }),
    );
    exec(
        session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "dev-synth", "track_id": "trk-lead", "group_id": PRESET_SYNTH_BASIC }),
    );
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({
            "id": "clp-lead",
            "track_id": "trk-lead",
            "name": "Melody",
            "start": 0,
            "duration": 1920
        }),
    );
    exec(
        session,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-lead",
            "clip_id": "clp-lead",
            "notes": [
                { "pitch": 60, "start": 0, "duration": 960, "velocity": 0.75 },
                { "pitch": 67, "start": 480, "duration": 960, "velocity": 0.75 }
            ]
        }),
    );
}

#[test]
fn master_device_supports_param_inspection_preview_fast_sync_and_preset_mount() {
    let temp = TempDirGuard::new("master-dev");
    let archive = temp.path().join("master_eq.aurpreset");

    let mut session = new_session("MasterDeviceTest");
    exec(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({
            "id": "dev-master-eq",
            "bus_id": MASTER_BUS_ID,
            "group_id": PRESET_FX_EQ3,
            "params": { "low_gain_db": 2.0 }
        }),
    );

    let node_id = must_ok(NodeId::new("dev-master-eq"), "构造 NodeId 失败");
    let params = must_ok(
        session.device_parameters(&node_id),
        "查询主总线设备参数目录失败",
    );
    let low_gain = must_some(
        params.iter().find(|param| param.key == "low_gain_db"),
        "EQ3 应暴露 low_gain_db 参数",
    );
    must_ok(
        session.preview_device_param(&node_id, low_gain.id, 3.5),
        "实时预览主总线设备参数失败",
    );

    let fast_hit = must_ok(
        session.try_fast_sync_engine(
            cmd_ids::DEVICE_SET_PARAM,
            &json!({ "device_id": "dev-master-eq", "param": "low_gain_db", "value": 1.5 }),
        ),
        "主总线设备参数快速同步不应报错",
    );
    assert!(fast_hit, "主总线设备应命中 device.set_param 无锁快速通道");

    // 验证可从主总线设备槽导出预设，并直接挂载回 bus-master。
    exec(
        &mut session,
        cmd_ids::PRESET_EXPORT,
        json!({
            "group_id": PRESET_FX_EQ3,
            "device_id": "dev-master-eq",
            "output_path": pstr(&archive),
            "name": "Master EQ"
        }),
    );
    let imported = exec(
        &mut session,
        cmd_ids::PRESET_IMPORT,
        json!({ "archive_path": pstr(&archive), "mount_target_id": MASTER_BUS_ID }),
    );
    assert!(imported.data["mounted_device_id"].is_string());
    let project = must_some(session.project(), "工程不存在");
    assert_eq!(project.master_devices.len(), 2);
}

#[test]
fn render_wav_supports_i24_and_peak_lufs_normalization() {
    let temp = TempDirGuard::new("render-norm");
    let mut session = new_session("RenderNormTest");
    seed_audible_synth_project(&mut session);

    let wav_i24_peak = temp.path().join("peak_i24.wav");
    let peak_resp = exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({
            "output_path": pstr(&wav_i24_peak),
            "start_tick": 0,
            "end_tick": 1920,
            "bit_depth": "i24",
            "normalize_mode": "peak",
            "normalize_target_db": -3.0,
            "analyze": true
        }),
    );
    assert_eq!(peak_resp.data["bit_depth"], "i24");
    let applied_peak_gain = must_some(
        peak_resp.data["applied_gain"].as_f64(),
        "缺少 applied_gain 字段",
    );
    assert!(applied_peak_gain > 0.0 && (applied_peak_gain - 1.0).abs() > 1e-4);
    let peak_db = must_some(
        peak_resp.data["analysis"]["peak_db"].as_f64(),
        "缺少归一化后的 peak_db",
    );
    assert!(
        (peak_db - (-3.0)).abs() < 0.2,
        "峰值归一化后 peak_db 应接近 -3.0 dBFS，实测 {peak_db}"
    );
    let decoded_i24 = must_ok(decode_file(&wav_i24_peak), "解码 24-bit WAV 失败");
    assert_eq!(decoded_i24.sample_rate, SampleRate::DEFAULT);
    assert_eq!(decoded_i24.frames(), 48_000);

    let wav_lufs = temp.path().join("lufs_f32.wav");
    let lufs_resp = exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({
            "output_path": pstr(&wav_lufs),
            "start_tick": 0,
            "end_tick": 1920,
            "bit_depth": "f32",
            "normalize_mode": "lufs",
            "normalize_target_db": -16.0,
            "analyze": true
        }),
    );
    assert_eq!(lufs_resp.data["bit_depth"], "f32");
    let lufs_peak_db = must_some(
        lufs_resp.data["analysis"]["peak_db"].as_f64(),
        "缺少 LUFS 归一化后的 peak_db",
    );
    assert!(
        lufs_peak_db <= -0.95,
        "LUFS 归一化必须受 -1.0 dBFS 天花板约束，实测 peak_db={lufs_peak_db}"
    );
    let decoded_f32 = must_ok(decode_file(&wav_lufs), "解码 32-bit float WAV 失败");
    assert_eq!(decoded_f32.frames(), 48_000);

    // 非法位深或归一化参数应返回 InvalidArgs。
    let bad_depth = session.execute(CommandRequest::new(
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_lufs), "bit_depth": "u8" }),
    ));
    assert!(matches!(bad_depth, Err(CommandError::InvalidArgs(_))));

    let bad_norm = session.execute(CommandRequest::new(
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_lufs), "normalize_mode": "peak", "normalize_target_db": 3.0 }),
    ));
    assert!(matches!(bad_norm, Err(CommandError::InvalidArgs(_))));
}

#[test]
fn render_stems_exports_track_bus_and_master_with_sanitized_names() {
    assert_eq!(
        sanitize_stem_filename("../evil/name:01", "fb"),
        "evil_name_01"
    );
    assert_eq!(sanitize_stem_filename("...", "fb"), "fb");
    assert_eq!(
        sanitize_stem_filename(&"钢".repeat(60), "fb")
            .chars()
            .count(),
        48
    );

    let temp = TempDirGuard::new("stems");
    let stem_dir = temp.path().join("stems_out");
    let mut session = new_session("StemsTest");
    seed_audible_synth_project(&mut session);

    // dry_run 应返回规划分轨列表但不创建目录或写入文件。
    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                cmd_ids::RENDER_STEMS,
                json!({
                    "output_dir": pstr(&stem_dir),
                    "track_ids": ["trk-lead"],
                    "bus_ids": ["bus-fx"],
                    "include_master": true,
                    "start_tick": 0,
                    "end_tick": 960,
                    "bit_depth": "i24"
                }),
            )
            .with_dry_run(true),
        ),
        "dry_run render.stems 失败",
    );
    assert!(!stem_dir.exists());
    let dry_stems = must_some(dry.data["stems"].as_array(), "dry_run 缺少 stems 数组");
    assert_eq!(dry_stems.len(), 3);

    // 真实导出 Track + Bus + Master 分轨并逐文件解码校验。
    let resp = exec(
        &mut session,
        cmd_ids::RENDER_STEMS,
        json!({
            "output_dir": pstr(&stem_dir),
            "track_ids": ["trk-lead"],
            "bus_ids": ["bus-fx"],
            "include_master": true,
            "start_tick": 0,
            "end_tick": 960,
            "bit_depth": "i24",
            "normalize_mode": "peak",
            "normalize_target_db": -1.0,
            "analyze": true
        }),
    );
    assert_eq!(resp.data["bit_depth"], "i24");
    assert_eq!(resp.data["pre_fader"], false);
    let stems = must_some(resp.data["stems"].as_array(), "响应缺少 stems 数组");
    assert_eq!(stems.len(), 3);
    assert_eq!(stems[0]["kind"], "master");
    assert_eq!(stems[1]["kind"], "track");
    assert_eq!(stems[2]["kind"], "bus");

    for stem in stems {
        let out_path = PathBuf::from(must_some(stem["output_path"].as_str(), "缺少 output_path"));
        assert!(
            out_path.is_file(),
            "分轨 WAV 未写出：{}",
            out_path.display()
        );
        let file_name = must_some(
            out_path.file_name().and_then(|name| name.to_str()),
            "缺少文件名",
        );
        assert!(
            out_path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        );
        assert!(!file_name.contains('/') && !file_name.contains(':'));
        let decoded = must_ok(decode_file(&out_path), "解码分轨 WAV 失败");
        assert_eq!(decoded.frames(), 24_000);
        let peak = decoded
            .left
            .iter()
            .chain(&decoded.right)
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(peak > 0.05, "分轨 `{file_name}` 不应静音，实测 peak={peak}");
    }

    // 省略所有目标列表时默认导出全部轨道 + 总线 + 主总线。
    let all_dir = temp.path().join("stems_all");
    let all_resp = exec(
        &mut session,
        cmd_ids::RENDER_STEMS,
        json!({ "output_dir": pstr(&all_dir), "start_tick": 0, "end_tick": 480 }),
    );
    assert_eq!(
        must_some(all_resp.data["stems"].as_array(), "缺少 stems").len(),
        3
    );

    let missing_track = session.execute(CommandRequest::new(
        cmd_ids::RENDER_STEMS,
        json!({ "output_dir": pstr(&all_dir), "track_ids": ["trk-none"] }),
    ));
    assert!(matches!(missing_track, Err(CommandError::NotFound(_))));
}

#[test]
fn extension_list_and_run_all_three_builtins_with_single_step_undo() {
    let mut session = new_session("ExtensionTest");

    let list_resp = exec(&mut session, cmd_ids::EXTENSION_LIST, json!({}));
    let list = must_some(
        list_resp.data["extensions"].as_array(),
        "extension.list 缺少 extensions 数组",
    );
    for expected_id in [EXT_MASTERING_CHAIN, EXT_MIX_TEMPLATE, EXT_CHORD_PROGRESSION] {
        assert!(
            list.iter().any(|item| item["id"] == expected_id),
            "extension.list 缺少内置扩展 `{expected_id}`"
        );
    }

    // 1. builtin.mastering_chain：向主总线挂载 3 个效果器，单步撤销全部回滚。
    let master_resp = exec(
        &mut session,
        cmd_ids::EXTENSION_RUN,
        json!({
            "extension_id": EXT_MASTERING_CHAIN,
            "action_id": ACTION_APPLY_MASTERING_CHAIN,
            "params": { "style": "warm" }
        }),
    );
    assert_eq!(master_resp.data["executed_commands"], 3);
    assert!(master_resp.undo_token.is_some());
    {
        let project = must_some(session.project(), "工程不存在");
        assert_eq!(project.master_devices.len(), 3);
        let group_ids: Vec<&str> = project
            .master_devices
            .iter()
            .filter_map(|slot| match slot {
                aurtrack_doc::DeviceSlot::NodeGroup { group_id, .. } => Some(group_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            group_ids,
            vec![PRESET_FX_EQ3, PRESET_FX_COMPRESSOR, PRESET_FX_SATURATOR]
        );
    }
    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(
        must_some(session.project(), "工程不存在")
            .master_devices
            .len(),
        0
    );

    // 2. builtin.mix_template：创建 Drums、Music 与带混响的 FX Reverb 总线，单步撤销全部回滚。
    let mix_resp = exec(
        &mut session,
        cmd_ids::EXTENSION_RUN,
        json!({
            "extension_id": EXT_MIX_TEMPLATE,
            "action_id": ACTION_CREATE_MIX_TEMPLATE,
            "params": { "include_reverb_fx": true }
        }),
    );
    assert_eq!(mix_resp.data["executed_commands"], 4);
    {
        let project = must_some(session.project(), "工程不存在");
        assert_eq!(project.buses.len(), 3);
        let fx_bus = must_some(
            project.buses.iter().find(|bus| bus.name == "FX Reverb"),
            "应创建 FX Reverb 总线",
        );
        assert_eq!(fx_bus.devices.len(), 1);
    }
    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(must_some(session.project(), "工程不存在").buses.len(), 0);

    // 3. builtin.chord_progression：新建 MIDI 钢琴轨 + 片段 + 16 音符，单步撤销全部回滚。
    let chord_resp = exec(
        &mut session,
        cmd_ids::EXTENSION_RUN,
        json!({
            "extension_id": EXT_CHORD_PROGRESSION,
            "action_id": ACTION_GENERATE_CHORDS,
            "params": {
                "root": "D",
                "mode": "minor",
                "progression": "i-VI-III-VII",
                "beats_per_chord": 2,
                "start_bar": 1
            }
        }),
    );
    assert_eq!(chord_resp.data["executed_commands"], 4);
    {
        let project = must_some(session.project(), "工程不存在");
        assert_eq!(project.tracks.len(), 1);
        let track = &project.tracks[0];
        assert_eq!(track.name, "Chords");
        assert_eq!(track.devices.len(), 1);
        assert!(matches!(
            &track.devices[0],
            aurtrack_doc::DeviceSlot::NodeGroup { group_id, .. }
                if group_id.as_str() == PRESET_PIANO_TRANSPARENT
        ));
        assert_eq!(track.clips.len(), 1);
        assert!(matches!(
            &track.clips[0].content,
            aurtrack_doc::ClipContent::Midi { notes, .. } if notes.len() == 16
        ));
    }
    exec(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
    assert_eq!(must_some(session.project(), "工程不存在").tracks.len(), 0);
}
