use aurtrack_core::{
    AssetId, AutomationLaneId, AutomationPointId, ClipId, Gain, MidiPitch, NodeId, NoteId,
    SampleRate, Tick, TrackId,
};

use crate::{
    AutomationLane, AutomationPoint, AutomationTarget, Clip, ClipContent, DocError, FadeCurve,
    MediaAsset, Note, PROJECT_FORMAT_VERSION, Project, Track, TrackFreezeState, TrackKind,
    load_folder, save_folder, validate_project,
};

use super::{TempDir, TestResult, build_rich_project};

const ALL_CURVES: [(FadeCurve, &str); 4] = [
    (FadeCurve::Linear, "linear"),
    (FadeCurve::EqualPower, "equal_power"),
    (FadeCurve::Exponential, "exponential"),
    (FadeCurve::Logarithmic, "logarithmic"),
];

#[test]
fn fade_curve_endpoints_clamping_monotonicity_and_serde() -> TestResult {
    assert_eq!(FadeCurve::default(), FadeCurve::Linear);

    for (curve, expected_name) in ALL_CURVES {
        assert_eq!(curve.as_str(), expected_name);
        let serialized = serde_json::to_string(&curve)?;
        assert_eq!(serialized, format!("\"{expected_name}\""));
        let decoded: FadeCurve = serde_json::from_str(&serialized)?;
        assert_eq!(decoded, curve);

        // 精确端点检查（使用 bit 表示避免浮点误差比较与 clippy::float_cmp）。
        assert_eq!(curve.evaluate(0.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(curve.evaluate(1.0).to_bits(), 1.0_f32.to_bits());

        // 越界与非有限输入钳制（NaN 与 -0.0 必须安全回落至 +0.0）。
        for low in [-100.0, -0.001, -0.0, f32::NEG_INFINITY, f32::NAN, -f32::NAN] {
            assert_eq!(
                curve.evaluate(low).to_bits(),
                0.0_f32.to_bits(),
                "曲线 {expected_name} 在 t={low:?} 处应返回 0.0"
            );
        }
        for high in [1.001, 42.0, f32::INFINITY] {
            assert_eq!(
                curve.evaluate(high).to_bits(),
                1.0_f32.to_bits(),
                "曲线 {expected_name} 在 t={high:?} 处应返回 1.0"
            );
        }

        // 在 [0.0, 1.0] 上保持有限且单调非递减。
        let mut prev = 0.0_f32;
        for step in 0..=1_000_u32 {
            let t = step as f32 / 1_000.0;
            let value = curve.evaluate(t);
            assert!(
                value.is_finite() && (0.0..=1.0).contains(&value),
                "曲线 {expected_name} 在 t={t} 处产生越界增益 {value}"
            );
            assert!(
                value >= prev,
                "曲线 {expected_name} 在 t={t} 处破坏单调性：{value} < {prev}"
            );
            prev = value;
        }
    }

    // 中点 t = 0.5 处的四条曲线数值与凹凸次序验证。
    let exp_mid = FadeCurve::Exponential.evaluate(0.5);
    let lin_mid = FadeCurve::Linear.evaluate(0.5);
    let eq_mid = FadeCurve::EqualPower.evaluate(0.5);
    let log_mid = FadeCurve::Logarithmic.evaluate(0.5);
    assert!((exp_mid - 0.25).abs() < 1e-6);
    assert!((lin_mid - 0.5).abs() < 1e-6);
    assert!((eq_mid - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    assert!((log_mid - 0.75).abs() < 1e-6);
    assert!(exp_mid < lin_mid && lin_mid < eq_mid && eq_mid < log_mid);
    Ok(())
}

#[test]
fn clip_with_fades_updates_audio_and_is_noop_on_midi() -> TestResult {
    let asset_id = AssetId::new("ast-vocal")?;
    let default_clip = Clip::new_audio(
        ClipId::new("clp-a1")?,
        "人声",
        Tick::ZERO,
        Tick(960),
        asset_id.clone(),
    );
    match &default_clip.content {
        ClipContent::Audio {
            fade_in_frames,
            fade_out_frames,
            fade_in_curve,
            fade_out_curve,
            ..
        } => {
            assert_eq!(*fade_in_frames, 0);
            assert_eq!(*fade_out_frames, 0);
            assert_eq!(*fade_in_curve, FadeCurve::Linear);
            assert_eq!(*fade_out_curve, FadeCurve::Linear);
        },
        ClipContent::Midi { .. } => panic!("预期音频片段载荷"),
    }

    let custom_content = ClipContent::audio(asset_id.clone())
        .with_source_offset_frames(512)
        .with_gain(Gain::new(0.75));
    let faded = Clip::new(
        ClipId::new("clp-a2")?,
        "人声淡变",
        Tick(480),
        Tick(1_920),
        custom_content,
    )
    .with_fades(240, 960, FadeCurve::EqualPower, FadeCurve::Logarithmic);

    assert_eq!(
        faded.content,
        ClipContent::Audio {
            asset_id,
            source_offset_frames: 512,
            gain: Gain::new(0.75),
            fade_in_frames: 240,
            fade_out_frames: 960,
            fade_in_curve: FadeCurve::EqualPower,
            fade_out_curve: FadeCurve::Logarithmic,
            reversed: false,
            playback_rate: 1.0,
            pitch_semitones: 0.0,
            preserve_pitch: false,
        }
    );

    let midi_clip = Clip::new_midi(
        ClipId::new("clp-m1")?,
        "和弦",
        Tick::ZERO,
        Tick(960),
        vec![Note::new(
            NoteId::new("nte-1")?,
            MidiPitch::C4,
            Tick::ZERO,
            Tick(480),
        )],
    );
    assert_eq!(
        midi_clip
            .clone()
            .with_fades(128, 256, FadeCurve::Exponential, FadeCurve::EqualPower),
        midi_clip
    );
    Ok(())
}

#[test]
fn legacy_v1_json_without_fades_or_freeze_deserializes_with_defaults() -> TestResult {
    let project = build_rich_project()?;
    assert_eq!(project.format_version, PROJECT_FORMAT_VERSION);
    assert_eq!(PROJECT_FORMAT_VERSION, 1);

    let mut root = serde_json::to_value(&project)?;
    let Some(tracks) = root
        .get_mut("tracks")
        .and_then(serde_json::Value::as_array_mut)
    else {
        panic!("Project JSON 缺少 tracks 数组");
    };

    let mut stripped_audio_clips = 0_usize;
    for track in tracks {
        let Some(track_obj) = track.as_object_mut() else {
            panic!("track JSON 应为对象");
        };
        // 未冻结轨道不应写出多余的 freeze 字段。
        assert!(!track_obj.contains_key("freeze"));

        let Some(clips) = track_obj
            .get_mut("clips")
            .and_then(serde_json::Value::as_array_mut)
        else {
            panic!("track JSON 缺少 clips 数组");
        };
        for clip in clips {
            let Some(content) = clip
                .get_mut("content")
                .and_then(serde_json::Value::as_object_mut)
            else {
                panic!("clip JSON 缺少 content 对象");
            };
            if content.get("type").and_then(serde_json::Value::as_str) == Some("audio") {
                for key in [
                    "fade_in_frames",
                    "fade_out_frames",
                    "fade_in_curve",
                    "fade_out_curve",
                ] {
                    assert!(content.remove(key).is_some(), "缺少旧版待移除字段：{key}");
                }
                stripped_audio_clips += 1;
            }
        }
    }
    assert_eq!(stripped_audio_clips, 1);

    let legacy: Project = serde_json::from_value(root)?;
    validate_project(&legacy)?;
    assert_eq!(legacy, project);
    assert!(
        legacy
            .tracks
            .iter()
            .all(|track| !track.is_frozen() && track.freeze.is_none())
    );

    let minimal_freeze: TrackFreezeState =
        serde_json::from_str(r#"{"asset_id":"ast-kick","frames":48000,"sample_rate":48000}"#)?;
    assert_eq!(minimal_freeze.tail_frames, 0);
    Ok(())
}

#[test]
fn track_freeze_round_trip_preserves_clips_devices_and_automation() -> TestResult {
    let lead_id = TrackId::new("trk-lead")?;
    let drums_id = TrackId::new("trk-drums")?;
    let freeze_asset_id = AssetId::new("ast-freeze-lead")?;
    let freeze_asset = MediaAsset::new(
        freeze_asset_id.clone(),
        "合成主音冻结缓存",
        "media/freeze-lead.wav",
        "cafebabe",
        SampleRate::DEFAULT,
        100_800,
        2,
    );
    let freeze_state = TrackFreezeState::new(freeze_asset_id, 96_000, SampleRate::DEFAULT, 4_800);

    let gain_lane = AutomationLane::new(
        AutomationLaneId::new("aml-lead-gain")?,
        AutomationTarget::TrackGain {
            track_id: lead_id.clone(),
        },
    )
    .with_points(vec![AutomationPoint::new(
        AutomationPointId::new("amp-1")?,
        Tick::ZERO,
        0.8,
    )]);
    let cutoff_lane = AutomationLane::new(
        AutomationLaneId::new("aml-lead-cutoff")?,
        AutomationTarget::DeviceParam {
            device_id: NodeId::new("nde-lead-synth")?,
            param_key: "cutoff".to_owned(),
        },
    )
    .with_points(vec![AutomationPoint::new(
        AutomationPointId::new("amp-2")?,
        Tick(960),
        1_200.0,
    )]);

    let mut project = build_rich_project()?
        .with_asset(freeze_asset)
        .with_automation_lane(gain_lane)
        .with_automation_lane(cutoff_lane);

    let Some(lead_track) = project.find_track(&lead_id).cloned() else {
        panic!("示例工程缺少 trk-lead");
    };
    let original_clips = lead_track.clips.clone();
    let original_devices = lead_track.devices.clone();
    let frozen_lead = lead_track.with_freeze(freeze_state.clone());
    assert!(frozen_lead.is_frozen());
    assert_eq!(frozen_lead.kind, TrackKind::Midi);
    assert_eq!(frozen_lead.clips, original_clips);
    assert_eq!(frozen_lead.devices, original_devices);

    if let Some(slot) = project.find_track_mut(&lead_id) {
        *slot = frozen_lead;
    }
    if let Some(drums) = project.find_track_mut(&drums_id) {
        drums.clips = drums
            .clips
            .drain(..)
            .map(|clip| clip.with_fades(120, 480, FadeCurve::EqualPower, FadeCurve::Exponential))
            .collect();
    }

    validate_project(&project)?;
    let temp = TempDir::new("freeze-roundtrip")?;
    let project_dir = temp.path().join("Frozen.aurtrack");
    save_folder(&project, &project_dir)?;
    let loaded = load_folder(&project_dir)?;

    assert_eq!(loaded, project);
    assert_eq!(loaded.automation, project.automation);
    let Some(loaded_lead) = loaded.find_track(&lead_id) else {
        panic!("加载后缺少 trk-lead");
    };
    assert!(loaded_lead.is_frozen());
    assert_eq!(loaded_lead.freeze.as_ref(), Some(&freeze_state));
    assert_eq!(loaded_lead.kind, TrackKind::Midi);
    assert_eq!(loaded_lead.clips, original_clips);
    assert_eq!(loaded_lead.devices, original_devices);
    Ok(())
}

#[test]
fn track_freeze_validation_rejects_missing_asset_zero_frames_and_bad_rate() -> TestResult {
    let missing_freeze = TrackFreezeState::new(
        AssetId::new("ast-freeze-missing")?,
        48_000,
        SampleRate::DEFAULT,
        0,
    );
    let missing_project = Project::new("冻结素材缺失").with_track(
        Track::new(TrackId::new("trk-1")?, "Synth", TrackKind::Midi).with_freeze(missing_freeze),
    );
    assert!(matches!(
        validate_project(&missing_project),
        Err(DocError::MissingReference { kind: "asset", id }) if id == "ast-freeze-missing"
    ));

    let asset_id = AssetId::new("ast-ok")?;
    let asset = MediaAsset::new(
        asset_id.clone(),
        "冻结音频",
        "media/ok.wav",
        "01234567",
        SampleRate::DEFAULT,
        48_000,
        2,
    );

    let zero_frames = TrackFreezeState::new(asset_id.clone(), 0, SampleRate::DEFAULT, 0);
    let zero_project = Project::new("冻结零帧")
        .with_asset(asset.clone())
        .with_track(
            Track::new(TrackId::new("trk-2")?, "Audio", TrackKind::Audio).with_freeze(zero_frames),
        );
    assert!(matches!(
        validate_project(&zero_project),
        Err(DocError::Validation(_))
    ));

    let bad_rate: TrackFreezeState = serde_json::from_str(&format!(
        r#"{{"asset_id":"{}","frames":48000,"sample_rate":123}}"#,
        asset_id.as_str()
    ))?;
    let bad_rate_project = Project::new("冻结非法采样率")
        .with_asset(asset.clone())
        .with_track(
            Track::new(TrackId::new("trk-3")?, "Midi", TrackKind::Midi).with_freeze(bad_rate),
        );
    assert!(matches!(
        validate_project(&bad_rate_project),
        Err(DocError::Core(_))
    ));

    let valid_zero_tail = TrackFreezeState::new(asset_id, 48_000, SampleRate::new(44_100)?, 0);
    let valid_project = Project::new("冻结无尾音").with_asset(asset).with_track(
        Track::new(TrackId::new("trk-4")?, "Midi", TrackKind::Midi).with_freeze(valid_zero_tail),
    );
    validate_project(&valid_project)?;
    Ok(())
}
