use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_core::{
    Frame, MidiPitch, NodeId, SampleRate, Tempo, TempoCurve, TempoMap, TempoPoint, Tick,
    TimeSigPoint, TimeSignature, TrackId, Velocity,
};
use aurtrack_graph::PRESET_PIANO_TRANSPARENT;
use aurtrack_io::{InputDeviceInfo, MidiInputPortInfo};
use aurtrack_runtime::{LiveMeterSnapshot, RecordingPhase, RecordingStatus, SPECTRUM_BAND_COUNT};
use serde_json::{Value, json};

use crate::dto_recording::{
    input_device_to_dto, midi_input_port_to_dto, recording_phase_to_str, recording_status_to_dto,
};
use crate::events::{
    PEAK_SILENCE_EPSILON, RecordingTelemetry, build_telemetry_event, should_emit_telemetry,
};
use crate::export_typescript_bindings;
use crate::snapshot::device_params_to_dto;
use crate::state::DesktopState;

fn unique_temp_path(label: &str, ext: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_nanos());
    std::env::temp_dir().join(format!(
        "aurtrack-desktop-{label}-{}-{nanos}.{ext}",
        std::process::id()
    ))
}

fn normalize_newlines(input: &str) -> String {
    input.replace("\r\n", "\n")
}

fn assert_contains_all(content: &str, items: &[&str], label: &str) {
    for item in items {
        assert!(
            content.contains(item),
            "生成的 TypeScript 绑定缺少{label}：{item}"
        );
    }
}

#[test]
fn headless_startup_seeds_playable_piano_starter_project() {
    let state = match DesktopState::new_headless() {
        Ok(state) => state,
        Err(err) => panic!("初始化无头桌面状态失败：{err}"),
    };

    let bootstrap = match state.bootstrap_dto() {
        Ok(dto) => dto,
        Err(err) => panic!("获取引导快照失败：{err}"),
    };

    assert_eq!(bootstrap.project.name, "未命名工程");
    assert_eq!(bootstrap.project.tracks.len(), 1);
    assert_eq!(bootstrap.built_in_presets.len(), 16);
    assert!(!bootstrap.audio_output_active);
    assert!(bootstrap.ipc_session_file.is_none());

    let track = &bootstrap.project.tracks[0];
    assert_eq!(track.name, "钢琴");
    assert_eq!(track.kind, "midi");
    assert!(!track.frozen);
    assert!(track.freeze_frames.is_none());
    assert!(track.output_bus_id.is_none());
    assert_eq!(track.devices.len(), 1);

    let device = &track.devices[0];
    assert_eq!(device.kind, "node_group");
    assert_eq!(device.group_id.as_deref(), Some(PRESET_PIANO_TRANSPARENT));
    assert!(!device.bypassed);
    assert!(!device.has_gui);
    assert!(!device.gui_open);

    // 验证开箱即可拉取透明钢琴参数目录并即时触发/释放试听音符。
    let node_id = match NodeId::new(&device.id) {
        Ok(id) => id,
        Err(err) => panic!("节点 ID 非法：{err}"),
    };
    let track_id = match TrackId::new(&track.id) {
        Ok(id) => id,
        Err(err) => panic!("轨道 ID 非法：{err}"),
    };

    let params = match state.with_session(|session| {
        let descriptors = session
            .device_parameters(&node_id)
            .map_err(|err| err.to_string())?;
        let project = session.project().ok_or_else(|| "缺少当前工程".to_owned())?;
        Ok(device_params_to_dto(project, &node_id, &descriptors))
    }) {
        Ok(list) => list,
        Err(err) => panic!("读取钢琴参数目录失败：{err}"),
    };
    assert_ne!(params.len(), 0);
    assert!(params.iter().any(|param| param.key == "inharmonicity"));

    let audition_res = state.with_session(|session| {
        session
            .audition_note(&track_id, MidiPitch::C4, Velocity::new(0.85), true)
            .map_err(|err| err.to_string())?;
        session
            .audition_note(&track_id, MidiPitch::C4, Velocity::new(0.0), false)
            .map_err(|err| err.to_string())
    });
    assert!(audition_res.is_ok());
}

