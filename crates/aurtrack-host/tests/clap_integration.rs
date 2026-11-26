//! `aurtrack-host` 端到端集成测试：使用仓内真实 CLAP 测试夹具 `aurtrack-clap-fixture`
//! 验证独立进程防崩扫描、延迟查询、立体声效果器参数自动化、活跃实例状态存取与乐器闭环。

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, Frame, Latency, MidiPitch, NoteEvent,
    ParamEvent, ProcessContext, SampleRate, StereoBlock, Tempo, Velocity,
};
use aurtrack_host::{
    ClapPluginConfig, ClapPluginProcessor, PluginKind, ScannerConfig, default_plugin_directory,
    inspect_plugin_in_process, scan_directory_with_config, scan_plugin_isolated_with_config,
};

const GAIN_ID: &str = "dev.aurtrack.fixture.gain";
const SYNTH_ID: &str = "dev.aurtrack.fixture.synth";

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

fn fixture_library_filename() -> &'static str {
    if cfg!(target_os = "windows") {
        "aurtrack_clap_fixture.dll"
    } else if cfg!(target_os = "macos") {
        "libaurtrack_clap_fixture.dylib"
    } else {
        "libaurtrack_clap_fixture.so"
    }
}

fn scanner_binary_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_aurtrack-plugin-scanner"))
}

/// 定位已编译的 `aurtrack-clap-fixture` 动态库；找不到时明确 panic，绝不静默跳过测试。
fn locate_compiled_fixture_lib() -> PathBuf {
    if let Some(explicit) = std::env::var_os("AURTRACK_CLAP_FIXTURE_PATH") {
        let path = PathBuf::from(explicit);
        assert!(
            path.is_file(),
            "环境变量 AURTRACK_CLAP_FIXTURE_PATH 指向的文件不存在：{}",
            path.display()
        );
        return path;
    }

    let file_name = fixture_library_filename();
    let scanner_bin = scanner_binary_path();
    let mut candidates = Vec::new();
    if let Some(target_profile_dir) = scanner_bin.parent() {
        candidates.push(target_profile_dir.join(file_name));
        candidates.push(target_profile_dir.join("deps").join(file_name));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(exe_dir.join(file_name));
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join(file_name));
        }
    }

    for candidate in &candidates {
        if candidate.is_file() {
            return candidate.clone();
        }
    }

    panic!(
        "未找到已编译的 CLAP 测试夹具动态库 `{file_name}`（已查找：{candidates:?}）。\
         请先运行 `cargo build -p aurtrack-clap-fixture` 再执行集成测试！"
    );
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-host-{prefix}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建临时测试目录失败");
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

fn copy_fixture_as_clap(dir: &Path, filename: &str) -> PathBuf {
    let source = locate_compiled_fixture_lib();
    let dest = dir.join(filename);
    must_ok(fs::copy(&source, &dest), "复制夹具动态库为 .clap 失败");
    dest
}

#[test]
fn isolated_scanner_discovers_fixture_plugins_and_survives_corrupt_file() {
    let temp_dir = TempDirGuard::new("scan");
    let fixture_clap = copy_fixture_as_clap(temp_dir.path(), "aurtrack_fixture.clap");
    let corrupt_clap = temp_dir.path().join("broken_plugin.clap");
    must_ok(
        fs::write(&corrupt_clap, b"not-a-valid-clap-binary-12345"),
        "写入损坏插件测试文件失败",
    );

    let config = ScannerConfig::new()
        .with_scanner_bin(scanner_binary_path())
        .with_timeout(Duration::from_secs(5));

    let single = must_ok(
        scan_plugin_isolated_with_config(&fixture_clap, &config),
        "独立进程扫描夹具失败",
    );
    assert_eq!(single.len(), 2);

    let report = must_ok(
        scan_directory_with_config(temp_dir.path(), &config),
        "目录隔离扫描失败",
    );
    assert_eq!(
        report.plugins.len(),
        2,
        "应发现增益效果器与正弦波乐器两个插件"
    );
    assert_eq!(
        report.failures.len(),
        1,
        "损坏的 .clap 应记录失败而非拖垮扫描"
    );
    assert!(report.failures[0].path.contains("broken_plugin.clap"));

    let gain = must_some(
        report.plugins.iter().find(|item| item.id == GAIN_ID),
        "缺少 dev.aurtrack.fixture.gain 描述符",
    );
    assert_eq!(gain.kind, PluginKind::AudioEffect);

    let synth = must_some(
        report.plugins.iter().find(|item| item.id == SYNTH_ID),
        "缺少 dev.aurtrack.fixture.synth 描述符",
    );
    assert_eq!(synth.kind, PluginKind::Instrument);
}

