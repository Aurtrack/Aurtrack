use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_core::{Frame, MidiPitch, NodeId, SampleRate, Tempo, TrackId, Velocity};
use aurtrack_graph::PRESET_PIANO_TRANSPARENT;
use serde_json::{Value, json};

use crate::events::{PEAK_SILENCE_EPSILON, build_telemetry_event, should_emit_telemetry};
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
    assert_eq!(bootstrap.built_in_presets.len(), 9);
    assert!(!bootstrap.audio_output_active);
    assert!(bootstrap.ipc_session_file.is_none());

    let track = &bootstrap.project.tracks[0];
    assert_eq!(track.name, "钢琴");
    assert_eq!(track.kind, "midi");
    assert!(track.output_bus_id.is_none());
    assert_eq!(track.devices.len(), 1);

    let device = &track.devices[0];
    assert_eq!(device.kind, "node_group");
    assert_eq!(device.group_id.as_deref(), Some(PRESET_PIANO_TRANSPARENT));
    assert!(!device.bypassed);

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
    let tempo = Tempo::DEFAULT;
    let sr = SampleRate::DEFAULT;

    // 1. 播放中始终放行。
    let playing = build_telemetry_event(Frame(24_000), true, (0.0, 0.0), &[(0.0, 0.0)], tempo, sr);
    assert_eq!(playing.transport_tick, 960.0);
    assert!(should_emit_telemetry(&playing, Some(&playing)));

    // 2. 停播但存在试听余音峰值（> 0.0001）时持续放行。
    let tail = build_telemetry_event(
        Frame(24_000),
        false,
        (PEAK_SILENCE_EPSILON * 10.0, 0.0),
        &[(0.02, 0.01)],
        tempo,
        sr,
    );
    assert!(should_emit_telemetry(&tail, Some(&tail)));

    // 3. 峰值落回静音阈值以下时，次阈值残噪被归零，放行一次归零帧，随后完全静默不发事件。
    let silent = build_telemetry_event(
        Frame(24_000),
        false,
        (PEAK_SILENCE_EPSILON * 0.5, 0.0),
        &[(0.0, 0.0)],
        tempo,
        sr,
    );
    assert_eq!(silent.master_peak, [0.0, 0.0]);
    assert!(should_emit_telemetry(&silent, Some(&tail)));
    assert!(!should_emit_telemetry(&silent, Some(&silent)));
}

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

    let required_commands = [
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
        "listAudioDevices",
        "selectAudioDevice",
        "scanPlugins",
        "pickProjectFolder",
        "pickAudioFile",
        "pickSaveWavPath",
        "pickArchivePath",
        "pickPluginFolder",
    ];
    for cmd_name in required_commands {
        assert!(
            content.contains(cmd_name),
            "生成的 TypeScript 绑定缺少命令：{cmd_name}"
        );
    }

    let required_events = [
        "projectChangedEvent",
        "transportChangedEvent",
        "telemetryEvent",
    ];
    for event_name in required_events {
        assert!(
            content.contains(event_name),
            "生成的 TypeScript 绑定缺少事件：{event_name}"
        );
    }

    let required_types = [
        "DesktopBootstrapDto",
        "ProjectSnapshotDto",
        "AutomationTargetDto",
        "AutomationPointDto",
        "AutomationLaneDto",
        "TrackDto",
        "ClipDto",
        "NoteDto",
        "DeviceSlotDto",
        "DeviceParamDto",
        "WaveformTileDto",
        "AudioDeviceDto",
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
    ];
    for dto_name in required_types {
        assert!(
            content.contains(dto_name),
            "生成的 TypeScript 绑定缺少 DTO 类型：{dto_name}"
        );
    }

    // 所有 DTO 均避开了 i64/u64/usize 并禁用 serde 双相位拆分，确保前端类型干净无冗余。
    assert!(
        !content.contains("bigint"),
        "生成的 TypeScript 绑定不应包含 bigint 类型"
    );
    assert!(
        !content.contains("_Serialize"),
        "生成的 TypeScript 绑定不应拆分为 _Serialize/_Deserialize 双相位类型"
    );
    assert!(
        content.contains("master_peak: [number, number]"),
        "浮点遥测峰值应映射为纯 number 元组"
    );
    assert!(
        content.contains("export type Result<T, E>"),
        "生成的 TypeScript 绑定应导出 Result<T, E> 判别联合类型"
    );
    assert!(
        content.contains("typedError<DesktopBootstrapDto, string>"),
        "命令应以 Result 错误处理模式包装返回"
    );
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
        assert!(
            !actual.contains("bigint"),
            "ui/src/lib/bindings.ts 不应包含 bigint 类型"
        );
    } else {
        assert_ne!(expected.trim(), "");
    }
}