#[test]
fn execute_command_roundtrip_updates_snapshot_and_history() {
    let state = match DesktopState::new_headless() {
        Ok(state) => state,
        Err(err) => panic!("初始化无头桌面状态失败：{err}"),
    };

    let before = match state.bootstrap_dto() {
        Ok(dto) => dto,
        Err(err) => panic!("读取初始快照失败：{err}"),
    };
    let starter_track_id = before.project.tracks[0].id.clone();

    // 新增片段与音符并检验快照与撤销历史同步推进。
    let clip_args = json!({
        "track_id": starter_track_id,
        "name": "主旋律",
        "start": 0,
        "duration": 3840
    })
    .to_string();
    let clip_raw =
        match state.execute_command_json("clip.create".to_owned(), &clip_args, Some(false), None) {
            Ok(raw) => raw,
            Err(err) => panic!("执行 clip.create 失败：{err}"),
        };

    let clip_env: Value = match serde_json::from_str(&clip_raw) {
        Ok(val) => val,
        Err(err) => panic!("解析 clip.create 响应失败：{err}"),
    };
    assert_eq!(clip_env["ok"], json!(true));
    let clip_id = match clip_env["data"]["clip_id"].as_str() {
        Some(id) => id.to_owned(),
        None => panic!("clip.create 未返回 clip_id：{clip_env}"),
    };

    let note_args = json!({
        "track_id": starter_track_id,
        "clip_id": clip_id,
        "notes": [
            { "pitch": 60, "start": 0, "duration": 960, "velocity": 0.9 }
        ]
    })
    .to_string();
    let note_raw = match state.execute_command_json("note.add".to_owned(), &note_args, None, None) {
        Ok(raw) => raw,
        Err(err) => panic!("执行 note.add 失败：{err}"),
    };
    let note_env: Value = match serde_json::from_str(&note_raw) {
        Ok(val) => val,
        Err(err) => panic!("解析 note.add 响应失败：{err}"),
    };
    assert_eq!(note_env["ok"], json!(true));

    let after = match state.bootstrap_dto() {
        Ok(dto) => dto,
        Err(err) => panic!("读取变更后快照失败：{err}"),
    };
    assert!(after.revision > before.revision);
    assert!(after.history.can_undo);
    assert_eq!(after.project.tracks[0].clips.len(), 1);
    assert_eq!(after.project.tracks[0].clips[0].notes.len(), 1);
    assert_eq!(after.project.tracks[0].clips[0].notes[0].pitch, 60);
    assert!(after.project.tracks[0].clips[0].fade_in_frames.is_none());
    assert!(after.project.tracks[0].clips[0].fade_out_curve.is_none());

    // 撤销后音符应消失，重做后应准确恢复。
    let undo_raw = match state.execute_command_json("history.undo".to_owned(), "{}", None, None) {
        Ok(raw) => raw,
        Err(err) => panic!("执行 history.undo 失败：{err}"),
    };
    let undo_env: Value = match serde_json::from_str(&undo_raw) {
        Ok(val) => val,
        Err(err) => panic!("解析 history.undo 响应失败：{err}"),
    };
    assert_eq!(undo_env["ok"], json!(true));

    let after_undo = match state.bootstrap_dto() {
        Ok(dto) => dto,
        Err(err) => panic!("读取撤销后快照失败：{err}"),
    };
    assert_eq!(after_undo.project.tracks[0].clips[0].notes.len(), 0);
    assert!(after_undo.history.can_redo);
}

