use std::fs;
use std::path::Path;

use aurtrack_core::{
    AssetId, ClipId, MidiExpressionId, MidiPitch, NoteId, TICKS_PER_QUARTER, Tick, TrackId,
};

use super::{BoxError, TempDir, TestResult, build_rich_project};
use crate::{
    Clip, ClipContent, DocError, MAX_RECOVERY_BYTES, MidiExpressionKind, MidiExpressionPoint, Note,
    Project, RECOVERY_FILE_NAME, RecoverySnapshot, Track, TrackKind, clear_recovery_snapshot,
    default_recovery_path, inspect_recovery_snapshot, load_recovery_snapshot, project_schema_json,
    validate_project, write_recovery_snapshot,
};

fn midi_project_with_expression(events: Vec<MidiExpressionPoint>) -> Result<Project, BoxError> {
    let note = Note::new(
        NoteId::new("nte-m8-1")?,
        MidiPitch::C4,
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER),
    );
    let content = ClipContent::midi(vec![note]).with_cc_events(events);
    let clip = Clip::new(
        ClipId::new("clp-m8-midi")?,
        "表情片段",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        content,
    );
    let track = Track::new(TrackId::new("trk-m8-midi")?, "合成器", TrackKind::Midi).with_clip(clip);
    Ok(Project::new("M8 表情测试").with_track(track))
}

#[test]
fn legacy_midi_clip_json_without_cc_events_deserializes_with_empty_vec() -> TestResult {
    let base = build_rich_project()?;
    let mut root = serde_json::to_value(&base)?;

    let tracks = root
        .as_object_mut()
        .ok_or("工程顶层应为 JSON 对象")?
        .get_mut("tracks")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("工程缺少 tracks 数组")?;

    let mut stripped_midi = 0_usize;
    for track in tracks {
        let clips = track
            .get_mut("clips")
            .and_then(serde_json::Value::as_array_mut)
            .ok_or("轨道缺少 clips 数组")?;
        for clip in clips {
            let content = clip
                .get_mut("content")
                .and_then(serde_json::Value::as_object_mut)
                .ok_or("片段缺少 content 对象")?;
            if content.get("type").and_then(serde_json::Value::as_str) == Some("midi") {
                assert!(
                    content.remove("cc_events").is_some(),
                    "应存在 cc_events 字段"
                );
                stripped_midi += 1;
            }
        }
    }
    assert_eq!(stripped_midi, 1);

    let restored: Project = serde_json::from_value(root)?;
    validate_project(&restored)?;

    let lead = restored
        .find_track(&TrackId::new("trk-lead")?)
        .ok_or("缺少 trk-lead")?;
    match &lead.clips[0].content {
        ClipContent::Midi { notes, cc_events } => {
            assert_eq!(notes.len(), 1);
            assert_eq!(cc_events.len(), 0);
        },
        ClipContent::Audio { .. } => panic!("预期 MIDI 片段载荷"),
    }
    assert_eq!(restored, base);
    Ok(())
}

#[test]
fn midi_expression_serde_contract_builders_and_schema() -> TestResult {
    let cc = MidiExpressionPoint::cc(MidiExpressionId::new("mex-cc-64")?, Tick(240), 64, 1.0);
    let bend =
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-bend-1")?, Tick(480), -0.5);

    let cc_val = serde_json::to_value(&cc)?;
    assert_eq!(cc_val["kind"]["type"], "cc");
    assert_eq!(cc_val["kind"]["controller"], 64);

    let bend_val = serde_json::to_value(&bend)?;
    assert_eq!(bend_val["kind"]["type"], "pitch_bend");

    // 音频片段调用 with_cc_events 应为无操作。
    let audio = ClipContent::audio(AssetId::new("ast-noop")?).with_cc_events(vec![cc.clone()]);
    assert_eq!(audio, ClipContent::audio(AssetId::new("ast-noop")?));

    // 默认 ClipContent::midi 初始化空 cc_events。
    match ClipContent::midi(Vec::new()) {
        ClipContent::Midi { cc_events, .. } => assert_eq!(cc_events.len(), 0),
        ClipContent::Audio { .. } => panic!("预期 MIDI 片段"),
    }

    // JSON Schema 应包含 cc_events 与 MidiExpressionKind 定义。
    let schema = project_schema_json()?;
    assert!(schema.contains("cc_events"));
    assert!(schema.contains("MidiExpressionPoint"));
    assert!(schema.contains("MidiExpressionKind"));
    Ok(())
}

