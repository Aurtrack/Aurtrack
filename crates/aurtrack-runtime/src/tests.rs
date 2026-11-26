use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse};
use aurtrack_core::{
    AssetId, BusId, DEFAULT_BLOCK_SIZE, Frame, Gain, MidiPitch, NodeId, Pan, SampleRate,
    StereoBlock, Tick, TrackId, Velocity,
};
use aurtrack_doc::MASTER_BUS_ID;
use aurtrack_graph::PRESET_SYNTH_BASIC;
use aurtrack_media::{decode_file, write_wav_f32};
use serde_json::{Value, json};

use crate::{RuntimeConfig, RuntimeEvent, RuntimeSession};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{context}：{error}"),
    }
}

fn must_some<T>(option: Option<T>, context: &str) -> T {
    match option {
        Some(value) => value,
        None => panic!("{context}"),
    }
}

fn headless_session() -> RuntimeSession {
    must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建无头会话失败",
    )
}

fn exec_ok(session: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    must_ok(
        session.execute(CommandRequest::new(cmd, args)),
        &format!("执行命令 {cmd} 失败"),
    )
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-runtime-unit-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建单元测试临时目录失败");
        Self { path: dir }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_test_stereo_wav(path: &Path, sample_rate: SampleRate, frames: usize) {
    let sr = sample_rate.as_f32();
    let left: Vec<f32> = (0..frames)
        .map(|idx| 0.6 * (TAU * 330.0 * idx as f32 / sr).sin())
        .collect();
    let right: Vec<f32> = (0..frames)
        .map(|idx| 0.4 * (TAU * 660.0 * idx as f32 / sr).sin())
        .collect();
    must_ok(
        write_wav_f32(path, sample_rate, &left, &right),
        "写入测试立体声 WAV 失败",
    );
}

#[test]
fn config_builders_and_headless_fallback_on_nonexistent_device() {
    let rate_44k = must_ok(SampleRate::new(44_100), "构造 44.1 kHz 采样率失败");
    let cfg = RuntimeConfig::headless()
        .with_audio_output(true)
        .with_preferred_device(Some("nonexistent-aurtrack-virtual-device-9999".to_owned()))
        .with_default_sample_rate(rate_44k)
        .with_max_history(32);

    assert!(cfg.audio_output_enabled);
    assert_eq!(cfg.default_sample_rate, rate_44k);
    assert_eq!(cfg.max_history, 32);

    // 即使指定不存在的硬件设备，RuntimeSession::new 也必须优雅回退到无头引擎并记录错误。
    let mut session = must_ok(RuntimeSession::new(cfg), "音频硬件失败时应回退到无头模式");
    assert!(!session.is_audio_output_active());
    assert!(session.active_audio_device().is_none());
    assert!(session.last_audio_error().is_some());
    assert!(session.project().is_none());
    assert_eq!(session.revision(), 0);

    let mut block = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    must_ok(
        session.process_headless_block(block.as_slice_mut()),
        "回退后的无头渲染器应可正常按块执行",
    );
}

#[test]
fn events_broadcast_and_prune_closed_subscribers() {
    let mut session = headless_session();
    let (tx_live, rx_live) = mpsc::channel();
    let (tx_dead, rx_dead) = mpsc::channel();
    session.subscribe_events(tx_live);
    session.subscribe_events(tx_dead);
    drop(rx_dead);

    exec_ok(
        &mut session,
        "project.create",
        json!({ "name": "EventTest" }),
    );
    exec_ok(&mut session, "transport.play", json!({ "from_tick": 960 }));

    // 断开的订阅端已在广播时自动回收，仅保留活跃订阅端。
    assert_eq!(session.events.subscriber_count(), 1);

    let first = must_ok(rx_live.try_recv(), "应收到 ProjectChanged 事件");
    assert!(matches!(
        first,
        RuntimeEvent::ProjectChanged { revision: 1, ref reason } if reason == "project.create"
    ));
    let first_json = must_ok(serde_json::to_value(&first), "序列化 RuntimeEvent 失败");
    assert_eq!(first_json["type"], "project_changed");

    let second = must_ok(rx_live.try_recv(), "应收到 TransportChanged 事件");
    assert!(matches!(
        second,
        RuntimeEvent::TransportChanged {
            is_playing: true,
            frame: Frame(24_000),
            tick: Tick(960),
        }
    ));
}

#[test]
fn transport_commands_dry_run_and_validation() {
    let mut session = headless_session();
    exec_ok(
        &mut session,
        "project.create",
        json!({ "name": "TransportDemo" }),
    );
    exec_ok(
        &mut session,
        "project.update",
        json!({ "loop_enabled": true, "loop_start": 480, "loop_end": 3840 }),
    );

    // dry_run 不应改动真实播放头或播放状态。
    let dry_play = must_ok(
        session.execute(
            CommandRequest::new("transport.play", json!({ "from_tick": 1920 })).with_dry_run(true),
        ),
        "dry_run 播放预演失败",
    );
    assert!(dry_play.dry_run);
    let state_before = exec_ok(&mut session, "transport.state", json!({}));
    assert_eq!(state_before.data["is_playing"], false);
    assert_eq!(state_before.data["frame"], 0);

    // 真实 seek + play + stop(rewind=true) 应回到循环起点 480 ticks。
    exec_ok(&mut session, "transport.seek", json!({ "tick": 960 }));
    exec_ok(&mut session, "transport.play", json!({}));
    let playing = exec_ok(&mut session, "transport.state", json!({}));
    assert_eq!(playing.data["is_playing"], true);
    assert_eq!(playing.data["tick"], 960);

    let stopped = exec_ok(&mut session, "transport.stop", json!({ "rewind": true }));
    assert_eq!(stopped.data["is_playing"], false);
    assert_eq!(stopped.data["tick"], 480);

    let neg_seek = session.execute(CommandRequest::new(
        "transport.seek",
        json!({ "tick": -10 }),
    ));
    assert!(matches!(neg_seek, Err(CommandError::ValidationFailed(_))));
}

#[test]
fn desktop_realtime_plane_preview_audition_and_device_parameters() {
    let mut session = headless_session();
    exec_ok(
        &mut session,
        "project.create",
        json!({ "name": "RealtimePlane" }),
    );
    let track_resp = exec_ok(
        &mut session,
        "track.create",
        json!({ "name": "Synth", "kind": "midi" }),
    );
    let track_id = must_ok(
        TrackId::new(must_some(
            track_resp.data["track_id"].as_str(),
            "缺少 track_id",
        )),
        "解析 track_id 失败",
    );
    let dev_resp = exec_ok(
        &mut session,
        "device.add_group",
        json!({ "track_id": track_id, "group_id": PRESET_SYNTH_BASIC }),
    );
    let node_id = must_ok(
        NodeId::new(must_some(
            dev_resp.data["device_id"].as_str(),
            "缺少 device_id",
        )),
        "解析 device_id 失败",
    );

    let params = must_ok(session.device_parameters(&node_id), "查询节点组参数失败");
    let cutoff = must_some(
        params.iter().find(|param| param.key == "cutoff"),
        "基础合成器应暴露 cutoff 参数",
    );

    let rev_before = session.revision();
    must_ok(
        session.preview_track_mixer(&track_id, Gain::new(0.8), Pan::new(-0.3), false, false),
        "预览轨道混音失败",
    );
    let master_id = must_ok(BusId::new(MASTER_BUS_ID), "构造主总线 ID 失败");
    must_ok(
        session.preview_bus_mixer(&master_id, Gain::new(0.95), Pan::CENTER, false, false),
        "预览主总线失败",
    );
    must_ok(
        session.preview_device_param(&node_id, cutoff.id, 1500.0),
        "预览设备参数失败",
    );
    must_ok(
        session.audition_note(&track_id, MidiPitch::A4, Velocity::new(0.9), true),
        "实时试听 NoteOn 失败",
    );
    assert_eq!(session.revision(), rev_before);

    let mut block = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut peak = 0.0_f32;
    for _ in 0..8 {
        must_ok(
            session.process_headless_block(block.as_slice_mut()),
            "驱动无头试听块失败",
        );
        peak = peak.max(block.peak().0).max(block.peak().1);
    }
    assert!(peak > 0.05, "暂停态试听应产出明显音频能量，实测峰值 {peak}");

    let telemetry = session.poll_telemetry();
    assert!(telemetry.master_peak.0 > 0.0 || telemetry.master_peak.1 > 0.0);
}

#[test]
fn media_import_dedup_waveform_tiles_and_save_reopen_cache() {
    let temp = TempDirGuard::new("media");
    let wav_path = temp.path().join("stereo_tone.wav");
    let project_dir = temp.path().join("proj");
    write_test_stereo_wav(&wav_path, SampleRate::DEFAULT, 4_800);

    let mut session = headless_session();
    exec_ok(
        &mut session,
        "project.create",
        json!({ "name": "MediaImportTest" }),
    );

    let dry = must_ok(
        session.execute(
            CommandRequest::new(
                "media.import",
                json!({ "source_path": wav_path.to_string_lossy() }),
            )
            .with_dry_run(true),
        ),
        "dry_run 媒体导入失败",
    );
    assert_eq!(dry.data["imported"], false);
    assert!(session.media_bank().is_empty());

    let first = exec_ok(
        &mut session,
        "media.import",
        json!({ "source_path": wav_path.to_string_lossy(), "name": "主旋律采样" }),
    );
    assert_eq!(first.data["deduplicated"], false);
    let asset_id = must_ok(
        AssetId::new(must_some(first.data["asset_id"].as_str(), "缺少 asset_id")),
        "解析 asset_id 失败",
    );

    // 重复导入同一内容文件必须按 blake3 去重复用既有 AssetId，且不污染撤销栈。
    let undo_before = session.history_status().undo_depth;
    let second = exec_ok(
        &mut session,
        "media.import",
        json!({ "source_path": wav_path.to_string_lossy() }),
    );
    assert_eq!(second.data["deduplicated"], true);
    assert_eq!(second.data["asset_id"], asset_id.as_str());
    assert_eq!(session.history_status().undo_depth, undo_before);

    let tile = must_ok(
        session.waveform_peaks(&asset_id, 0, 0, 16),
        "查询波形瓦片失败",
    );
    assert_eq!(tile.asset_id, asset_id);
    assert_eq!(tile.samples_per_bin, 64);
    assert_eq!(tile.min_left.len(), 16);
    assert_eq!(tile.max_right.len(), 16);
    let max_l = tile
        .max_left
        .iter()
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    let max_r = tile
        .max_right
        .iter()
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    assert!(max_l > 0.4 && max_r > 0.25 && (max_l - max_r).abs() > 0.1);

    exec_ok(
        &mut session,
        "project.save",
        json!({ "dir": project_dir.to_string_lossy() }),
    );
    let mut reopened = headless_session();
    exec_ok(
        &mut reopened,
        "project.open",
        json!({ "dir": project_dir.to_string_lossy() }),
    );
    assert!(reopened.media_bank().contains(&asset_id));
    let reopened_tile = must_ok(
        reopened.waveform_peaks(&asset_id, 0, 0, 16),
        "重载后查询波形瓦片失败",
    );
    assert_eq!(reopened_tile, tile);
}

#[test]
fn render_wav_supports_dry_run_sample_rate_override_and_json_envelope() {
    let temp = TempDirGuard::new("render");
    let out_wav = temp.path().join("nested").join("render_44k.wav");

    let mut session = headless_session();
    exec_ok(
        &mut session,
        "project.create",
        json!({ "name": "RenderRateTest", "length_bars": 1 }),
    );

    let render_args = json!({
        "output_path": out_wav.to_string_lossy(),
        "start_tick": 0,
        "end_tick": 960,
        "sample_rate": 44_100,
        "analyze": true,
    });
    let dry = must_ok(
        session.execute(CommandRequest::new("render.wav", render_args.clone()).with_dry_run(true)),
        "dry_run 离线渲染预演失败",
    );
    assert!(!out_wav.exists());
    assert_eq!(dry.data["frames"], 22_050);

    let rendered = session.dispatch_to_json(CommandRequest::new("render.wav", render_args));
    assert_eq!(rendered["ok"], true);
    assert!(out_wav.is_file());
    let decoded = must_ok(decode_file(&out_wav), "解码导出 WAV 失败");
    assert_eq!(decoded.sample_rate.as_u32(), 44_100);
    assert_eq!(decoded.frames(), 22_050);

    let err_env = session.dispatch_to_json(CommandRequest::empty("nonexistent.cmd"));
    assert_eq!(err_env["ok"], false);
    assert_eq!(err_env["error"]["code"], "unknown_command");
}
