use aurtrack_core::{AssetId, BusId, ClipId, SampleRate, TICKS_PER_QUARTER, Tick, TrackId};

use super::{BoxError, TestResult, build_rich_project};
use crate::{
    Bus, Clip, DocError, MediaAsset, Project, Track, TrackKind, project_schema_json,
    validate_project,
};

fn clip_project_with_loop(
    duration: Tick,
    loop_enabled: bool,
    loop_length: Option<Tick>,
) -> Result<Project, BoxError> {
    let clip = Clip::new_midi(
        ClipId::new("clp-m9-loop")?,
        "循环片段",
        Tick::ZERO,
        duration,
        Vec::new(),
    )
    .with_loop(loop_enabled, loop_length);
    let track = Track::new(TrackId::new("trk-m9-loop")?, "循环轨", TrackKind::Midi).with_clip(clip);
    Ok(Project::new("M9 循环校验").with_track(track))
}

#[test]
fn legacy_json_without_m9_fields_deserializes_with_defaults() -> TestResult {
    let base = build_rich_project()?;
    assert!(base.auto_crossfade);
    assert!(base.buses.iter().all(|bus| bus.color.is_none()));
    assert!(base.tracks.iter().all(|track| track.color.is_none()));
    assert!(
        base.tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .all(|clip| !clip.muted && !clip.loop_enabled && clip.loop_length.is_none())
    );

    let mut root = serde_json::to_value(&base)?;
    let root_obj = root.as_object_mut().ok_or("工程顶层应为 JSON 对象")?;
    assert_eq!(
        root_obj.remove("auto_crossfade"),
        Some(serde_json::Value::Bool(true))
    );

    let buses = root_obj
        .get_mut("buses")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("工程缺少 buses 数组")?;
    for bus in buses {
        let bus_obj = bus.as_object_mut().ok_or("bus 应为对象")?;
        assert!(!bus_obj.contains_key("color"));
    }

    let tracks = root_obj
        .get_mut("tracks")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("工程缺少 tracks 数组")?;
    let mut stripped_clips = 0_usize;
    for track in tracks {
        let track_obj = track.as_object_mut().ok_or("track 应为对象")?;
        assert!(!track_obj.contains_key("color"));
        let clips = track_obj
            .get_mut("clips")
            .and_then(serde_json::Value::as_array_mut)
            .ok_or("track 缺少 clips 数组")?;
        for clip in clips {
            let clip_obj = clip.as_object_mut().ok_or("clip 应为对象")?;
            assert!(clip_obj.remove("muted").is_some(), "片段应包含 muted 字段");
            assert!(
                clip_obj.remove("loop_enabled").is_some(),
                "片段应包含 loop_enabled 字段"
            );
            assert!(!clip_obj.contains_key("loop_length"));
            stripped_clips += 1;
        }
    }
    assert_eq!(stripped_clips, 2);

    let restored: Project = serde_json::from_value(root)?;
    validate_project(&restored)?;
    assert!(restored.auto_crossfade);
    assert!(restored.buses.iter().all(|bus| bus.color.is_none()));
    assert!(restored.tracks.iter().all(|track| track.color.is_none()));
    for clip in restored.tracks.iter().flat_map(|track| track.clips.iter()) {
        assert!(!clip.muted);
        assert!(!clip.loop_enabled);
        assert_eq!(clip.loop_length, None);
    }
    assert_eq!(restored, base);
    Ok(())
}

#[test]
fn m9_fields_round_trip_json_and_appear_in_schema() -> TestResult {
    let asset_id = AssetId::new("ast-m9-loop")?;
    let asset = MediaAsset::new(
        asset_id.clone(),
        "鼓组循环",
        "media/m9_loop.wav",
        "abcdef0123456789",
        SampleRate::DEFAULT,
        96_000,
        2,
    );

    let bus = Bus::new(BusId::new("bus-m9-aux")?, "混响总线").with_color("amber-2");

    let midi_clip_custom = Clip::new_midi(
        ClipId::new("clp-m9-midi-1")?,
        "静音循环 MIDI",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        Vec::new(),
    )
    .with_muted(true)
    .with_loop(true, Some(Tick(TICKS_PER_QUARTER * 2)));

    let midi_clip_default_len = Clip::new_midi(
        ClipId::new("clp-m9-midi-2")?,
        "默认周期循环 MIDI",
        Tick(TICKS_PER_QUARTER * 4),
        Tick(TICKS_PER_QUARTER * 2),
        Vec::new(),
    )
    .with_loop(true, None);

    let midi_track = Track::new(TrackId::new("trk-m9-midi")?, "合成器", TrackKind::Midi)
        .with_color("teal")
        .with_clip(midi_clip_custom)
        .with_clip(midi_clip_default_len);

    let audio_clip = Clip::new_audio(
        ClipId::new("clp-m9-audio-1")?,
        "音频循环",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        asset_id,
    )
    .with_muted(true)
    .with_loop(true, Some(Tick(TICKS_PER_QUARTER * 8)));

    let audio_track = Track::new(TrackId::new("trk-m9-audio")?, "音频轨", TrackKind::Audio)
        .with_color("rose_1")
        .with_clip(audio_clip);

    let project = Project::new("M9 往返测试")
        .with_auto_crossfade(false)
        .with_asset(asset)
        .with_bus(bus)
        .with_track(midi_track)
        .with_track(audio_track);

    validate_project(&project)?;
    let json = serde_json::to_string(&project)?;
    let decoded: Project = serde_json::from_str(&json)?;
    validate_project(&decoded)?;
    assert_eq!(decoded, project);

    assert!(!decoded.auto_crossfade);
    assert_eq!(decoded.buses[0].color.as_deref(), Some("amber-2"));
    assert_eq!(decoded.tracks[0].color.as_deref(), Some("teal"));
    assert_eq!(decoded.tracks[1].color.as_deref(), Some("rose_1"));
    assert!(decoded.tracks[0].clips[0].muted);
    assert!(decoded.tracks[0].clips[0].loop_enabled);
    assert_eq!(
        decoded.tracks[0].clips[0].loop_length,
        Some(Tick(TICKS_PER_QUARTER * 2))
    );
    assert!(!decoded.tracks[0].clips[1].muted);
    assert!(decoded.tracks[0].clips[1].loop_enabled);
    assert_eq!(decoded.tracks[0].clips[1].loop_length, None);

    let schema_text = project_schema_json()?;
    for field in [
        "auto_crossfade",
        "muted",
        "loop_enabled",
        "loop_length",
        "color",
    ] {
        assert!(
            schema_text.contains(field),
            "Project JSON Schema 缺少 M9 字段：{field}"
        );
    }
    Ok(())
}

