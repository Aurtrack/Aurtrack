//! Aurtrack v1 旗舰端到端回归测试：《兰花草》完整闭环。
//!
//! 覆盖：
//! - 精确还原 `lanhuacao.py` 的 22 个旋律音符 + 4 个低音音符（960 PPQ @ 120 BPM = 5.0 秒 / 9600 ticks）
//! - 透明多泛音钢琴 + 立体声反馈延迟（左偏 -0.2）与减法合成器 + 真实 CLAP 增益夹具（4 帧 PDC 延迟，右偏 +0.25）
//! - `transaction.batch` 原子编排与单步 `history.undo` / `history.redo`
//! - `render.wav` 离线渲染、真实立体声差异、零削波、有效 LUFS 与三频段能量校验
//! - 实时 `EngineRenderer` 跨越 2 个循环周期（10 秒 / 480,000 帧）与离线渲染逐位一致（bit-exact）
//! - `project.save`（持久化规范 CLAP 状态且不污染撤销栈）-> `project.export_archive` -> `project.import_archive` -> 逐位一致重渲染
//! - `media.import`（`blake3` 去重与 `waveform_peaks` 瓦片）与 `plugin.scan` / `plugin.inspect` 隔离扫描

#![forbid(unsafe_code)]

mod common;

use std::f32::consts::TAU;
use std::fs;
use std::path::Path;
use std::time::Duration;

use aurtrack_command::CommandRequest;
use aurtrack_core::{
    AssetId, DEFAULT_BLOCK_SIZE, Frame, Latency, SampleRate, StereoSliceMut, Tick,
};
use aurtrack_doc::Project;
use aurtrack_engine::{PreparedSession, render_offline};
use aurtrack_host::ScannerConfig;
use aurtrack_media::{DecodedAudio, decode_file, write_wav_f32};
use aurtrack_runtime::{RuntimeConfig, RuntimeSession};
use serde_json::json;

use self::common::{
    CLAP_GAIN_ID, CLAP_SYNTH_ID, LOOP_TICKS, TempDirGuard, assert_stereo_bit_exact,
    build_lanhuacao_batch_commands, locate_compiled_fixture_lib, locate_scanner_binary, must_ok,
    must_some, verify_saved_clap_state_persisted,
};

fn build_lanhuacao_project_and_verify_undo_redo(
    session: &mut RuntimeSession,
    fixture_lib: &Path,
) -> Project {
    must_ok(
        session.execute(CommandRequest::new(
            "project.create",
            json!({ "name": "兰花草", "length_bars": 4 }),
        )),
        "创建《兰花草》工程失败",
    );

    let batch_commands = build_lanhuacao_batch_commands(fixture_lib);
    let batch_resp = must_ok(
        session.execute(CommandRequest::new(
            "transaction.batch",
            json!({ "label": "编排兰花草", "commands": batch_commands }),
        )),
        "原子批处理编排《兰花草》失败",
    );
    assert!(
        batch_resp.warnings.is_empty(),
        "有效 CLAP 夹具不应触发任何会话同步警告：{:?}",
        batch_resp.warnings
    );

    // 单步 undo 应将整份批处理全部回滚。
    must_ok(
        session.execute(CommandRequest::empty("history.undo")),
        "单步撤销批处理失败",
    );
    let undone = must_some(session.project(), "撤销后工程应存在");
    assert!(undone.tracks.is_empty(), "单步撤销后应回到空轨状态");
    assert!(!undone.loop_enabled);

    // 单步 redo 应完整恢复全部双轨、设备、片段与 26 音符。
    must_ok(
        session.execute(CommandRequest::empty("history.redo")),
        "单步重做批处理失败",
    );
    let active = must_some(session.project(), "重做后工程应存在").clone();
    assert_eq!(active.tracks.len(), 2);
    assert!(active.loop_enabled);
    assert_eq!(active.loop_start, Tick(0));
    assert_eq!(active.loop_end, Tick(LOOP_TICKS));
    active
}

