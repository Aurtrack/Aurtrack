//! Milestone 7 运行时回归测试：音频倒放/变速保调、外部侧链闪避与速度/拍号映射全链路同步。

use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{Frame, SampleRate, Tick};
use aurtrack_graph::{PRESET_FX_SIDECHAIN_COMPRESSOR, PRESET_SYNTH_BASIC};
use aurtrack_media::{decode_file, write_wav_f32};
use serde_json::{Value, json};

use crate::{RuntimeConfig, RuntimeSession};

static M7_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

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

fn new_session(name: &str, tempo: f64) -> RuntimeSession {
    let mut session = must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建无头运行时会话失败",
    );
    exec(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({
            "name": name,
            "sample_rate": 48_000,
            "tempo": tempo,
            "length_bars": 4
        }),
    );
    session
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let seq = M7_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-rt-m7-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建 M7 临时测试目录失败");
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

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .fold(0.0_f32, |acc, (&x, &y)| acc.max((x - y).abs()))
}

fn import_generated_wav(
    session: &mut RuntimeSession,
    path: &Path,
    left: &[f32],
    right: &[f32],
) -> String {
    must_ok(
        write_wav_f32(path, SampleRate::DEFAULT, left, right),
        "写出测试源 WAV 失败",
    );
    let resp = exec(
        session,
        cmd_ids::MEDIA_IMPORT,
        json!({ "source_path": pstr(path) }),
    );
    must_some(resp.data["asset_id"].as_str(), "media.import 缺少 asset_id").to_owned()
}

#[test]
fn m7_1_clip_update_reverse_rate_pitch_and_preserve_pitch_render_distinct_audio() {
    let temp = TempDirGuard::new("clip-stretch");
    let mut session = new_session("M7ClipStretch", 120.0);

    // 构造 0.5 秒（24000 帧 = 960 ticks @ 120 BPM）带渐强包络的 440 Hz 正弦素材，正放与倒放差异显著。
    let frames = 24_000_usize;
    let sr = SampleRate::DEFAULT.as_f64();
    let left: Vec<f32> = (0..frames)
        .map(|i| {
            let env = 0.1 + 0.8 * (i as f64 / frames as f64);
            (env * (TAU * 440.0 * i as f64 / sr).sin()) as f32
        })
        .collect();
    let right: Vec<f32> = (0..frames)
        .map(|i| {
            let env = 0.1 + 0.8 * (i as f64 / frames as f64);
            (env * (TAU * 440.0 * i as f64 / sr).cos()) as f32
        })
        .collect();
    let asset_id = import_generated_wav(
        &mut session,
        &temp.path().join("ramp_sine.wav"),
        &left,
        &right,
    );

    exec(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-a", "name": "Audio", "kind": "audio" }),
    );
    exec(
        &mut session,
        cmd_ids::CLIP_CREATE,
        json!({
            "id": "clp-a",
            "track_id": "trk-a",
            "name": "Tone",
            "start": 0,
            "duration": 960,
            "asset_id": asset_id
        }),
    );

    let wav_base = temp.path().join("base.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_base), "start_tick": 0, "end_tick": 960, "bit_depth": "f32" }),
    );
    let base = must_ok(decode_file(&wav_base), "解码基线 WAV 失败");
    assert_eq!(base.frames(), frames);
    assert!(rms(&base.left[18_000..23_000]) > rms(&base.left[1_000..6_000]) * 2.0);

    // 1. 启用 reversed = true：包络前后反转，头部响度显著高于尾部。
    exec(
        &mut session,
        cmd_ids::CLIP_UPDATE,
        json!({ "track_id": "trk-a", "clip_id": "clp-a", "reversed": true }),
    );
    let wav_rev = temp.path().join("reversed.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_rev), "start_tick": 0, "end_tick": 960, "bit_depth": "f32" }),
    );
    let rev = must_ok(decode_file(&wav_rev), "解码倒放 WAV 失败");
    assert!(rms(&rev.left[1_000..6_000]) > rms(&rev.left[18_000..23_000]) * 2.0);
    assert!(max_abs_diff(&base.left, &rev.left) > 0.3);

    // 2. 切换 playback_rate = 2.0（preserve_pitch = false）：时长减半，后半段静音。
    exec(
        &mut session,
        cmd_ids::CLIP_UPDATE,
        json!({
            "track_id": "trk-a",
            "clip_id": "clp-a",
            "reversed": false,
            "playback_rate": 2.0,
            "pitch_semitones": 0.0,
            "preserve_pitch": false
        }),
    );
    let wav_fast = temp.path().join("fast_2x.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_fast), "start_tick": 0, "end_tick": 960, "bit_depth": "f32" }),
    );
    let fast = must_ok(decode_file(&wav_fast), "解码 2x WAV 失败");
    assert!(rms(&fast.left[2_000..10_000]) > 0.2);
    assert!(rms(&fast.left[13_000..23_000]) < 1e-4);
    assert!(max_abs_diff(&base.left, &fast.left) > 0.3);

    // 3. 启用 preserve_pitch = true + pitch_semitones = 12.0：保持全长输出且波形与基线不同。
    exec(
        &mut session,
        cmd_ids::CLIP_UPDATE,
        json!({
            "track_id": "trk-a",
            "clip_id": "clp-a",
            "playback_rate": 1.0,
            "pitch_semitones": 12.0,
            "preserve_pitch": true
        }),
    );
    let wav_pitch = temp.path().join("pitch_oct.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_pitch), "start_tick": 0, "end_tick": 960, "bit_depth": "f32" }),
    );
    let pitched = must_ok(decode_file(&wav_pitch), "解码保调移调 WAV 失败");
    assert!(rms(&pitched.left[18_000..23_000]) > 0.2);
    assert!(max_abs_diff(&base.left, &pitched.left) > 0.25);
}