#[test]
fn inspect_plugin_reports_ports_params_latency_and_state() {
    let fixture_lib = locate_compiled_fixture_lib();

    let gain_caps = must_ok(
        inspect_plugin_in_process(&fixture_lib, GAIN_ID),
        "内省增益夹具失败",
    );
    assert!(gain_caps.has_state);
    assert_eq!(gain_caps.latency, Latency(4));
    assert_eq!(gain_caps.audio_inputs.len(), 1);
    assert_eq!(gain_caps.audio_inputs[0].channel_count, 2);
    assert_eq!(gain_caps.audio_outputs.len(), 1);
    assert_eq!(gain_caps.audio_outputs[0].channel_count, 2);
    assert_eq!(gain_caps.parameters.len(), 1);
    assert_eq!(gain_caps.parameters[0].key, "gain");
    assert!((gain_caps.parameters[0].min - 0.0).abs() < 1e-9);
    assert!((gain_caps.parameters[0].max - 2.0).abs() < 1e-9);
    assert!((gain_caps.parameters[0].default - 1.0).abs() < 1e-9);

    let synth_caps = must_ok(
        inspect_plugin_in_process(&fixture_lib, SYNTH_ID),
        "内省乐器夹具失败",
    );
    assert!(synth_caps.has_state);
    assert_eq!(synth_caps.audio_inputs, []);
    assert_eq!(synth_caps.audio_outputs.len(), 1);
    assert_eq!(synth_caps.audio_outputs[0].channel_count, 2);
    assert_eq!(synth_caps.note_inputs.len(), 1);
    assert!(synth_caps.note_inputs[0].supports_clap);
}

#[test]
fn gain_effect_latency_and_sample_accurate_param_automation() {
    let fixture_lib = locate_compiled_fixture_lib();
    let mut processor = must_ok(
        ClapPluginProcessor::load(ClapPluginConfig::new(&fixture_lib, GAIN_ID)),
        "加载增益效果器失败",
    );

    assert!(processor.has_audio_input());
    assert!(processor.has_state());
    assert_eq!(processor.latency(), Latency(4));
    assert_eq!(processor.parameters().len(), 1);
    let gain_param_id = processor.parameters()[0].id;

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    input.left_mut().fill(0.5);
    input.right_mut().fill(-0.25);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(16, 16);

    // 第 1 块：验证真实 4 帧延迟响应与默认 1.0 增益。
    let ctx0 = ProcessContext::new(
        SampleRate::DEFAULT,
        DEFAULT_BLOCK_SIZE,
        Frame(0),
        Tempo::DEFAULT,
        true,
    );
    must_ok(
        processor.process(&ctx0, input.as_slice(), output.as_slice_mut(), &events),
        "增益块 0 处理失败",
    );
    for idx in 0..4 {
        assert!((output.left()[idx]).abs() < 1e-6);
        assert!((output.right()[idx]).abs() < 1e-6);
    }
    for idx in 4..DEFAULT_BLOCK_SIZE {
        assert!((output.left()[idx] - 0.5).abs() < 1e-6);
        assert!((output.right()[idx] + 0.25).abs() < 1e-6);
    }

    // 第 2 块：在采样偏移 16 处精确切换增益为 0.5。
    events.clear();
    assert!(events.push_param(ParamEvent::new(16, gain_param_id, 0.5)));
    let ctx1 = ProcessContext::new(
        SampleRate::DEFAULT,
        DEFAULT_BLOCK_SIZE,
        Frame(DEFAULT_BLOCK_SIZE as i64),
        Tempo::DEFAULT,
        true,
    );
    must_ok(
        processor.process(&ctx1, input.as_slice(), output.as_slice_mut(), &events),
        "增益块 1 参数自动化失败",
    );
    for idx in 0..16 {
        assert!((output.left()[idx] - 0.5).abs() < 1e-6);
        assert!((output.right()[idx] + 0.25).abs() < 1e-6);
    }
    for idx in 16..DEFAULT_BLOCK_SIZE {
        assert!((output.left()[idx] - 0.25).abs() < 1e-6);
        assert!((output.right()[idx] + 0.125).abs() < 1e-6);
    }
}

