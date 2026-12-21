use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_command::{CommandRequest, cmd_ids};
use aurtrack_core::{DEFAULT_BLOCK_SIZE, StereoSliceMut};
use aurtrack_engine::NoopDspBackendFactory;
use aurtrack_graph::{PRESET_FX_REVERB, PRESET_PIANO_TRANSPARENT};
use aurtrack_media::decode_file;
use serde_json::{Value, json};

use crate::{RuntimeConfig, RuntimeSession};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn exec(session: &mut RuntimeSession, cmd: &str, args: Value) -> TestResult<Value> {
    let resp = session.execute(CommandRequest::new(cmd, args))?;
    Ok(resp.data)
}

fn build_piano_reverb_session(config: RuntimeConfig) -> TestResult<RuntimeSession> {
    let mut session = RuntimeSession::new(config)?;
    exec(
        &mut session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": "JitParity", "sample_rate": 48_000, "tempo": 120.0 }),
    )?;
    exec(
        &mut session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-p", "name": "Piano", "kind": "midi" }),
    )?;
    exec(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "dev-p", "track_id": "trk-p", "group_id": PRESET_PIANO_TRANSPARENT }),
    )?;
    exec(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "dev-r", "track_id": "trk-p", "group_id": PRESET_FX_REVERB }),
    )?;
    exec(
        &mut session,
        cmd_ids::CLIP_CREATE,
        json!({ "id": "clp-p", "track_id": "trk-p", "name": "Chord", "start": 0, "duration": 960 }),
    )?;
    exec(
        &mut session,
        cmd_ids::NOTE_ADD,
        json!({
            "track_id": "trk-p",
            "clip_id": "clp-p",
            "notes": [
                { "pitch": 60, "start": 0, "duration": 480, "velocity": 0.85 },
                { "pitch": 64, "start": 0, "duration": 480, "velocity": 0.85 },
                { "pitch": 67, "start": 120, "duration": 480, "velocity": 0.85 }
            ]
        }),
    )?;
    Ok(session)
}

fn temp_wav_path(label: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "aurtrack-rt-jit-{label}-{}-{nanos}.wav",
        std::process::id()
    ))
}

#[test]
fn runtime_jit_matches_interpreter_and_realtime_offline_is_bit_exact() -> TestResult {
    let mut jit_session = build_piano_reverb_session(RuntimeConfig::headless())?;
    let mut ref_session = build_piano_reverb_session(
        RuntimeConfig::headless().with_dsp_backend_factory(Arc::new(NoopDspBackendFactory)),
    )?;

    let jit_wav = temp_wav_path("jit");
    let ref_wav = temp_wav_path("ref");
    let jit_meta = exec(
        &mut jit_session,
        cmd_ids::RENDER_WAV,
        json!({
            "output_path": jit_wav,
            "start_tick": 0,
            "end_tick": 480,
            "bit_depth": "f32",
            "analyze": true
        }),
    )?;
    let _ = exec(
        &mut ref_session,
        cmd_ids::RENDER_WAV,
        json!({
            "output_path": ref_wav,
            "start_tick": 0,
            "end_tick": 480,
            "bit_depth": "f32"
        }),
    )?;

    let jit_audio = decode_file(&jit_wav)?;
    let ref_audio = decode_file(&ref_wav)?;
    let _ = std::fs::remove_file(&jit_wav);
    let _ = std::fs::remove_file(&ref_wav);

    let frames = jit_meta["frames"].as_u64().unwrap_or(0) as usize;
    assert!(frames > 0 && jit_audio.frames() == frames && ref_audio.frames() == frames);

    let mut max_diff = 0.0_f32;
    let mut peak = 0.0_f32;
    for (&a, &b) in jit_audio
        .left
        .iter()
        .chain(jit_audio.right.iter())
        .zip(ref_audio.left.iter().chain(ref_audio.right.iter()))
    {
        assert!(a.is_finite() && b.is_finite(), "渲染输出出现非有限值");
        max_diff = max_diff.max((a - b).abs());
        peak = peak.max(a.abs());
    }
    assert!(peak > 0.01, "透明钢琴渲染不应静音：peak={peak}");
    assert!(
        max_diff < 1e-5,
        "运行时 Cranelift JIT 与解释器偏差超限：max_diff={max_diff}"
    );

    // 同一 Cranelift JIT 会话下，无头实时 64 帧渲染与 render.wav 离线导出必须逐位一致。
    let _ = exec(&mut jit_session, cmd_ids::TRANSPORT_PLAY, json!({}))?;
    let mut rt_l = vec![0.0_f32; frames];
    let mut rt_r = vec![0.0_f32; frames];
    let mut pos = 0;
    while pos < frames {
        let end = (pos + DEFAULT_BLOCK_SIZE).min(frames);
        jit_session.process_headless_block(StereoSliceMut::new(
            &mut rt_l[pos..end],
            &mut rt_r[pos..end],
        )?)?;
        pos = end;
    }
    for i in 0..frames {
        assert_eq!(
            rt_l[i].to_bits(),
            jit_audio.left[i].to_bits(),
            "左声道第 {i} 帧不一致"
        );
        assert_eq!(
            rt_r[i].to_bits(),
            jit_audio.right[i].to_bits(),
            "右声道第 {i} 帧不一致"
        );
    }

    // 冻结轨道复用同一 Cranelift 后端工厂，并正常写入非空冻结分轨。
    let _ = exec(&mut jit_session, cmd_ids::TRANSPORT_STOP, json!({}))?;
    let frozen = exec(
        &mut jit_session,
        cmd_ids::TRACK_FREEZE,
        json!({ "track_id": "trk-p", "tail_seconds": 0.25 }),
    )?;
    assert!(frozen["frames"].as_u64().unwrap_or(0) > 0);
    assert!(frozen["asset_id"].as_str().is_some());
    Ok(())
}