#[test]
fn telemetry_gate_suppresses_idle_noise_and_emits_decay_tail() {
    use RecordingPhase as P;
    let eps = PEAK_SILENCE_EPSILON;
    let idle = (P::Idle, 0, (0.0, 0.0));
    let default_map = TempoMap::default();
    let mk = |playing,
              master,
              tracks: &[(f32, f32)],
              buses: &[(f32, f32)],
              (phase, beats, input_peak)| {
        let rec = RecordingTelemetry {
            phase,
            count_in_remaining_beats: beats,
            input_peak,
        };
        let meter = LiveMeterSnapshot::silent();
        build_telemetry_event(
            Frame(24_000),
            playing,
            master,
            tracks,
            buses,
            &default_map,
            rec,
            &meter,
        )
    };

    // 1. 播放中始终放行。
    let playing = mk(true, (0.0, 0.0), &[(0.0, 0.0)], &[(0.0, 0.0)], idle);
    assert_eq!(playing.transport_tick, 960.0);
    assert_eq!(playing.current_bpm, 120.0);
    assert_eq!(
        (playing.current_time_sig_num, playing.current_time_sig_den),
        (4, 4)
    );
    assert_eq!(playing.recording_phase, "idle");
    assert_eq!(playing.spectrum_bands.len(), SPECTRUM_BAND_COUNT);
    assert_eq!(playing.lufs_momentary, -120.0);
    assert_eq!(playing.bus_peaks, vec![[0.0, 0.0]]);
    assert!(should_emit_telemetry(&playing, Some(&playing)));

    // 2. 停播但存在试听余音峰值或总线尾音峰值（> 0.0001）时持续放行。
    let tail = mk(false, (eps * 10.0, 0.0), &[(0.02, 0.01)], &[], idle);
    assert!(should_emit_telemetry(&tail, Some(&tail)));
    let bus_tail = mk(false, (0.0, 0.0), &[], &[(0.0, eps * 8.0)], idle);
    assert_eq!(bus_tail.bus_peaks, vec![[0.0, eps * 8.0]]);
    assert!(should_emit_telemetry(&bus_tail, Some(&bus_tail)));

    // 3. 停播且主/轨/总线静音时，预备拍、录音中与有效输入峰值仍持续放行。
    let count_in = mk(false, (0.0, 0.0), &[], &[], (P::CountingIn, 3, (0.0, 0.0)));
    assert_eq!(count_in.recording_phase, "counting_in");
    assert_eq!(count_in.count_in_remaining_beats, 3);
    assert!(should_emit_telemetry(&count_in, Some(&count_in)));

    let rec = mk(false, (0.0, 0.0), &[], &[], (P::Recording, 0, (0.0, 0.0)));
    assert!(should_emit_telemetry(&rec, Some(&rec)));

    let hot = mk(false, (0.0, 0.0), &[], &[], (P::Idle, 0, (0.0, eps * 5.0)));
    assert!(should_emit_telemetry(&hot, Some(&hot)));

    // 4. 峰值落回静音阈值以下（含非有限输入尾噪）时归零，放行一次归零帧，随后完全静默。
    let quiet = (P::Idle, 0, (eps * 0.5, f32::NAN));
    let silent = mk(
        false,
        (eps * 0.5, 0.0),
        &[(0.0, 0.0)],
        &[(eps * 0.2, 0.0)],
        quiet,
    );
    assert_eq!(silent.master_peak, [0.0, 0.0]);
    assert_eq!(silent.bus_peaks, vec![[0.0, 0.0]]);
    assert_eq!(silent.input_peak_left, 0.0);
    assert_eq!(silent.input_peak_right, 0.0);
    assert!(should_emit_telemetry(&silent, Some(&hot)));
    assert!(!should_emit_telemetry(&silent, Some(&silent)));

    // 5. 变速斜坡与 3/4 拍号下遥测实时跟随 TempoMap 上报瞬时 BPM 与拍号。
    let ramp = TempoMap::compile(
        Tempo::new(100.0).unwrap_or(Tempo::DEFAULT),
        TimeSignature::default(),
        &[
            TempoPoint::new(
                Tick::ZERO,
                Tempo::new(100.0).unwrap_or(Tempo::DEFAULT),
                TempoCurve::Linear,
            ),
            TempoPoint::new(
                Tick(3_840),
                Tempo::new(200.0).unwrap_or(Tempo::DEFAULT),
                TempoCurve::Step,
            ),
        ],
        &[TimeSigPoint::new(
            Tick(3_840),
            TimeSignature::new(3, 4).unwrap_or_default(),
        )],
        SampleRate::DEFAULT,
    );
    let rec = RecordingTelemetry {
        phase: P::Idle,
        count_in_remaining_beats: 0,
        input_peak: (0.0, 0.0),
    };
    let meter = LiveMeterSnapshot::silent();
    let bar2 = build_telemetry_event(
        ramp.tick_to_frame(Tick(3_840)),
        true,
        (0.0, 0.0),
        &[],
        &[],
        &ramp,
        rec,
        &meter,
    );
    assert_eq!(bar2.transport_tick, 3840.0);
    assert!((bar2.current_bpm - 200.0).abs() < 1e-3);
    assert_eq!(
        (bar2.current_time_sig_num, bar2.current_time_sig_den),
        (3, 4)
    );
}

