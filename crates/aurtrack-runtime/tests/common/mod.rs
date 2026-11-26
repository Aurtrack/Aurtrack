//! 端到端测试共享辅助：夹具/扫描器定位、临时目录守卫、《兰花草》谱面数据与位级对比工具。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_doc::{DeviceSlot, load_folder};
use aurtrack_graph::{PRESET_FX_DELAY, PRESET_PIANO_TRANSPARENT, PRESET_SYNTH_BASIC};
use aurtrack_host::decode_state;
use serde_json::{Value, json};

pub(crate) const CLAP_GAIN_ID: &str = "dev.aurtrack.fixture.gain";
pub(crate) const CLAP_SYNTH_ID: &str = "dev.aurtrack.fixture.synth";
pub(crate) const CLAP_GAIN_VALUE: f64 = 0.85;
pub(crate) const LOOP_TICKS: i64 = 9_600; // 120 BPM 下 5.0 秒 = 9600 ticks
const TICKS_PER_SECOND_120_BPM: f64 = 1_920.0;
const STACCATO_GAP_SECS: f64 = 0.02;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{context}：{error}"),
    }
}

pub(crate) fn must_some<T>(option: Option<T>, context: &str) -> T {
    match option {
        Some(value) => value,
        None => panic!("{context}"),
    }
}

#[derive(Debug)]
pub(crate) struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    pub(crate) fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-e2e-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建端到端临时目录失败");
        Self { path: dir }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

fn scanner_binary_filename() -> &'static str {
    if cfg!(target_os = "windows") {
        "aurtrack-plugin-scanner.exe"
    } else {
        "aurtrack-plugin-scanner"
    }
}

fn target_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            dirs.push(ancestor.to_path_buf());
            dirs.push(ancestor.join("deps"));
            if ancestor.file_name().is_some_and(|name| name == "target") {
                for profile in ["debug", "release"] {
                    dirs.push(ancestor.join(profile));
                    dirs.push(ancestor.join(profile).join("deps"));
                }
                break;
            }
        }
    }
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let base = PathBuf::from(target_dir);
        for profile in ["debug", "release"] {
            dirs.push(base.join(profile));
            dirs.push(base.join(profile).join("deps"));
        }
    }
    if let Some(workspace_root) = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
    {
        let target = workspace_root.join("target");
        for profile in ["debug", "release"] {
            dirs.push(target.join(profile));
            dirs.push(target.join(profile).join("deps"));
        }
    }
    dirs
}

/// 定位已编译的真实 CLAP 测试夹具动态库；缺失时立即 panic，绝不静默跳过测试。
pub(crate) fn locate_compiled_fixture_lib() -> PathBuf {
    if let Some(explicit) = std::env::var_os("AURTRACK_CLAP_FIXTURE_PATH") {
        let path = PathBuf::from(explicit);
        assert!(
            path.is_file(),
            "环境变量 AURTRACK_CLAP_FIXTURE_PATH 指向的夹具文件不存在：{}",
            path.display()
        );
        return path;
    }

    let file_name = fixture_library_filename();
    let candidates: Vec<PathBuf> = target_search_dirs()
        .into_iter()
        .map(|dir| dir.join(file_name))
        .collect();
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return found.clone();
    }

    panic!(
        "未找到已编译的 CLAP 测试夹具动态库 `{file_name}`（已查找：{candidates:?}）。\
         请先运行 `cargo build -p aurtrack-clap-fixture` 再执行端到端测试！"
    );
}