#[test]
fn gain_effect_live_state_roundtrip_reset_and_reconfigure() {
    let fixture_lib = locate_compiled_fixture_lib();
    let mut processor = must_ok(
        ClapPluginProcessor::load(ClapPluginConfig::new(&fixture_lib, GAIN_ID)),
        "加载增益效果器失败",
    );
    let gain_param_id = processor.parameters()[0].id;

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    input.left_mut().fill(0.5);
    input.right_mut().fill(-0.25);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(16, 16);
    let ctx = ProcessContext::new(
        SampleRate::DEFAULT,
        DEFAULT_BLOCK_SIZE,
        Frame(0),
        Tempo::DEFAULT,
        true,
    );

    // 先把活跃实例的增益调到 0.5，再直接从活跃实例保存状态（而非磁盘上的默认 1.0）。
    assert!(events.push_param(ParamEvent::new(0, gain_param_id, 0.5)));
    must_ok(
        processor.process(&ctx, input.as_slice(), output.as_slice_mut(), &events),
        "设置增益 0.5 失败",
    );
    let saved_b64 = must_some(
        must_ok(
            processor.save_state_base64(),
            "保存活跃实例 Base64 状态失败",
        ),
        "增益夹具必须返回非空状态",
    );
    let saved_bytes = must_some(
        must_ok(processor.save_state(), "保存活跃实例原始状态失败"),
        "增益夹具必须返回原始状态字节",
    );

    // 改写增益为 1.5 并验证输出变化，同时确认损坏状态被安全拒绝。
    events.clear();
    assert!(events.push_param(ParamEvent::new(0, gain_param_id, 1.5)));
    must_ok(
        processor.process(&ctx, input.as_slice(), output.as_slice_mut(), &events),
        "增益改写 1.5 处理失败",
    );
    assert!((output.left()[10] - 0.75).abs() < 1e-6);
    assert!((output.right()[10] + 0.375).abs() < 1e-6);
    assert!(processor.load_state(b"corrupt").is_err());

    // 在当前活跃实例恢复保存的 Base64 状态，验证增益回到 0.5。
    must_ok(
        processor.load_state_base64(&saved_b64),
        "恢复活跃实例状态失败",
    );
    let live_val = must_some(
        must_ok(
            processor.get_parameter_value(gain_param_id),
            "读取实时参数值失败",
        ),
        "增益参数值应存在",
    );
    assert!((live_val - 0.5).abs() < 1e-9);

    events.clear();
    must_ok(
        processor.process(&ctx, input.as_slice(), output.as_slice_mut(), &events),
        "恢复状态后处理失败",
    );
    assert!((output.left()[10] - 0.25).abs() < 1e-6);
    assert!((output.right()[10] + 0.125).abs() < 1e-6);

    // 验证新实例通过 `initial_state` 立刻继承 0.5 增益。
    let mut restored = must_ok(
        ClapPluginProcessor::load(
            ClapPluginConfig::new(&fixture_lib, GAIN_ID).with_initial_state(saved_bytes),
        ),
        "使用初始状态加载增益实例失败",
    );
    must_ok(
        restored.process(&ctx, input.as_slice(), output.as_slice_mut(), &events),
        "初始状态实例处理失败",
    );
    assert!((output.left()[8] - 0.25).abs() < 1e-6);

    // 验证 `reset()` 清空 4 帧延迟环缓冲与 `prepare()` 动态切换采样率/块长。
    processor.reset();
    must_ok(
        processor.process(&ctx, input.as_slice(), output.as_slice_mut(), &events),
        "reset 后处理失败",
    );
    for idx in 0..4 {
        assert!((output.left()[idx]).abs() < 1e-6);
    }

    let rate_44k = must_ok(SampleRate::new(44_100), "构造 44.1 kHz 采样率失败");
    must_ok(processor.prepare(rate_44k, 128), "动态重配采样率与块长失败");
    let mut big_in = StereoBlock::with_capacity(128);
    big_in.left_mut().fill(0.4);
    big_in.right_mut().fill(-0.4);
    let mut big_out = StereoBlock::with_capacity(128);
    let big_ctx = ProcessContext::new(rate_44k, 128, Frame(0), Tempo::DEFAULT, true);
    must_ok(
        processor.process(&big_ctx, big_in.as_slice(), big_out.as_slice_mut(), &events),
        "重配后 128 帧块处理失败",
    );
    assert!((big_out.left()[10] - 0.2).abs() < 1e-6);
}