#[test]
fn recording_status_to_dto_maps_all_fields_without_bigint() {
    let raw = json!({
        "phase": "counting_in", "track_id": "trk-1", "count_in_remaining_beats": 4,
        "elapsed_frames": 96_000, "metronome_enabled": true, "metronome_gain": 0.75,
        "selected_input_device": "USB Mic", "selected_midi_port": "Keystep 37",
        "armed_track_id": "trk-1", "input_peak_left": 0.25, "input_peak_right": 0.5
    });
    let status: RecordingStatus = match serde_json::from_value(raw) {
        Ok(val) => val,
        Err(err) => panic!("构造 RecordingStatus 测试样本失败：{err}"),
    };
    let dto = recording_status_to_dto(&status);
    assert_eq!(dto.phase, "counting_in");
    assert_eq!(dto.track_id.as_deref(), Some("trk-1"));
    assert_eq!(dto.count_in_remaining_beats, 4);
    assert_eq!(dto.elapsed_frames, 96_000.0);
    assert!(dto.metronome_enabled);
    assert_eq!(dto.metronome_gain, 0.75);
    assert_eq!(dto.selected_input_device.as_deref(), Some("USB Mic"));
    assert_eq!(dto.selected_midi_port.as_deref(), Some("Keystep 37"));
    assert_eq!(dto.armed_track_id.as_deref(), Some("trk-1"));
    assert_eq!((dto.input_peak_left, dto.input_peak_right), (0.25, 0.5));
    assert_eq!(recording_phase_to_str(RecordingPhase::Idle), "idle");
    let rec_phase = recording_phase_to_str(RecordingPhase::Recording);
    assert_eq!(rec_phase, "recording");

    let dev = input_device_to_dto(&InputDeviceInfo::new("Line In", true, 48_000, 2));
    assert_eq!((dev.name.as_str(), dev.is_default), ("Line In", true));
    assert_eq!((dev.default_sample_rate, dev.default_channels), (48_000, 2));

    let port = midi_input_port_to_dto(&MidiInputPortInfo::new("Keystep 37", 1));
    assert_eq!((port.name.as_str(), port.index), ("Keystep 37", 1));
}

const EXPECTED_BINDING_COMMANDS: &[&str] = &[
    "getBootstrap",
    "executeCommand",
    "previewTrackMixer",
    "previewBusMixer",
    "previewMasterMixer",
    "previewDeviceParam",
    "auditionNote",
    "getDeviceParameters",
    "getWaveformTile",
    "getNodeCatalog",
    "getGroupGraph",
    "loadUiLayout",
    "saveUiLayout",
    "listUserPresets",
    "getPresetDirectory",
    "listAudioDevices",
    "selectAudioDevice",
    "listAudioInputDevices",
    "selectAudioInputDevice",
    "listMidiInputs",
    "selectMidiInput",
    "setArmedTrack",
    "getRecordingStatus",
    "scanPlugins",
    "openPluginGui",
    "closePluginGui",
    "pickProjectFolder",
    "pickAudioFile",
    "pickMidiFile",
    "pickSaveWavPath",
    "pickArchivePath",
    "pickPresetPath",
    "pickPluginFolder",
    "pickExportDirectory",
];