#[test]
fn valid_midi_cc_and_pitch_bend_pass_validation_and_round_trip() -> TestResult {
    let events = vec![
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-cc-0")?, Tick::ZERO, 0, 0.0),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-cc-64")?, Tick(480), 64, 0.5),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-cc-127")?, Tick(960), 127, 1.0),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-pb-min")?, Tick::ZERO, -1.0),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-pb-mid")?, Tick(480), 0.0),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-pb-max")?, Tick(960), 1.0),
    ];
    let project = midi_project_with_expression(events.clone())?;
    validate_project(&project)?;

    let json = serde_json::to_string(&project)?;
    let restored: Project = serde_json::from_str(&json)?;
    validate_project(&restored)?;
    assert_eq!(restored, project);

    match &restored.tracks[0].clips[0].content {
        ClipContent::Midi { cc_events, .. } => {
            assert_eq!(cc_events, &events);
            assert_eq!(cc_events[0].kind, MidiExpressionKind::Cc { controller: 0 });
            assert_eq!(cc_events[3].kind, MidiExpressionKind::PitchBend);
        },
        ClipContent::Audio { .. } => panic!("预期 MIDI 片段"),
    }
    Ok(())
}

#[test]
fn invalid_midi_expression_values_ticks_controllers_and_ids_are_rejected() -> TestResult {
    let invalid_cases = vec![
        // 控制器编号越界（> 127）
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-bad-ctrl")?, Tick::ZERO, 128, 0.5),
        MidiExpressionPoint::cc(
            MidiExpressionId::new("mex-bad-ctrl2")?,
            Tick::ZERO,
            255,
            0.5,
        ),
        // CC 数值越界或非有限数
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-cc-neg")?, Tick::ZERO, 1, -0.1),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-cc-hi")?, Tick::ZERO, 1, 1.2),
        MidiExpressionPoint::cc(
            MidiExpressionId::new("mex-cc-nan")?,
            Tick::ZERO,
            1,
            f32::NAN,
        ),
        MidiExpressionPoint::cc(
            MidiExpressionId::new("mex-cc-inf")?,
            Tick::ZERO,
            1,
            f32::INFINITY,
        ),
        // 弯音数值越界或非有限数
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-pb-lo")?, Tick::ZERO, -1.5),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-pb-hi")?, Tick::ZERO, 1.5),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-pb-nan")?, Tick::ZERO, f32::NAN),
        MidiExpressionPoint::pitch_bend(
            MidiExpressionId::new("mex-pb-ninf")?,
            Tick::ZERO,
            f32::NEG_INFINITY,
        ),
        // 负时间刻
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-neg-tick")?, Tick(-1), 64, 0.5),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-pb-neg-tick")?, Tick(-10), 0.0),
    ];

    for bad_point in invalid_cases {
        let project = midi_project_with_expression(vec![bad_point])?;
        assert!(
            matches!(validate_project(&project), Err(DocError::Validation(_))),
            "非法 MIDI 表情点必须被静态校验拒绝"
        );
    }

    // 经反序列化构造非法 MidiExpressionId 同样必须被拒绝。
    let valid = midi_project_with_expression(vec![MidiExpressionPoint::cc(
        MidiExpressionId::new("mex-ok")?,
        Tick::ZERO,
        7,
        0.8,
    )])?;
    let mut raw = serde_json::to_value(&valid)?;
    raw["tracks"][0]["clips"][0]["content"]["cc_events"][0]["id"] = serde_json::json!("bad/id");
    let crafted: Project = serde_json::from_value(raw)?;
    assert!(matches!(validate_project(&crafted), Err(DocError::Core(_))));
    Ok(())
}