fn render_and_verify_audio_quality(session: &mut RuntimeSession, wav_path: &Path) -> DecodedAudio {
    let render_resp = must_ok(
        session.execute(CommandRequest::new(
            "render.wav",
            json!({
                "output_path": wav_path.to_string_lossy(),
                "start_tick": 0,
                "end_tick": LOOP_TICKS,
                "analyze": true,
            }),
        )),
        "离线渲染《兰花草》WAV 失败",
    );
    assert!(wav_path.is_file());
    let decoded = must_ok(decode_file(wav_path), "解码首次渲染 WAV 失败");
    assert_eq!(decoded.sample_rate, SampleRate::DEFAULT);
    assert_eq!(decoded.frames(), 240_000);

    let analysis = &render_resp.data["analysis"];
    let peak_l = must_some(analysis["peak_left"].as_f64(), "缺少 peak_left");
    let peak_r = must_some(analysis["peak_right"].as_f64(), "缺少 peak_right");
    let lufs = must_some(analysis["integrated_lufs"].as_f64(), "缺少 integrated_lufs");
    let low = must_some(analysis["bands"]["low"].as_f64(), "缺少低频能量");
    let mid = must_some(analysis["bands"]["mid"].as_f64(), "缺少中频能量");
    let high = must_some(analysis["bands"]["high"].as_f64(), "缺少高频能量");

    assert!(
        peak_l > 0.05 && peak_r > 0.05,
        "渲染音频不应静音：L={peak_l}, R={peak_r}"
    );
    assert!(
        peak_l <= 1.0 && peak_r <= 1.0,
        "渲染音频不应削波：L={peak_l}, R={peak_r}"
    );
    assert!(
        lufs.is_finite() && lufs > -60.0,
        "LUFS 应为有限值且非静音：{lufs}"
    );
    assert!(
        low > 0.0 && mid > 0.0 && high > 0.0,
        "三频段能量均应大于 0：low={low}, mid={mid}, high={high}"
    );

    let max_lr_diff = decoded
        .left
        .iter()
        .zip(&decoded.right)
        .fold(0.0_f32, |acc, (&l, &r)| acc.max((l - r).abs()));
    assert!(
        max_lr_diff > 0.001,
        "左右声道应存在真实立体声差异，实测 max|L-R|={max_lr_diff}"
    );
    decoded
}

fn verify_realtime_two_cycle_bit_exact_parity(session: &mut RuntimeSession, project: &Project) {
    let two_cycles_frames = 480_000_usize;
    let offline = must_ok(
        render_offline(
            project,
            session.media_bank(),
            session.plugin_factory(),
            Frame::ZERO,
            two_cycles_frames as u64,
        ),
        "2 循环周期离线渲染失败",
    );

    must_ok(
        session.execute(CommandRequest::new(
            "transport.play",
            json!({ "from_tick": 0 }),
        )),
        "启动实时回放失败",
    );
    let mut rt_left = vec![0.0_f32; two_cycles_frames];
    let mut rt_right = vec![0.0_f32; two_cycles_frames];
    let mut offset = 0_usize;
    while offset < two_cycles_frames {
        let end = (offset + DEFAULT_BLOCK_SIZE).min(two_cycles_frames);
        let slice = must_ok(
            StereoSliceMut::new(&mut rt_left[offset..end], &mut rt_right[offset..end]),
            "构造立体声输出切片失败",
        );
        must_ok(session.process_headless_block(slice), "实时无头块渲染失败");
        offset = end;
    }

    assert_stereo_bit_exact(
        "实时两循环与离线渲染",
        &rt_left,
        &rt_right,
        &offline.left,
        &offline.right,
    );
}