const EXPECTED_BINDING_DTOS: &[&str] = &[
    "DesktopBootstrapDto",
    "ProjectSnapshotDto",
    "AutomationTargetDto",
    "AutomationPointDto",
    "AutomationLaneDto",
    "TrackDto",
    "ClipDto",
    "NoteDto",
    "DeviceSlotDto",
    "SidechainSourceDto",
    "TempoEventDto",
    "TimeSignatureEventDto",
    "DeviceParamDto",
    "WaveformTileDto",
    "AudioDeviceDto",
    "InputDeviceDto",
    "MidiInputPortDto",
    "RecordingStatusDto",
    "PluginSummaryDto",
    "PluginScanResultDto",
    "PortSpecDto",
    "NodeTypeInfoDto",
    "GroupSocketDto",
    "RepeatCarrySlotDto",
    "RepeatZoneSpecDto",
    "NodeParamEntryDto",
    "GraphNodeDto",
    "GraphConnectionDto",
    "NodeGroupDetailDto",
    "UserPresetDto",
];

const EXPECTED_BINDING_FIELDS: &[&str] = &[
    "master_peak: [number, number]",
    "bus_peaks: ([number, number])[]",
    "master_devices: DeviceSlotDto[]",
    "export type Result<T, E>",
    "typedError<DesktopBootstrapDto, string>",
    "has_gui: boolean",
    "gui_open: boolean",
    "fade_in_frames: number | null",
    "fade_out_frames: number | null",
    "fade_in_curve: string | null",
    "fade_out_curve: string | null",
    "frozen: boolean",
    "freeze_frames: number | null",
    "reversed: boolean",
    "playback_rate: number",
    "pitch_semitones: number",
    "preserve_pitch: boolean",
    "sidechain_source: SidechainSourceDto | null",
    "has_sidechain_input: boolean",
    "tempo_events: TempoEventDto[]",
    "time_sig_events: TimeSignatureEventDto[]",
    "current_bpm: number",
    "current_time_sig_num: number",
    "current_time_sig_den: number",
];

#[test]
fn specta_bindings_export_is_valid_typescript() {
    let out_path = unique_temp_path("bindings", "ts");
    if let Err(err) = export_typescript_bindings(&out_path) {
        panic!("导出 Specta TypeScript 绑定失败：{err}");
    }

    let content = match std::fs::read_to_string(&out_path) {
        Ok(text) => text,
        Err(err) => panic!("读取导出绑定文件失败：{err}"),
    };
    let _ = std::fs::remove_file(&out_path);

    assert_contains_all(&content, EXPECTED_BINDING_COMMANDS, "命令");
    assert_contains_all(
        &content,
        &[
            "projectChangedEvent",
            "transportChangedEvent",
            "telemetryEvent",
        ],
        "事件",
    );
    assert_contains_all(&content, EXPECTED_BINDING_DTOS, "DTO 类型");

    // 所有 DTO 均避开了 i64/u64/usize 并禁用 serde 双相位拆分，确保前端类型干净无冗余。
    assert!(
        !content.contains("bigint"),
        "生成的 TypeScript 绑定不应包含 bigint 类型"
    );
    assert!(
        !content.contains("_Serialize"),
        "生成的 TypeScript 绑定不应拆分为 _Serialize/_Deserialize 双相位类型"
    );
    assert_contains_all(&content, EXPECTED_BINDING_FIELDS, "契约字段");
}