fn seed_sidechain_scene(session: &mut RuntimeSession, dir: &Path) {
    let sr = SampleRate::DEFAULT.as_f64();
    let pad_l: Vec<f32> = (0..48_000)
        .map(|i| (0.5 * (TAU * 220.0 * i as f64 / sr).sin()) as f32)
        .collect();
    let pad_r: Vec<f32> = (0..48_000)
        .map(|i| (0.5 * (TAU * 330.0 * i as f64 / sr).cos()) as f32)
        .collect();
    let ast_pad = import_generated_wav(session, &dir.join("pad.wav"), &pad_l, &pad_r);
    let kick = vec![1.0_f32; 9_600];
    let ast_kick = import_generated_wav(session, &dir.join("kick.wav"), &kick, &kick);

    // Track A 为推子前幽灵底鼓（静音且推子归零，避免串音至主总线），Track B 挂载侧链压缩器。
    exec(
        session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-a", "name": "GhostKick", "kind": "audio" }),
    );
    exec(
        session,
        cmd_ids::TRACK_UPDATE,
        json!({ "track_id": "trk-a", "gain": 0.0, "muted": true }),
    );
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({
            "id": "clp-kick",
            "track_id": "trk-a",
            "name": "Kick",
            "start": 0,
            "duration": 384,
            "asset_id": ast_kick
        }),
    );
    exec(
        session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-b", "name": "Pad", "kind": "audio" }),
    );
    exec(
        session,
        cmd_ids::CLIP_CREATE,
        json!({
            "id": "clp-pad",
            "track_id": "trk-b",
            "name": "Pad",
            "start": 0,
            "duration": 1920,
            "asset_id": ast_pad
        }),
    );
    exec(
        session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({
            "id": "dev-sc",
            "track_id": "trk-b",
            "group_id": PRESET_FX_SIDECHAIN_COMPRESSOR,
            "params": {
                "threshold_db": -24.0,
                "ratio": 8.0,
                "attack_ms": 2.0,
                "release_ms": 40.0
            }
        }),
    );
}

#[test]
fn m7_2_sidechain_compressor_ducks_target_track_via_device_set_sidechain() {
    let temp = TempDirGuard::new("sidechain");
    let mut session = new_session("M7Sidechain", 120.0);
    seed_sidechain_scene(&mut session, temp.path());

    // 绑定侧链前：Track B 应保持平稳无闪避。
    let wav_no_sc = temp.path().join("no_sc.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_no_sc), "start_tick": 0, "end_tick": 1440, "bit_depth": "f32" }),
    );
    let no_sc = must_ok(decode_file(&wav_no_sc), "解码未绑定侧链 WAV 失败");
    let no_sc_ratio = rms(&no_sc.left[24_000..30_000]) / rms(&no_sc.left[4_000..9_000]).max(1e-9);
    assert!(
        (no_sc_ratio - 1.0).abs() < 0.05,
        "未绑定侧链源时不应闪避，实测电平比={no_sc_ratio:.3}"
    );

    // 绑定侧链源 Track A（推子前抽头）后：Track B 在底鼓窗内应明显闪避 > 6 dB。
    exec(
        &mut session,
        cmd_ids::DEVICE_SET_SIDECHAIN,
        json!({
            "device_id": "dev-sc",
            "source": {
                "type": "track",
                "track_id": "trk-a",
                "pre_fader": true
            }
        }),
    );
    let wav_ducked = temp.path().join("ducked.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_ducked), "start_tick": 0, "end_tick": 1440, "bit_depth": "f32" }),
    );
    let ducked = must_ok(decode_file(&wav_ducked), "解码侧链闪避 WAV 失败");
    let during_kick = rms(&ducked.left[4_000..9_000]);
    let after_release = rms(&ducked.left[24_000..30_000]);
    let duck_db = 20.0 * (after_release / during_kick.max(1e-9)).log10();
    assert!(
        duck_db > 6.0,
        "绑定侧链后 Track B 应被 Track A 闪避 > 6 dB，实测 {duck_db:.2} dB"
    );

    // 解绑侧链后恢复未闪避输出。
    exec(
        &mut session,
        cmd_ids::DEVICE_SET_SIDECHAIN,
        json!({ "device_id": "dev-sc", "source": null }),
    );
    let wav_cleared = temp.path().join("cleared.wav");
    exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_cleared), "start_tick": 0, "end_tick": 1440, "bit_depth": "f32" }),
    );
    let cleared = must_ok(decode_file(&wav_cleared), "解码解绑侧链 WAV 失败");
    assert!(max_abs_diff(&no_sc.left, &cleared.left) < 1e-5);
}