#[test]
fn duplicate_midi_expression_ids_within_clip_and_across_tracks_are_rejected() -> TestResult {
    let dup_id = MidiExpressionId::new("mex-dup")?;

    // 同片段内重复 ID
    let same_clip = midi_project_with_expression(vec![
        MidiExpressionPoint::cc(dup_id.clone(), Tick::ZERO, 1, 0.2),
        MidiExpressionPoint::pitch_bend(dup_id.clone(), Tick(480), 0.3),
    ])?;
    assert!(matches!(
        validate_project(&same_clip),
        Err(DocError::DuplicateId {
            kind: "midi_expression",
            ..
        })
    ));

    // 跨轨道/跨片段全局重复 ID
    let clip_a = Clip::new(
        ClipId::new("clp-a")?,
        "片段 A",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        ClipContent::midi(Vec::new()).with_cc_events(vec![MidiExpressionPoint::cc(
            dup_id.clone(),
            Tick::ZERO,
            11,
            0.7,
        )]),
    );
    let clip_b = Clip::new(
        ClipId::new("clp-b")?,
        "片段 B",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        ClipContent::midi(Vec::new()).with_cc_events(vec![MidiExpressionPoint::pitch_bend(
            dup_id,
            Tick(120),
            -0.25,
        )]),
    );
    let project = Project::new("跨轨道重复表情 ID")
        .with_track(Track::new(TrackId::new("trk-a")?, "轨 A", TrackKind::Midi).with_clip(clip_a))
        .with_track(Track::new(TrackId::new("trk-b")?, "轨 B", TrackKind::Midi).with_clip(clip_b));

    assert!(matches!(
        validate_project(&project),
        Err(DocError::DuplicateId {
            kind: "midi_expression",
            ..
        })
    ));
    Ok(())
}

#[test]
fn recovery_snapshot_write_inspect_load_clear_round_trip() -> TestResult {
    assert_eq!(RECOVERY_FILE_NAME, "autosave.json");
    assert_eq!(MAX_RECOVERY_BYTES, 32 * 1024 * 1024);

    if let Some(default_path) = default_recovery_path() {
        assert_eq!(
            default_path.file_name().and_then(|n| n.to_str()),
            Some(RECOVERY_FILE_NAME)
        );
        let parent_dir = default_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str());
        assert_eq!(parent_dir, Some("recovery"));
        let app_dir = default_path
            .parent()
            .and_then(Path::parent)
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str());
        assert_eq!(app_dir, Some("Aurtrack"));
    }

    let temp = TempDir::new("m8-recovery")?;
    let snapshot_path = temp
        .path()
        .join("nested")
        .join("recovery")
        .join(RECOVERY_FILE_NAME);

    // 缺失文件时 inspect/load 返回 Ok(None)，clear 静默成功。
    assert_eq!(inspect_recovery_snapshot(&snapshot_path)?, None);
    assert_eq!(load_recovery_snapshot(&snapshot_path)?, None);
    clear_recovery_snapshot(&snapshot_path)?;

    let project = midi_project_with_expression(vec![
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-rec-1")?, Tick(240), 64, 1.0),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-rec-2")?, Tick(480), 0.25),
    ])?;
    let snapshot = RecoverySnapshot::new(
        project.clone(),
        Some("D:/Projects/Demo.aurtrack".to_owned()),
        7,
    );
    assert!(snapshot.saved_at_unix_ms > 0);
    assert_eq!(snapshot.project_name, project.name);
    assert_eq!(snapshot.revision, 7);

    write_recovery_snapshot(&snapshot_path, &snapshot)?;
    assert!(snapshot_path.is_file());

    let summary = inspect_recovery_snapshot(&snapshot_path)?.ok_or("应读取到恢复摘要")?;
    assert_eq!(summary, snapshot.summary());
    assert_eq!(summary.project_name, "M8 表情测试");
    assert_eq!(
        summary.origin_dir.as_deref(),
        Some("D:/Projects/Demo.aurtrack")
    );
    assert_eq!(summary.revision, 7);

    let loaded = load_recovery_snapshot(&snapshot_path)?.ok_or("应读取到完整恢复快照")?;
    assert_eq!(loaded, snapshot);

    // 二次覆盖写入应原子替换且不残留临时文件。
    let updated = RecoverySnapshot::new(Project::new("更新后工程"), None, 8);
    write_recovery_snapshot(&snapshot_path, &updated)?;
    let loaded_updated = load_recovery_snapshot(&snapshot_path)?.ok_or("应读取到更新快照")?;
    assert_eq!(loaded_updated, updated);

    let parent = snapshot_path.parent().ok_or("快照路径应存在父目录")?;
    for entry in fs::read_dir(parent)? {
        let name = entry?.file_name();
        let text = name.to_string_lossy();
        assert!(
            !text.contains(".tmp."),
            "原子写入恢复快照后不应残留临时文件：{text}"
        );
    }

    // 清除后恢复文件应不存在，且重复清除幂等。
    clear_recovery_snapshot(&snapshot_path)?;
    assert!(!snapshot_path.exists());
    assert_eq!(inspect_recovery_snapshot(&snapshot_path)?, None);
    assert_eq!(load_recovery_snapshot(&snapshot_path)?, None);
    clear_recovery_snapshot(&snapshot_path)?;
    Ok(())
}