#[test]
fn e2e_lanhuacao_batch_render_realtime_parity_and_archive_roundtrip() {
    let fixture_lib = locate_compiled_fixture_lib();
    let scanner_bin = locate_scanner_binary();
    let temp = TempDirGuard::new("lanhuacao");

    let config = RuntimeConfig::headless().with_scanner_config(
        ScannerConfig::new()
            .with_scanner_bin(&scanner_bin)
            .with_timeout(Duration::from_secs(5)),
    );
    let mut session = must_ok(RuntimeSession::new(config.clone()), "初始化运行时会话失败");
    let active_project = build_lanhuacao_project_and_verify_undo_redo(&mut session, &fixture_lib);

    // 确认真实 CLAP 4 帧 PDC 延迟补偿生效。
    let compiled_check = must_ok(
        PreparedSession::compile(
            &active_project,
            session.media_bank(),
            session.plugin_factory(),
        ),
        "校验编译会话失败",
    );
    assert_eq!(compiled_check.total_pdc_latency(), Latency(4));

    let wav_first = temp.path().join("lanhuacao_first.wav");
    let decoded_first = render_and_verify_audio_quality(&mut session, &wav_first);
    verify_realtime_two_cycle_bit_exact_parity(&mut session, &active_project);

    // 保存工程（持久化 CLAP 状态且不污染撤销栈）-> 导出归档 -> 异地导入 -> 逐位一致重渲染。
    let save_dir = temp.path().join("lanhuacao_proj");
    let archive_path = temp.path().join("lanhuacao.aurtrack.zip");
    let restored_dir = temp.path().join("lanhuacao_restored");
    let wav_reloaded = temp.path().join("lanhuacao_reloaded.wav");

    let undo_depth_before_save = session.history_status().undo_depth;
    let rev_before_save = session.revision();
    must_ok(
        session.execute(CommandRequest::new(
            "project.save",
            json!({ "dir": save_dir.to_string_lossy() }),
        )),
        "保存《兰花草》工程失败",
    );
    assert_eq!(session.history_status().undo_depth, undo_depth_before_save);
    assert_eq!(session.revision(), rev_before_save);
    verify_saved_clap_state_persisted(&save_dir);

    must_ok(
        session.execute(CommandRequest::new(
            "project.export_archive",
            json!({ "archive_path": archive_path.to_string_lossy() }),
        )),
        "导出 ZIP 归档失败",
    );
    assert!(archive_path.is_file());

    let mut reloaded_session = must_ok(RuntimeSession::new(config), "创建重载运行时会话失败");
    must_ok(
        reloaded_session.execute(CommandRequest::new(
            "project.import_archive",
            json!({
                "archive_path": archive_path.to_string_lossy(),
                "target_dir": restored_dir.to_string_lossy(),
                "open": true,
            }),
        )),
        "导入 ZIP 归档失败",
    );
    must_ok(
        reloaded_session.execute(CommandRequest::new(
            "render.wav",
            json!({
                "output_path": wav_reloaded.to_string_lossy(),
                "start_tick": 0,
                "end_tick": LOOP_TICKS,
                "analyze": true,
            }),
        )),
        "归档重载后离线渲染失败",
    );
    let decoded_reloaded = must_ok(decode_file(&wav_reloaded), "解码重载渲染 WAV 失败");
    assert_stereo_bit_exact(
        "保存归档重载前后渲染",
        &decoded_first.left,
        &decoded_first.right,
        &decoded_reloaded.left,
        &decoded_reloaded.right,
    );
}

fn verify_media_import_dedup_and_peaks(session: &mut RuntimeSession, temp_dir: &Path) {
    let sample_wav = temp_dir.join("sample_loop.wav");
    let sr = SampleRate::DEFAULT;
    let frames = 9_600_usize;
    let left: Vec<f32> = (0..frames)
        .map(|i| 0.7 * (TAU * 220.0 * i as f32 / sr.as_f32()).sin())
        .collect();
    let right: Vec<f32> = (0..frames)
        .map(|i| 0.35 * (TAU * 440.0 * i as f32 / sr.as_f32()).sin())
        .collect();
    must_ok(
        write_wav_f32(&sample_wav, sr, &left, &right),
        "写出测试立体声素材失败",
    );

    let imp1 = must_ok(
        session.execute(CommandRequest::new(
            "media.import",
            json!({ "source_path": sample_wav.to_string_lossy(), "name": "立体声循环" }),
        )),
        "首次 media.import 失败",
    );
    assert_eq!(imp1.data["deduplicated"], false);
    let asset_id = must_ok(
        AssetId::new(must_some(imp1.data["asset_id"].as_str(), "缺少 asset_id")),
        "解析素材 ID 失败",
    );
    let hash1 = must_some(imp1.data["blake3"].as_str(), "缺少 blake3 哈希").to_owned();

    let imp2 = must_ok(
        session.execute(CommandRequest::new(
            "media.import",
            json!({ "source_path": sample_wav.to_string_lossy() }),
        )),
        "二次 media.import 去重失败",
    );
    assert_eq!(imp2.data["deduplicated"], true);
    assert_eq!(imp2.data["asset_id"], asset_id.as_str());
    assert_eq!(imp2.data["blake3"], hash1);

    let tile = must_ok(
        session.waveform_peaks(&asset_id, 1, 0, 32),
        "读取波形瓦片失败",
    );
    assert_eq!(tile.samples_per_bin, 256);
    assert_ne!(tile.min_left, [] as [f32; 0]);
    assert!(tile.max_left.iter().any(|&v| v > 0.5));
    assert!(tile.max_right.iter().any(|&v| v > 0.2));
}