#[test]
fn ui_bindings_file_is_in_sync() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ui_root = manifest_dir.join("../../ui");
    let ui_bindings_path = ui_root.join("src/lib/bindings.ts");

    let temp_path = unique_temp_path("sync-check", "ts");
    if let Err(err) = export_typescript_bindings(&temp_path) {
        panic!("生成最新 TypeScript 绑定失败：{err}");
    }
    let expected = match std::fs::read_to_string(&temp_path) {
        Ok(text) => normalize_newlines(&text),
        Err(err) => panic!("读取临时绑定文件失败：{err}"),
    };
    let _ = std::fs::remove_file(&temp_path);

    if std::env::var("AURTRACK_WRITE_BINDINGS").as_deref() == Ok("1") {
        if let Some(parent) = ui_bindings_path.parent()
            && let Err(err) = std::fs::create_dir_all(parent)
        {
            panic!("创建前端绑定目录失败：{err}");
        }
        if let Err(err) = std::fs::write(&ui_bindings_path, &expected) {
            panic!("写入 `{}` 失败：{err}", ui_bindings_path.display());
        }
    }

    // 只要前端目录已初始化或绑定文件已存在，就强制逐字节校验防止前后端契约漂移。
    if ui_bindings_path.exists() || ui_root.join("package.json").exists() {
        let actual = match std::fs::read_to_string(&ui_bindings_path) {
            Ok(text) => normalize_newlines(&text),
            Err(err) => panic!(
                "前端绑定文件 `{}` 缺失或无法读取（请先运行 AURTRACK_WRITE_BINDINGS=1 cargo test -p aurtrack-desktop）：{err}",
                ui_bindings_path.display()
            ),
        };
        assert_eq!(
            actual, expected,
            "ui/src/lib/bindings.ts 与后端 Specta 契约不一致，请重新运行 AURTRACK_WRITE_BINDINGS=1 cargo test -p aurtrack-desktop"
        );
        for symbol in [
            "pickPresetPath",
            "pickMidiFile",
            "pickExportDirectory",
            "master_devices",
            "bus_peaks",
            "fade_in_frames",
            "frozen",
            "listUserPresets",
            "getPresetDirectory",
            "UserPresetDto",
        ] {
            assert!(
                actual.contains(symbol),
                "ui/src/lib/bindings.ts 缺少预设契约符号：{symbol}"
            );
        }
        assert!(
            !actual.contains("bigint"),
            "ui/src/lib/bindings.ts 不应包含 bigint 类型"
        );
    } else {
        assert_ne!(expected.trim(), "");
    }
}

#[test]
fn snapshot_maps_audio_fades_and_track_freeze() {
    use aurtrack_core::{AssetId, ClipId, Tick};
    use aurtrack_doc::{Clip, FadeCurve, Project, Track, TrackFreezeState, TrackKind};

    let asset = AssetId::generate();
    let mut track = Track::new(TrackId::generate(), "冻结轨", TrackKind::Audio);
    track.clips.push(
        Clip::new_audio(
            ClipId::generate(),
            "声部",
            Tick(0),
            Tick(3840),
            asset.clone(),
        )
        .with_fades(1200, 2400, FadeCurve::EqualPower, FadeCurve::Logarithmic),
    );
    track.freeze = Some(TrackFreezeState::new(
        asset,
        192_000,
        SampleRate::DEFAULT,
        96_000,
    ));
    let mut project = Project::new("淡变与冻结");
    project.tracks.push(track);

    let dto = crate::snapshot::project_to_dto(&project, "proj-1");
    let t = &dto.tracks[0];
    assert!(t.frozen);
    assert_eq!(t.freeze_frames, Some(192_000.0));
    let c = &t.clips[0];
    assert_eq!(c.fade_in_frames, Some(1200.0));
    assert_eq!(c.fade_out_frames, Some(2400.0));
    assert_eq!(c.fade_in_curve.as_deref(), Some("equal_power"));
    assert_eq!(c.fade_out_curve.as_deref(), Some("logarithmic"));
}