/// 定位独立防崩插件扫描器二进制；缺失时立即 panic，绝不静默跳过测试。
pub(crate) fn locate_scanner_binary() -> PathBuf {
    if let Some(explicit) = std::env::var_os("AURTRACK_PLUGIN_SCANNER_BIN") {
        let path = PathBuf::from(explicit);
        assert!(
            path.is_file(),
            "环境变量 AURTRACK_PLUGIN_SCANNER_BIN 指向的扫描器不存在：{}",
            path.display()
        );
        return path;
    }

    let bin_name = scanner_binary_filename();
    let candidates: Vec<PathBuf> = target_search_dirs()
        .into_iter()
        .map(|dir| dir.join(bin_name))
        .collect();
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return found.clone();
    }

    panic!(
        "未找到独立扫描器可执行文件 `{bin_name}`（已查找：{candidates:?}）。\
         请先运行 `cargo build -p aurtrack-host --bin aurtrack-plugin-scanner` 再执行端到端测试！"
    );
}

fn build_phrase_notes(items: &[(u8, f64)], base_secs: f64, velocity: f32) -> (Vec<Value>, f64) {
    let mut notes = Vec::with_capacity(items.len());
    let mut cursor = base_secs;
    for &(pitch, span) in items {
        let start_tick = (cursor * TICKS_PER_SECOND_120_BPM).round() as i64;
        let dur_tick = ((span - STACCATO_GAP_SECS) * TICKS_PER_SECOND_120_BPM).round() as i64;
        notes.push(json!({
            "pitch": pitch,
            "start": start_tick,
            "duration": dur_tick.max(1),
            "velocity": velocity,
        }));
        cursor += span;
    }
    (notes, cursor)
}

/// 精确还原 `d:\Aurtrack\lanhuacao.py` 的 22 音旋律与 4 音低音（960 PPQ @ 120 BPM）。
pub(crate) fn lanhuacao_score_notes() -> (Vec<Value>, Vec<Value>) {
    // 上句：我从山中来，带着兰花草（1=C4=60）
    let (mut melody, end_upper) = build_phrase_notes(
        &[
            (69, 0.20),
            (64, 0.20),
            (64, 0.20),
            (64, 0.20),
            (64, 0.35),
            (62, 0.20),
            (60, 0.20),
            (62, 0.20),
            (60, 0.20),
            (71, 0.55),
        ],
        0.0,
        0.9,
    );
    // 下句：种在小园中，希望花开早
    let (lower, end_total) = build_phrase_notes(
        &[
            (69, 0.16),
            (69, 0.16),
            (69, 0.16),
            (69, 0.16),
            (69, 0.16),
            (69, 0.18),
            (67, 0.18),
            (64, 0.18),
            (67, 0.18),
            (67, 0.38),
            (66, 0.12),
            (64, 0.48),
        ],
        end_upper,
        0.9,
    );
    melody.extend(lower);
    assert!((end_total - 5.0).abs() < 1e-9, "旋律总长应精确等于 5.0 秒");
    assert_eq!(melody.len(), 22, "《兰花草》旋律应精确包含 22 个音符");

    // 低音：C3 - G2 - C3 - G2
    let (bass, _) =
        build_phrase_notes(&[(48, 1.25), (43, 1.25), (48, 1.25), (43, 1.23)], 0.0, 0.66);
    assert_eq!(bass.len(), 4, "《兰花草》低音应精确包含 4 个音符");
    (melody, bass)
}