fn verify_plugin_scan_and_inspect(
    session: &mut RuntimeSession,
    plugin_dir: &Path,
    fixture_clap: &Path,
) {
    let scan = must_ok(
        session.execute(CommandRequest::new(
            "plugin.scan",
            json!({ "search_paths": [plugin_dir.to_string_lossy()] }),
        )),
        "执行 plugin.scan 失败",
    );
    let plugins = must_some(scan.data["plugins"].as_array(), "扫描结果缺少 plugins 数组");
    assert_eq!(plugins.len(), 2, "夹具目录应发现 gain 与 synth 两个插件");
    assert!(plugins.iter().any(|p| p["id"] == CLAP_GAIN_ID));
    assert!(plugins.iter().any(|p| p["id"] == CLAP_SYNTH_ID));

    let inspect = must_ok(
        session.execute(CommandRequest::new(
            "plugin.inspect",
            json!({
                "plugin_path": fixture_clap.to_string_lossy(),
                "plugin_id": CLAP_GAIN_ID,
            }),
        )),
        "执行 plugin.inspect 失败",
    );
    assert_eq!(inspect.data["plugin"]["id"], CLAP_GAIN_ID);
    assert_eq!(inspect.data["capabilities"]["latency"], 4);
    assert_eq!(inspect.data["capabilities"]["has_state"], true);
    let cap_params = must_some(
        inspect.data["capabilities"]["parameters"].as_array(),
        "内省结果缺少 parameters 数组",
    );
    assert_eq!(cap_params.len(), 1);
    assert_eq!(cap_params[0]["key"], "gain");
}

#[test]
fn e2e_media_import_dedup_and_plugin_scan_inspect_commands() {
    let fixture_lib = locate_compiled_fixture_lib();
    let scanner_bin = locate_scanner_binary();
    let temp = TempDirGuard::new("media_plugins");

    let plugin_dir = temp.path().join("plugins");
    must_ok(fs::create_dir_all(&plugin_dir), "创建插件测试目录失败");
    let fixture_clap = plugin_dir.join("aurtrack_fixture.clap");
    must_ok(
        fs::copy(&fixture_lib, &fixture_clap),
        "复制夹具动态库为 .clap 失败",
    );

    let config = RuntimeConfig::headless().with_scanner_config(
        ScannerConfig::new()
            .with_scanner_bin(&scanner_bin)
            .with_timeout(Duration::from_secs(5)),
    );
    let mut session = must_ok(RuntimeSession::new(config), "创建运行时会话失败");
    must_ok(
        session.execute(CommandRequest::new(
            "project.create",
            json!({ "name": "MediaAndPluginE2E" }),
        )),
        "创建工程失败",
    );
    let project_dir = temp.path().join("proj");
    must_ok(
        session.execute(CommandRequest::new(
            "project.save",
            json!({ "dir": project_dir.to_string_lossy() }),
        )),
        "初始化工程目录失败",
    );

    verify_media_import_dedup_and_peaks(&mut session, temp.path());
    verify_plugin_scan_and_inspect(&mut session, &plugin_dir, &fixture_clap);
}