#[test]
fn clip_effective_loop_length_and_builders_behave_accurately() -> TestResult {
    let base = Clip::new_midi(
        ClipId::new("clp-m9-eff")?,
        "测试片段",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        Vec::new(),
    );
    assert!(!base.muted);
    assert!(!base.loop_enabled);
    assert_eq!(base.loop_length, None);
    assert_eq!(base.effective_loop_length(), None);

    let muted = base.clone().with_muted(true);
    assert!(muted.muted);
    assert!(!muted.with_muted(false).muted);

    // 未开启循环时即使指定 loop_length 也应返回 None。
    let disabled_with_len = base.clone().with_loop(false, Some(Tick(TICKS_PER_QUARTER)));
    assert_eq!(disabled_with_len.effective_loop_length(), None);

    // 开启循环且未指定自定义周期时回退为片段自身 duration。
    let enabled_default = base.clone().with_loop(true, None);
    assert_eq!(
        enabled_default.effective_loop_length(),
        Some(Tick(TICKS_PER_QUARTER * 4))
    );

    // 开启循环并指定合法自定义周期时返回自定义周期。
    let enabled_custom = base.clone().with_loop(true, Some(Tick(TICKS_PER_QUARTER)));
    assert_eq!(
        enabled_custom.effective_loop_length(),
        Some(Tick(TICKS_PER_QUARTER))
    );

    // 周期为 0 或负数时必须返回 None。
    assert_eq!(
        base.clone()
            .with_loop(true, Some(Tick::ZERO))
            .effective_loop_length(),
        None
    );
    assert_eq!(
        base.clone()
            .with_loop(true, Some(Tick(-480)))
            .effective_loop_length(),
        None
    );

    // 自身 duration 非正数且 loop_length 为 None 时同样返回 None。
    let zero_dur = Clip::new_midi(
        ClipId::new("clp-m9-zero")?,
        "零时长",
        Tick::ZERO,
        Tick::ZERO,
        Vec::new(),
    )
    .with_loop(true, None);
    assert_eq!(zero_dur.effective_loop_length(), None);

    let default_proj = Project::new("默认交叉淡变");
    assert!(default_proj.auto_crossfade);
    assert!(!default_proj.with_auto_crossfade(false).auto_crossfade);
    Ok(())
}

#[test]
fn validation_rejects_non_positive_clip_loop_length_and_accepts_valid() -> TestResult {
    for bad_len in [Tick::ZERO, Tick(-1), Tick(-480)] {
        for enabled in [true, false] {
            let project =
                clip_project_with_loop(Tick(TICKS_PER_QUARTER * 4), enabled, Some(bad_len))?;
            assert!(
                matches!(validate_project(&project), Err(DocError::Validation(_))),
                "非法 loop_length={bad_len:?} (loop_enabled={enabled}) 必须被拒绝"
            );
        }
    }

    for valid_len in [
        None,
        Some(Tick(1)),
        Some(Tick(TICKS_PER_QUARTER)),
        Some(Tick(TICKS_PER_QUARTER * 8)),
    ] {
        let project = clip_project_with_loop(Tick(TICKS_PER_QUARTER * 4), true, valid_len)?;
        validate_project(&project)?;
    }
    Ok(())
}

#[test]
fn validation_checks_track_and_bus_colors() -> TestResult {
    let max_len_color = "a".repeat(32);
    let valid_colors = [
        "accent",
        "teal",
        "rose-1",
        "dark_blue",
        max_len_color.as_str(),
    ];
    for color in valid_colors {
        let project = Project::new("合法色名")
            .with_bus(Bus::new(BusId::new("bus-ok")?, "总线").with_color(color))
            .with_track(
                Track::new(TrackId::new("trk-ok")?, "轨道", TrackKind::Midi).with_color(color),
            );
        validate_project(&project)?;
    }

    let too_long_color = "a".repeat(33);
    let invalid_colors = [
        "",
        "   ",
        "#ff0000",
        "rgb(0,0,0)",
        "bad color",
        "中文色",
        too_long_color.as_str(),
    ];
    for bad in invalid_colors {
        let bad_track = Project::new("非法轨道色").with_track(
            Track::new(TrackId::new("trk-bad")?, "轨道", TrackKind::Midi).with_color(bad),
        );
        assert!(
            matches!(validate_project(&bad_track), Err(DocError::Validation(_))),
            "非法轨道标签色 `{bad}` 必须被拒绝"
        );

        let bad_bus = Project::new("非法总线色")
            .with_bus(Bus::new(BusId::new("bus-bad")?, "总线").with_color(bad));
        assert!(
            matches!(validate_project(&bad_bus), Err(DocError::Validation(_))),
            "非法总线标签色 `{bad}` 必须被拒绝"
        );
    }
    Ok(())
}
