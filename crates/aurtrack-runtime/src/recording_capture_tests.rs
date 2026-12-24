use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aurtrack_core::{
    MidiPitch, SampleRate, Tempo, TempoMap, Tick, TimeSignature, TrackId, Velocity,
};
use aurtrack_doc::{ClipContent, Project, Track, TrackKind, resolve_media_path, validate_project};
use aurtrack_engine::LoadedMediaBank;
use aurtrack_io::MidiMessage;
use aurtrack_media::decode_file;
use rtrb::RingBuffer;

use crate::recording_commit::{
    MIN_RECORDED_NOTE_TICKS, MidiCaptureState, finalize_audio_capture, finalize_midi_capture,
    record_midi_message,
};
use crate::recording_io::{audio_drain_loop, deinterleave_ring_slices};
use crate::recording_tests::{must_ok, must_some};

static REC_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let seq = REC_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-rec-test-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        must_ok(fs::create_dir_all(&dir), "创建录音测试临时目录失败");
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

#[test]
fn finalize_audio_capture_resamples_and_supports_unsaved_and_saved_projects() {
    let sr_44k = must_ok(SampleRate::new(44_100), "44.1 kHz");
    let sr_48k = must_ok(SampleRate::new(48_000), "48 kHz");
    let frames_in = 4_410_usize;
    let left: Vec<f32> = (0..frames_in)
        .map(|i| (0.5 * (TAU * 440.0 * i as f64 / 44_100.0).sin()) as f32)
        .collect();
    let right: Vec<f32> = (0..frames_in)
        .map(|i| (0.3 * (TAU * 880.0 * i as f64 / 44_100.0).sin()) as f32)
        .collect();
    let track_id = must_ok(TrackId::new("trk-audio"), "音频轨 ID");

    // 1. 未保存工程（内存 pending_media_bytes）
    let mut mem_project = Project::new("Unsaved")
        .with_sample_rate(sr_48k)
        .with_track(Track::new(track_id.clone(), "Vox", TrackKind::Audio));
    let mut pending = BTreeMap::new();
    let mut bank = LoadedMediaBank::new(sr_48k);
    let mut peaks = BTreeMap::new();

    let empty = must_ok(
        finalize_audio_capture(
            &mut mem_project,
            None,
            &mut pending,
            &mut bank,
            &mut peaks,
            &track_id,
            0,
            Vec::new(),
            Vec::new(),
            sr_44k,
            sr_48k,
        ),
        "空音频应返回 Ok(None)",
    );
    assert!(empty.is_none());

    let (asset_id, clip_id, frames_out) = must_some(
        must_ok(
            finalize_audio_capture(
                &mut mem_project,
                None,
                &mut pending,
                &mut bank,
                &mut peaks,
                &track_id,
                24_000,
                left.clone(),
                right.clone(),
                sr_44k,
                sr_48k,
            ),
            "内存模式音频收尾失败",
        ),
        "应生成音频素材与片段",
    );
    assert_eq!(frames_out, 4_800);
    let asset = must_some(mem_project.assets.get(&asset_id), "应登记 MediaAsset");
    assert_eq!(asset.sample_rate, sr_48k);
    assert_eq!(asset.frames, 4_800);
    assert!(pending.contains_key(&asset.relative_path));
    assert!(bank.contains(&asset_id));
    assert!(peaks.contains_key(&asset_id));
    let track = must_some(mem_project.find_track(&track_id), "轨道应存在");
    assert_eq!(track.clips.len(), 1);
    assert_eq!(track.clips[0].id, clip_id);
    assert_eq!(track.clips[0].start, Tick(960));
    must_ok(validate_project(&mem_project), "未保存工程应通过校验");

    // 2. 已保存工程目录模式（落盘 media/<blake3>.wav）
    let temp = TempDirGuard::new("saved");
    let mut disk_project = Project::new("Saved")
        .with_sample_rate(sr_48k)
        .with_track(Track::new(track_id.clone(), "Vox", TrackKind::Audio));
    let mut disk_pending = BTreeMap::new();
    let mut disk_bank = LoadedMediaBank::new(sr_48k);
    let mut disk_peaks = BTreeMap::new();

    let (disk_asset_id, _, disk_frames) = must_some(
        must_ok(
            finalize_audio_capture(
                &mut disk_project,
                Some(temp.path()),
                &mut disk_pending,
                &mut disk_bank,
                &mut disk_peaks,
                &track_id,
                0,
                left,
                right,
                sr_44k,
                sr_48k,
            ),
            "磁盘模式音频收尾失败",
        ),
        "应生成磁盘音频素材",
    );
    assert_eq!(disk_frames, 4_800);
    assert!(disk_pending.is_empty());
    let disk_asset = must_some(disk_project.assets.get(&disk_asset_id), "应登记磁盘素材");
    let wav_path = must_ok(resolve_media_path(temp.path(), disk_asset), "解析素材路径");
    assert!(wav_path.is_file());
    let decoded = must_ok(decode_file(&wav_path), "解码落盘 WAV 失败");
    assert_eq!(decoded.sample_rate, sr_48k);
    assert_eq!(decoded.frames(), 4_800);
    assert!(disk_bank.contains(&disk_asset_id));
    assert!(disk_peaks.contains_key(&disk_asset_id));
    must_ok(validate_project(&disk_project), "磁盘工程应通过校验");
}