/// 组装《兰花草》完整原子 `transaction.batch` 指令序列（双轨 + 4 设备 + 双片段 + 26 音符）。
pub(crate) fn build_lanhuacao_batch_commands(fixture_path: &Path) -> Vec<Value> {
    let (melody_notes, bass_notes) = lanhuacao_score_notes();
    vec![
        json!({
            "cmd": "project.update",
            "args": { "loop_enabled": true, "loop_start": 0, "loop_end": LOOP_TICKS },
        }),
        json!({
            "cmd": "track.create",
            "args": {
                "id": "trk-melody",
                "name": "旋律",
                "kind": "midi",
                "mixer": { "gain": 0.68, "pan": -0.2 },
            },
        }),
        json!({
            "cmd": "track.create",
            "args": {
                "id": "trk-bass",
                "name": "低音",
                "kind": "midi",
                "mixer": { "gain": 0.52, "pan": 0.25 },
            },
        }),
        json!({
            "cmd": "device.add_group",
            "args": {
                "id": "nde-piano",
                "track_id": "trk-melody",
                "group_id": PRESET_PIANO_TRANSPARENT,
            },
        }),
        json!({
            "cmd": "device.add_group",
            "args": {
                "id": "nde-delay",
                "track_id": "trk-melody",
                "group_id": PRESET_FX_DELAY,
            },
        }),
        json!({
            "cmd": "device.add_group",
            "args": {
                "id": "nde-synth",
                "track_id": "trk-bass",
                "group_id": PRESET_SYNTH_BASIC,
            },
        }),
        json!({
            "cmd": "device.add_clap",
            "args": {
                "id": "nde-clap-gain",
                "track_id": "trk-bass",
                "plugin_id": CLAP_GAIN_ID,
                "plugin_path": fixture_path.to_string_lossy(),
                "name": "Aurtrack Fixture Gain",
                "params": { "0": CLAP_GAIN_VALUE },
            },
        }),
        json!({
            "cmd": "clip.create",
            "args": {
                "id": "clp-melody",
                "track_id": "trk-melody",
                "name": "兰花草旋律",
                "start": 0,
                "duration": LOOP_TICKS,
            },
        }),
        json!({
            "cmd": "clip.create",
            "args": {
                "id": "clp-bass",
                "track_id": "trk-bass",
                "name": "兰花草低音",
                "start": 0,
                "duration": LOOP_TICKS,
            },
        }),
        json!({
            "cmd": "note.add",
            "args": {
                "track_id": "trk-melody",
                "clip_id": "clp-melody",
                "notes": melody_notes,
            },
        }),
        json!({
            "cmd": "note.add",
            "args": {
                "track_id": "trk-bass",
                "clip_id": "clp-bass",
                "notes": bass_notes,
            },
        }),
    ]
}

pub(crate) fn assert_stereo_bit_exact(
    label: &str,
    left_a: &[f32],
    right_a: &[f32],
    left_b: &[f32],
    right_b: &[f32],
) {
    assert_eq!(left_a.len(), left_b.len(), "{label}：左声道帧数不一致");
    assert_eq!(right_a.len(), right_b.len(), "{label}：右声道帧数不一致");
    for idx in 0..left_a.len() {
        assert_eq!(
            left_a[idx].to_bits(),
            left_b[idx].to_bits(),
            "{label}：左声道第 {idx} 帧位级不一致（{} vs {}）",
            left_a[idx],
            left_b[idx]
        );
        assert_eq!(
            right_a[idx].to_bits(),
            right_b[idx].to_bits(),
            "{label}：右声道第 {idx} 帧位级不一致（{} vs {}）",
            right_a[idx],
            right_b[idx]
        );
    }
}

pub(crate) fn verify_saved_clap_state_persisted(project_dir: &Path) {
    let disk_project = must_ok(load_folder(project_dir), "读取已保存的 project.json 失败");
    let clap_slot = disk_project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .find(|slot| slot.id().as_str() == "nde-clap-gain");
    let Some(DeviceSlot::ClapPlugin { state_base64, .. }) = clap_slot else {
        panic!("已保存工程中缺少 CLAP 设备槽 nde-clap-gain");
    };
    let encoded = must_some(
        state_base64.as_deref(),
        "project.save 必须持久化规范 CLAP Base64 状态",
    );
    let raw = must_ok(decode_state(encoded), "解码持久化 CLAP 状态失败");
    assert_eq!(&raw[0..4], b"ATFG", "CLAP 夹具状态魔数应为 ATFG");
    let saved_gain = f64::from_le_bytes([
        raw[8], raw[9], raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
    ]);
    assert!(
        (saved_gain - CLAP_GAIN_VALUE).abs() < 1e-12,
        "持久化 CLAP 增益状态应为 {CLAP_GAIN_VALUE}，实测 {saved_gain}"
    );
}