#[test]
fn synth_instrument_note_events_and_cross_thread_bit_exact_determinism() {
    let fixture_lib = locate_compiled_fixture_lib();
    let mut synth_a = must_ok(
        ClapPluginProcessor::load(ClapPluginConfig::new(&fixture_lib, SYNTH_ID)),
        "加载合成器乐器 A 失败",
    );
    let synth_b = must_ok(
        ClapPluginProcessor::load(ClapPluginConfig::new(&fixture_lib, SYNTH_ID)),
        "加载合成器乐器 B 失败",
    );

    assert!(!synth_a.has_audio_input());
    assert!(synth_a.has_note_input());

    let empty_in = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_a = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(16, 16);
    assert!(events.push_note(NoteEvent::NoteOn {
        sample_offset: 16,
        note_id: 7,
        pitch: MidiPitch::A4,
        velocity: Velocity::new(1.0),
    }));
    assert!(events.push_note(NoteEvent::NoteOff {
        sample_offset: 48,
        note_id: 7,
        pitch: MidiPitch::A4,
    }));

    let ctx = ProcessContext::new(
        SampleRate::DEFAULT,
        DEFAULT_BLOCK_SIZE,
        Frame(0),
        Tempo::DEFAULT,
        true,
    );
    must_ok(
        synth_a.process(&ctx, empty_in.as_slice(), out_a.as_slice_mut(), &events),
        "合成器 A 块处理失败",
    );

    // 采样精确验证：0..16 静音、17..48 有正弦波能量、48..64 立即归零。
    for idx in 0..16 {
        assert_eq!(out_a.left()[idx], 0.0);
        assert_eq!(out_a.right()[idx], 0.0);
    }
    let active_peak = out_a.left()[16..48]
        .iter()
        .fold(0.0_f32, |acc, &sample| acc.max(sample.abs()));
    assert!(
        active_peak > 0.4,
        "NoteOn 区间应产生明显正弦波，实测峰值 {active_peak}"
    );
    for idx in 16..48 {
        assert_eq!(out_a.left()[idx].to_bits(), out_a.right()[idx].to_bits());
    }
    for idx in 48..DEFAULT_BLOCK_SIZE {
        assert_eq!(out_a.left()[idx], 0.0);
        assert_eq!(out_a.right()[idx], 0.0);
    }

    // 验证跨线程 Send 与逐位确定性一致（模拟实时音频线程 vs 离线渲染线程）。
    let events_for_thread = events.clone();
    let handle = std::thread::spawn(move || {
        let mut synth = synth_b;
        let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
        let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
        must_ok(
            synth.process(
                &ctx,
                input.as_slice(),
                output.as_slice_mut(),
                &events_for_thread,
            ),
            "工作线程合成器 B 处理失败",
        );
        (output.left().to_vec(), output.right().to_vec())
    });
    let Ok((thread_l, thread_r)) = handle.join() else {
        panic!("合成器工作线程异常 panic");
    };
    for idx in 0..DEFAULT_BLOCK_SIZE {
        assert_eq!(out_a.left()[idx].to_bits(), thread_l[idx].to_bits());
        assert_eq!(out_a.right()[idx].to_bits(), thread_r[idx].to_bits());
    }

    // 验证 AllNotesOff（CLAP NoteChoke）能在块内采样精确消音。
    events.clear();
    assert!(events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 99,
        pitch: MidiPitch::C4,
        velocity: Velocity::new(0.9),
    }));
    assert!(events.push_note(NoteEvent::AllNotesOff { sample_offset: 20 }));
    must_ok(
        synth_a.process(&ctx, empty_in.as_slice(), out_a.as_slice_mut(), &events),
        "AllNotesOff 处理失败",
    );
    let before_choke_peak = out_a.left()[1..20]
        .iter()
        .fold(0.0_f32, |acc, &sample| acc.max(sample.abs()));
    assert!(before_choke_peak > 0.2);
    for idx in 20..DEFAULT_BLOCK_SIZE {
        assert_eq!(out_a.left()[idx], 0.0);
        assert_eq!(out_a.right()[idx], 0.0);
    }
}

#[test]
fn default_plugin_directory_is_cross_platform_and_ends_with_plugins() {
    let dir = must_some(default_plugin_directory(), "默认插件目录不应为空");
    assert_eq!(
        dir.file_name().and_then(|name| name.to_str()),
        Some("plugins")
    );
}