#[test]
fn midi_capture_edge_cases_duplicate_all_notes_off_and_held_notes() {
    let tempo_map = TempoMap::constant(
        Tempo::DEFAULT,
        TimeSignature::default(),
        SampleRate::DEFAULT,
    );
    let mut state = MidiCaptureState {
        active: true,
        start_frame: 0,
        ..MidiCaptureState::default()
    };

    assert!(finalize_midi_capture(&mut state, 1_000, &tempo_map).is_none());

    let e4 = must_ok(MidiPitch::new(64), "E4");
    let g4 = must_ok(MidiPitch::new(67), "G4");
    let v1 = Velocity::new(0.4);
    let v2 = Velocity::new(0.9);

    // 同音高重复 NoteOn 应先关闭旧音符。
    record_midi_message(
        &mut state,
        0,
        MidiMessage::NoteOn {
            channel: 0,
            pitch: MidiPitch::C4,
            velocity: v1,
        },
    );
    record_midi_message(
        &mut state,
        12_000,
        MidiMessage::NoteOn {
            channel: 0,
            pitch: MidiPitch::C4,
            velocity: v2,
        },
    );
    record_midi_message(
        &mut state,
        24_000,
        MidiMessage::NoteOn {
            channel: 0,
            pitch: e4,
            velocity: v2,
        },
    );
    // AllNotesOff 应一次性关闭在按的 C4 与 E4。
    record_midi_message(&mut state, 36_000, MidiMessage::AllNotesOff { channel: 0 });
    assert!(state.open_notes.is_empty());

    // 极短在按音符在 finalize 时自动收尾并钳位至 >= 60 ticks。
    record_midi_message(
        &mut state,
        40_000,
        MidiMessage::NoteOn {
            channel: 0,
            pitch: g4,
            velocity: v1,
        },
    );
    let clip = must_some(
        finalize_midi_capture(&mut state, 40_000, &tempo_map),
        "应产出片段",
    );
    assert!(!state.active);
    assert!(state.open_notes.is_empty());

    match clip.content {
        ClipContent::Midi { notes, .. } => {
            assert_eq!(notes.len(), 4);
            assert_eq!(notes[0].pitch, MidiPitch::C4);
            assert_eq!(notes[0].duration, Tick(480));
            assert!((notes[0].velocity.as_f32() - 0.4).abs() < 1e-6);
            assert_eq!(notes[1].pitch, MidiPitch::C4);
            assert_eq!(notes[1].start, Tick(480));
            assert_eq!(notes[1].duration, Tick(960));
            assert_eq!(notes[2].pitch, e4);
            assert_eq!(notes[2].start, Tick(960));
            assert_eq!(notes[2].duration, Tick(480));
            assert_eq!(notes[3].pitch, g4);
            assert_eq!(notes[3].duration, Tick(MIN_RECORDED_NOTE_TICKS));
        },
        other => panic!("预期 MIDI 片段，实际 {other:?}"),
    }
}

#[test]
fn audio_drain_discards_inactive_and_flushes_odd_wrap_slices() {
    let mut left = Vec::new();
    let mut right = Vec::new();
    deinterleave_ring_slices(&[1.0, -1.0, 2.0], &[-2.0, 3.0, -3.0], &mut left, &mut right);
    assert_eq!(left, vec![1.0, 2.0, 3.0]);
    assert_eq!(right, vec![-1.0, -2.0, -3.0]);

    let (mut producer, consumer) = RingBuffer::<f32>::new(32);
    let active = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let buffer = Arc::new(Mutex::new((Vec::new(), Vec::new())));

    let t_active = Arc::clone(&active);
    let t_stop = Arc::clone(&stop);
    let t_buf = Arc::clone(&buffer);
    let worker = thread::spawn(move || audio_drain_loop(consumer, &t_active, &t_stop, &t_buf));

    // 未激活阶段写入的样本应被丢弃（轮询等待环缓冲清空，避免依赖固定休眠）。
    for sample in [9.0_f32, 9.0, 8.0, 8.0] {
        let _ = producer.push(sample);
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while producer.slots() < 32 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(producer.slots(), 32, "未激活阶段的样本应在超时前被抽干丢弃");

    active.store(true, Ordering::Release);
    for sample in [0.25_f32, -0.25, 0.5, -0.5] {
        let _ = producer.push(sample);
    }
    stop.store(true, Ordering::Release);
    assert!(worker.join().is_ok());

    let guard = must_ok(buffer.lock(), "锁定音频采集缓冲失败");
    assert_eq!(guard.0, vec![0.25, 0.5]);
    assert_eq!(guard.1, vec![-0.25, -0.5]);
}