#[test]
fn recovery_snapshot_rejects_invalid_project_malformed_json_and_non_file_target() -> TestResult {
    let temp = TempDir::new("m8-recovery-invalid")?;
    let snapshot_path = temp.path().join("recovery").join(RECOVERY_FILE_NAME);

    // 写入含非法工程的快照必须被拒绝，且不会在磁盘落盘。
    let invalid_project = Project::new("非法工程").with_length_bars(0);
    let invalid_snapshot = RecoverySnapshot::new(invalid_project, None, 1);
    assert!(matches!(
        write_recovery_snapshot(&snapshot_path, &invalid_snapshot),
        Err(DocError::Validation(_))
    ));
    assert!(!snapshot_path.exists());

    // 磁盘上被篡改为含非法工程的快照，在 load 与 inspect 时均必须拒绝。
    let parent = snapshot_path.parent().ok_or("缺少父目录")?;
    fs::create_dir_all(parent)?;
    let tampered_bytes = serde_json::to_vec(&invalid_snapshot)?;
    fs::write(&snapshot_path, tampered_bytes)?;
    assert!(matches!(
        load_recovery_snapshot(&snapshot_path),
        Err(DocError::Validation(_))
    ));
    assert!(matches!(
        inspect_recovery_snapshot(&snapshot_path),
        Err(DocError::Validation(_))
    ));

    // 损坏 JSON 必须返回 Json 错误。
    fs::write(&snapshot_path, b"{not-valid-json")?;
    assert!(matches!(
        load_recovery_snapshot(&snapshot_path),
        Err(DocError::Json(_))
    ));
    assert!(matches!(
        inspect_recovery_snapshot(&snapshot_path),
        Err(DocError::Json(_))
    ));

    // 若目标路径意外是一个目录，读写与清除均必须拒绝。
    fs::remove_file(&snapshot_path)?;
    fs::create_dir(&snapshot_path)?;
    let valid_snapshot = RecoverySnapshot::new(Project::new("合法工程"), None, 2);
    assert!(matches!(
        load_recovery_snapshot(&snapshot_path),
        Err(DocError::Validation(_))
    ));
    assert!(matches!(
        write_recovery_snapshot(&snapshot_path, &valid_snapshot),
        Err(DocError::Validation(_))
    ));
    assert!(matches!(
        clear_recovery_snapshot(&snapshot_path),
        Err(DocError::Validation(_))
    ));
    Ok(())
}