#[test]
fn m7_3_tempo_ramp_and_timesig_drive_seek_render_and_freeze_exact_frames() {
    let temp = TempDirGuard::new("tempo-map");
    let mut session = new_session("M7TempoMap", 100.0);

    // 100 -> 200 BPM 线性加速跨越 Bar 1（0..3840 ticks），Bar 2 起切 3/4 拍且保持 200 BPM。
    exec(
        &mut session,
        cmd_ids::TEMPO_CREATE,
        json!({ "id": "tmp-start", "tick": 0, "bpm": 100.0, "curve": "linear" }),
    );
    exec(
        &mut session,
        cmd_ids::TEMPO_CREATE,
        json!({ "id": "tmp-bar2", "tick": 3840, "bpm": 200.0, "curve": "step" }),
    );
    exec(
        &mut session,
        cmd_ids::TIMESIG_SET,
        json!({ "id": "tsg-bar2", "tick": 3840, "numerator": 3, "denominator": 4 }),
    );

    let expected_bar2 = (115_200.0_f64 * 2.0_f64.ln()).round() as i64;
    let expected_bar3 = expected_bar2 + 43_200; // 3/4 小节 = 2880 ticks @ 200 BPM = 0.9s = 43200 帧
    assert_eq!(
        session.tempo_map().tick_to_frame(Tick(3_840)),
        Frame(expected_bar2)
    );
    assert_eq!(
        session.tempo_map().tick_to_frame(Tick(6_720)),
        Frame(expected_bar3)
    );

    // transport.seek 与 transport.state 必须使用 TempoMap 精确帧，并实时上报当前 BPM 与拍号。
    let seek_bar2 = exec(
        &mut session,
        cmd_ids::TRANSPORT_SEEK,
        json!({ "tick": 3840 }),
    );
    assert_eq!(seek_bar2.data["frame"], expected_bar2);
    let state_bar2 = exec(&mut session, cmd_ids::TRANSPORT_STATE, json!({}));
    assert_eq!(state_bar2.data["frame"], expected_bar2);
    assert_eq!(state_bar2.data["tick"], 3840);
    assert!(
        (must_some(state_bar2.data["tempo_bpm"].as_f64(), "缺少 tempo_bpm") - 200.0).abs() < 1e-4
    );
    assert_eq!(state_bar2.data["time_sig_num"], 3);
    assert_eq!(state_bar2.data["time_sig_den"], 4);

    let seek_mid = exec(
        &mut session,
        cmd_ids::TRANSPORT_SEEK,
        json!({ "tick": 1920 }),
    );
    let mid_frame = must_some(seek_mid.data["frame"].as_i64(), "缺少中点 frame");
    assert_eq!(
        mid_frame,
        session.tempo_map().tick_to_frame(Tick(1_920)).as_i64()
    );
    let (live_tick, live_bpm, live_sig) = session.live_tempo_at_frame(Frame(mid_frame));
    assert!((live_tick.as_i64() - 1_920).abs() <= 1);
    assert!((live_bpm.as_f64() - 150.0).abs() < 0.05);
    assert_eq!((live_sig.numerator, live_sig.denominator), (4, 4));

    // 添加 MIDI 轨道并在 Bar 2 末尾渲染 WAV 与执行轨道冻结，验证两者采样帧数与 TempoMap 逐帧对齐。
    exec(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-m", "name": "Synth", "kind": "midi" }),
    );
    exec(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "dev-m", "track_id": "trk-m", "group_id": PRESET_SYNTH_BASIC }),
    );
    exec(
        &mut session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-m", "track_id": "trk-m", "name": "Seq", "start": 0, "duration": 3840 }),
    );
    exec(
        &mut session,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-m",
            "clip_id": "clp-m",
            "notes": [
                { "pitch": 60, "start": 0, "duration": 960, "velocity": 0.85 },
                { "pitch": 64, "start": 1920, "duration": 960, "velocity": 0.85 }
            ]
        }),
    );

    let wav_out = temp.path().join("tempo_ramp.wav");
    let render_resp = exec(
        &mut session,
        cmd_ids::RENDER_WAV,
        json!({ "output_path": pstr(&wav_out), "start_tick": 0, "end_tick": 6720, "bit_depth": "f32" }),
    );
    assert_eq!(render_resp.data["frames"], expected_bar3 as u64);
    let decoded = must_ok(decode_file(&wav_out), "解码变速渲染 WAV 失败");
    assert_eq!(decoded.frames(), expected_bar3 as usize);

    let freeze_resp = exec(
        &mut session,
        cmd_ids::TRACK_FREEZE,
        json!({ "track_id": "trk-m", "tail_seconds": 0.0 }),
    );
    assert_eq!(freeze_resp.data["frames"], expected_bar2 as u64);
}
