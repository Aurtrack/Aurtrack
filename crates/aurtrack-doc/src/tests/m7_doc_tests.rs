use aurtrack_core::{
    AssetId, BusId, ClipId, Frame, Gain, GroupId, NodeId, SampleRate, TICKS_PER_QUARTER, Tempo,
    TempoCurve, TempoEventId, Tick, TimeSigEventId, TimeSignature, TrackId,
};
use aurtrack_graph::PRESET_FX_GAIN;

use super::{TestResult, build_rich_project};
use crate::{
    Bus, BusSend, Clip, ClipContent, DeviceSlot, DocError, MediaAsset, Project, SidechainSource,
    TempoEvent, TimeSignatureEvent, Track, TrackKind, master_bus_id, project_schema_json,
    validate_project,
};

fn audio_project_with_content(content: ClipContent) -> Result<Project, super::BoxError> {
    let asset_id = AssetId::new("ast-loop")?;
    let asset = MediaAsset::new(
        asset_id,
        "测试循环",
        "media/loop.wav",
        "0123456789abcdef",
        SampleRate::DEFAULT,
        96_000,
        2,
    );
    let clip = Clip::new(
        ClipId::new("clp-edit")?,
        "编辑片段",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        content,
    );
    let track = Track::new(TrackId::new("trk-audio")?, "音频轨", TrackKind::Audio).with_clip(clip);
    Ok(Project::new("M7 音频测试")
        .with_asset(asset)
        .with_track(track))
}

#[test]
fn legacy_json_missing_m7_fields_deserializes_with_exact_defaults() -> TestResult {
    let base = build_rich_project()?;
    let mut root = serde_json::to_value(&base)?;

    let root_obj = root.as_object_mut().ok_or("工程顶层应为 JSON 对象")?;
    root_obj.remove("tempo_events");
    root_obj.remove("time_sig_events");

    let tracks = root_obj
        .get_mut("tracks")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("工程缺少 tracks 数组")?;

    let mut stripped_audio = 0_usize;
    for track in tracks {
        let track_obj = track.as_object_mut().ok_or("track 应为对象")?;
        if let Some(devices) = track_obj
            .get_mut("devices")
            .and_then(serde_json::Value::as_array_mut)
        {
            for device in devices {
                let dev_obj = device.as_object_mut().ok_or("device 应为对象")?;
                // 默认 None 的 sidechain_source 不应写出多余键。
                assert!(!dev_obj.contains_key("sidechain_source"));
            }
        }
        let clips = track_obj
            .get_mut("clips")
            .and_then(serde_json::Value::as_array_mut)
            .ok_or("track 缺少 clips 数组")?;
        for clip in clips {
            let content = clip
                .get_mut("content")
                .and_then(serde_json::Value::as_object_mut)
                .ok_or("clip 缺少 content 对象")?;
            if content.get("type").and_then(serde_json::Value::as_str) == Some("audio") {
                for key in [
                    "reversed",
                    "playback_rate",
                    "pitch_semitones",
                    "preserve_pitch",
                ] {
                    assert!(content.remove(key).is_some(), "应存在新字段 {key}");
                }
                stripped_audio += 1;
            }
        }
    }
    assert_eq!(stripped_audio, 1);

    let restored: Project = serde_json::from_value(root)?;
    validate_project(&restored)?;
    assert_eq!(restored.tempo_events.len(), 0);
    assert_eq!(restored.time_sig_events.len(), 0);
    assert!(
        restored
            .tracks
            .iter()
            .flat_map(|track| track.devices.iter())
            .all(|dev| dev.sidechain_source().is_none())
    );

    let drums = restored
        .find_track(&TrackId::new("trk-drums")?)
        .ok_or("缺少 trk-drums")?;
    match &drums.clips[0].content {
        ClipContent::Audio {
            reversed,
            playback_rate,
            pitch_semitones,
            preserve_pitch,
            ..
        } => {
            assert!(!*reversed);
            assert_eq!(playback_rate.to_bits(), 1.0_f64.to_bits());
            assert_eq!(pitch_semitones.to_bits(), 0.0_f64.to_bits());
            assert!(!*preserve_pitch);
        },
        ClipContent::Midi { .. } => panic!("预期音频片段"),
    }
    assert_eq!(restored, base);
    Ok(())
}

#[test]
fn audio_clip_editing_builders_boundaries_and_validation() -> TestResult {
    let asset_id = AssetId::new("ast-loop")?;

    // 合法编辑参数与边界值均应通过校验并完整往返序列化。
    for (rate, pitch) in [(0.25, -24.0), (1.0, 0.0), (2.5, 7.5), (4.0, 24.0)] {
        let content = ClipContent::audio(asset_id.clone())
            .with_reversed(true)
            .with_playback_rate(rate)
            .with_pitch_semitones(pitch)
            .with_preserve_pitch(true);
        let project = audio_project_with_content(content)?;
        validate_project(&project)?;

        let json = serde_json::to_string(&project)?;
        let decoded: Project = serde_json::from_str(&json)?;
        assert_eq!(decoded, project);
    }

    // MIDI 片段调用音频编辑 builder 应为安全无操作。
    let midi = ClipContent::midi(Vec::new());
    let untouched = midi
        .clone()
        .with_reversed(true)
        .with_playback_rate(2.0)
        .with_pitch_semitones(12.0)
        .with_preserve_pitch(true);
    assert_eq!(untouched, midi);

    // 非法 playback_rate 必须拒绝。
    for bad_rate in [0.1, 0.0, -1.0, 5.0, f64::NAN, f64::INFINITY] {
        let project = audio_project_with_content(
            ClipContent::audio(asset_id.clone()).with_playback_rate(bad_rate),
        )?;
        assert!(
            matches!(validate_project(&project), Err(DocError::Validation(_))),
            "非法倍速 {bad_rate:?} 应被拒绝"
        );
    }

    // 非法 pitch_semitones 必须拒绝。
    for bad_pitch in [-30.0, 30.0, f64::NAN, f64::NEG_INFINITY] {
        let project = audio_project_with_content(
            ClipContent::audio(asset_id.clone()).with_pitch_semitones(bad_pitch),
        )?;
        assert!(
            matches!(validate_project(&project), Err(DocError::Validation(_))),
            "非法移调 {bad_pitch:?} 应被拒绝"
        );
    }
    Ok(())
}

#[test]
fn valid_sidechain_topologies_and_device_slot_apis_pass_validation() -> TestResult {
    let gain_group = GroupId::new(PRESET_FX_GAIN)?;
    let trk_kick = TrackId::new("trk-kick")?;
    let trk_bass = TrackId::new("trk-bass")?;
    let trk_pad = TrackId::new("trk-pad")?;
    let bus_drums = BusId::new("bus-drums")?;

    // Track A -> sidechain -> Track B（NodeGroup 推子前抽头）
    let bass_comp = DeviceSlot::node_group(NodeId::new("nde-bass-comp")?, gain_group.clone())
        .with_sidechain_source(Some(SidechainSource::Track {
            track_id: trk_kick.clone(),
            pre_fader: true,
        }));
    assert_eq!(
        bass_comp.sidechain_source(),
        Some(&SidechainSource::track(trk_kick.clone(), true))
    );

    // Track 1 -> Bus 1 -> sidechain -> Track 2（CLAP 插件侧链）
    let pad_duck = DeviceSlot::clap_plugin(
        NodeId::new("nde-pad-duck")?,
        "org.aurtrack.fixture.comp",
        "plugins/comp.clap",
        "侧链压缩",
    )
    .with_sidechain_source(Some(SidechainSource::Bus {
        bus_id: bus_drums.clone(),
    }));
    assert_eq!(
        pad_duck.sidechain_source(),
        Some(&SidechainSource::bus(bus_drums.clone()))
    );

    // Bus -> sidechain -> Master（主总线处于末端汇点，不会成环）
    let master_comp = DeviceSlot::node_group(NodeId::new("nde-master-comp")?, gain_group)
        .with_sidechain_source(Some(SidechainSource::bus(bus_drums.clone())));

    let project = Project::new("合法侧链工程")
        .with_bus(Bus::new(bus_drums.clone(), "鼓组总线"))
        .with_track(Track::new(trk_kick, "底鼓", TrackKind::Audio).with_output_bus(bus_drums))
        .with_track(Track::new(trk_bass, "贝斯", TrackKind::Audio).with_device(bass_comp))
        .with_track(Track::new(trk_pad, "铺底", TrackKind::Audio).with_device(pad_duck))
        .with_master_device(master_comp);

    validate_project(&project)?;

    let json = serde_json::to_string(&project)?;
    let decoded: Project = serde_json::from_str(&json)?;
    assert_eq!(decoded, project);

    // 验证清除 sidechain_source 恢复为 None。
    let cleared = decoded.master_devices[0]
        .clone()
        .with_sidechain_source(None);
    assert!(cleared.sidechain_source().is_none());
    Ok(())
}

fn sc_node(
    id: &str,
    group: &GroupId,
    source: SidechainSource,
) -> Result<DeviceSlot, super::BoxError> {
    Ok(DeviceSlot::node_group(NodeId::new(id)?, group.clone()).with_sidechain_source(Some(source)))
}

#[test]
fn sidechain_self_loops_cycles_master_source_and_missing_refs_rejected() -> TestResult {
    let gain = GroupId::new(PRESET_FX_GAIN)?;
    let (trk_a, trk_b) = (TrackId::new("trk-a")?, TrackId::new("trk-b")?);
    let (bus_1, bus_2) = (BusId::new("bus-1")?, BusId::new("bus-2")?);

    let assert_sidechain_cycle = |project: &Project, label: &str| {
        let err = validate_project(project);
        assert!(
            matches!(err, Err(DocError::Validation(ref msg)) if msg.contains("检测到混音路由或侧链环路")),
            "{label} 应被判为混音路由或侧链环路，实测：{err:?}"
        );
    };

    // 1. 轨道自侧链 & 2. 总线自侧链
    let self_track = Project::new("self-track").with_track(
        Track::new(trk_a.clone(), "A", TrackKind::Audio).with_device(sc_node(
            "nde-1",
            &gain,
            SidechainSource::track(trk_a.clone(), true),
        )?),
    );
    assert_sidechain_cycle(&self_track, "轨道自侧链");

    let self_bus = Project::new("self-bus").with_bus(Bus::new(bus_1.clone(), "B1").with_device(
        sc_node("nde-1", &gain, SidechainSource::bus(bus_1.clone()))?,
    ));
    assert_sidechain_cycle(&self_bus, "总线自侧链");

    // 3. Track A <-> Track B 互为侧链
    let mutual_tracks = Project::new("mutual-tracks")
        .with_track(
            Track::new(trk_a.clone(), "A", TrackKind::Audio).with_device(sc_node(
                "nde-a",
                &gain,
                SidechainSource::track(trk_b.clone(), false),
            )?),
        )
        .with_track(
            Track::new(trk_b.clone(), "B", TrackKind::Audio).with_device(sc_node(
                "nde-b",
                &gain,
                SidechainSource::track(trk_a.clone(), false),
            )?),
        );
    assert_sidechain_cycle(&mutual_tracks, "双轨互侧链");

    // 4. Track A -> Bus 1（output_bus / send）-> sidechain -> Track A
    let track_bus_cycle = Project::new("track-bus-cycle")
        .with_bus(Bus::new(bus_1.clone(), "B1"))
        .with_track(
            Track::new(trk_a.clone(), "A", TrackKind::Audio)
                .with_output_bus(bus_1.clone())
                .with_device(sc_node(
                    "nde-a",
                    &gain,
                    SidechainSource::bus(bus_1.clone()),
                )?),
        );
    assert_sidechain_cycle(&track_bus_cycle, "轨输出到总线并由该总线侧链回轨");

    let send_cycle = Project::new("send-cycle")
        .with_bus(Bus::new(bus_1.clone(), "B1"))
        .with_track(
            Track::new(trk_a.clone(), "A", TrackKind::Audio)
                .with_send(BusSend::new(bus_1.clone(), Gain::new(0.5)))
                .with_device(sc_node(
                    "nde-a",
                    &gain,
                    SidechainSource::bus(bus_1.clone()),
                )?),
        );
    assert_sidechain_cycle(&send_cycle, "轨发送到总线并由该总线侧链回轨");

    // 5. Bus 1 -> Bus 2 -> sidechain -> Bus 1
    let bus_sidechain_cycle = Project::new("bus-sc-cycle")
        .with_bus(
            Bus::new(bus_1.clone(), "B1")
                .with_output_bus(bus_2.clone())
                .with_device(sc_node(
                    "nde-b1",
                    &gain,
                    SidechainSource::bus(bus_2.clone()),
                )?),
        )
        .with_bus(Bus::new(bus_2, "B2"));
    assert_sidechain_cycle(&bus_sidechain_cycle, "总线输出与侧链成环");

    // 6. 主总线作为侧链输入源必须拒绝（轨道设备与主总线设备均禁止）
    let master_as_src = Project::new("master-src").with_track(
        Track::new(trk_a, "A", TrackKind::Audio).with_device(sc_node(
            "nde-a",
            &gain,
            SidechainSource::bus(master_bus_id()),
        )?),
    );
    assert!(matches!(
        validate_project(&master_as_src),
        Err(DocError::Validation(_))
    ));

    let master_self_src = Project::new("master-self-src").with_master_device(sc_node(
        "nde-m",
        &gain,
        SidechainSource::bus(master_bus_id()),
    )?);
    assert!(matches!(
        validate_project(&master_self_src),
        Err(DocError::Validation(_))
    ));

    // 7. 缺失 Track / Bus 引用返回 MissingReference
    let missing_trk = Project::new("missing-trk").with_master_device(sc_node(
        "nde-m",
        &gain,
        SidechainSource::track(trk_b, false),
    )?);
    assert!(matches!(
        validate_project(&missing_trk),
        Err(DocError::MissingReference { kind: "track", .. })
    ));

    let missing_bus = Project::new("missing-bus").with_master_device(sc_node(
        "nde-m",
        &gain,
        SidechainSource::bus(bus_1),
    )?);
    assert!(matches!(
        validate_project(&missing_bus),
        Err(DocError::MissingReference { kind: "bus", .. })
    ));
    Ok(())
}

#[test]
fn tempo_and_time_sig_events_compile_tempo_map_and_helpers_work() -> TestResult {
    let t1_id = TempoEventId::new("tmp-ramp")?;
    let t2_id = TempoEventId::new("tmp-fast")?;
    let s1_id = TimeSigEventId::new("tsg-waltz")?;

    // 刻意乱序插入，验证 with_* 自动排序与 find_* 查询。
    let mut project = Project::new("变速变拍工程")
        .with_tempo(Tempo::new(120.0)?)
        .with_time_signature(TimeSignature::new(4, 4)?)
        .with_tempo_event(TempoEvent::new(
            t2_id.clone(),
            Tick(TICKS_PER_QUARTER * 8),
            Tempo::new(180.0)?,
        ))
        .with_tempo_event(
            TempoEvent::new(
                t1_id.clone(),
                Tick(TICKS_PER_QUARTER * 4),
                Tempo::new(120.0)?,
            )
            .with_curve(TempoCurve::Linear),
        )
        .with_time_sig_event(TimeSignatureEvent::new(
            s1_id.clone(),
            Tick(TICKS_PER_QUARTER * 4),
            TimeSignature::new(3, 4)?,
        ));

    validate_project(&project)?;
    assert_eq!(project.tempo_events[0].id, t1_id);
    assert_eq!(project.tempo_events[1].id, t2_id);
    assert_eq!(project.tempo_events[0].curve, TempoCurve::Linear);
    assert_eq!(project.tempo_events[1].curve, TempoCurve::Step);

    assert!(project.find_tempo_event(&t1_id).is_some());
    assert!(project.find_time_sig_event(&s1_id).is_some());
    if let Some(ev) = project.find_tempo_event_mut(&t2_id) {
        ev.bpm = Tempo::new(160.0)?;
    }
    if let Some(ev) = project.find_time_sig_event_mut(&s1_id) {
        ev.signature = TimeSignature::new(6, 8)?;
    }
    assert_eq!(
        project
            .find_tempo_event(&t2_id)
            .map(|ev| ev.bpm.as_f64().to_bits()),
        Some(160.0_f64.to_bits())
    );
    assert_eq!(
        project.find_time_sig_event(&s1_id).map(|ev| ev.signature),
        Some(TimeSignature::new(6, 8)?)
    );

    // 验证编译出的 TempoMap 与线性斜坡中点 BPM、拍号切换一致。
    let map = project.compile_tempo_map();
    assert!(!map.is_constant_tempo());
    assert_eq!(map.tick_to_frame(Tick::ZERO), Frame::ZERO);
    // 第 1 小节（0..3840 tick）恒定 120 BPM，4 拍 = 2.0 秒 = 96_000 帧。
    assert_eq!(
        map.tick_to_frame(Tick(TICKS_PER_QUARTER * 4)),
        Frame(96_000)
    );
    // 线性斜坡（3840..7680 tick 从 120 -> 160 BPM）中点 5760 tick 处应为 140 BPM。
    let mid_bpm = map.bpm_at_tick(Tick(TICKS_PER_QUARTER * 6)).as_f64();
    assert!((mid_bpm - 140.0).abs() < 1e-6);
    assert_eq!(
        map.time_signature_at_tick(Tick::ZERO),
        TimeSignature::new(4, 4)?
    );
    assert_eq!(
        map.time_signature_at_tick(Tick(TICKS_PER_QUARTER * 4)),
        TimeSignature::new(6, 8)?
    );

    // JSON 往返与 Schema 字段检查。
    let json = serde_json::to_string(&project)?;
    let decoded: Project = serde_json::from_str(&json)?;
    assert_eq!(decoded, project);

    let schema_val: serde_json::Value = serde_json::from_str(&project_schema_json()?)?;
    let props = schema_val
        .get("properties")
        .and_then(serde_json::Value::as_object)
        .ok_or("Schema 缺少 properties")?;
    assert!(props.contains_key("tempo_events"));
    assert!(props.contains_key("time_sig_events"));
    Ok(())
}

#[test]
fn invalid_tempo_and_time_sig_events_fail_validation() -> TestResult {
    let tempo_ev = |id: &str, tick: i64, bpm: f64| -> Result<TempoEvent, super::BoxError> {
        Ok(TempoEvent::new(
            TempoEventId::new(id)?,
            Tick(tick),
            Tempo::new(bpm)?,
        ))
    };
    let ts_ev =
        |id: &str, tick: i64, num: u8, den: u8| -> Result<TimeSignatureEvent, super::BoxError> {
            Ok(TimeSignatureEvent::new(
                TimeSigEventId::new(id)?,
                Tick(tick),
                TimeSignature::new(num, den)?,
            ))
        };

    // 速度事件：重复 tick、重复 ID、负刻、越界 BPM
    let dup_tempo_tick = Project::new("dup-t")
        .with_tempo_event(tempo_ev("tmp-1", 960, 100.0)?)
        .with_tempo_event(tempo_ev("tmp-2", 960, 140.0)?);
    assert!(matches!(
        validate_project(&dup_tempo_tick),
        Err(DocError::Validation(_))
    ));

    let dup_tempo_id = Project::new("dup-tid")
        .with_tempo_event(tempo_ev("tmp-dup", 0, 100.0)?)
        .with_tempo_event(tempo_ev("tmp-dup", 960, 140.0)?);
    assert!(matches!(
        validate_project(&dup_tempo_id),
        Err(DocError::DuplicateId {
            kind: "tempo_event",
            ..
        })
    ));

    let neg_tempo = Project::new("neg-t").with_tempo_event(tempo_ev("tmp-neg", -1, 120.0)?);
    assert!(matches!(
        validate_project(&neg_tempo),
        Err(DocError::Validation(_))
    ));

    let bad_bpm: TempoEvent = serde_json::from_str(r#"{"id":"tmp-bad","tick":0,"bpm":5.0}"#)?;
    assert!(matches!(
        validate_project(&Project::new("bad-bpm").with_tempo_event(bad_bpm)),
        Err(DocError::Core(_))
    ));

    // 拍号事件：重复 tick、重复 ID、负刻、非法分母
    let dup_ts_tick = Project::new("dup-ts")
        .with_time_sig_event(ts_ev("tsg-1", 3840, 3, 4)?)
        .with_time_sig_event(ts_ev("tsg-2", 3840, 6, 8)?);
    assert!(matches!(
        validate_project(&dup_ts_tick),
        Err(DocError::Validation(_))
    ));

    let dup_ts_id = Project::new("dup-tsid")
        .with_time_sig_event(ts_ev("tsg-dup", 0, 3, 4)?)
        .with_time_sig_event(ts_ev("tsg-dup", 3840, 6, 8)?);
    assert!(matches!(
        validate_project(&dup_ts_id),
        Err(DocError::DuplicateId {
            kind: "time_sig_event",
            ..
        })
    ));

    let neg_ts = Project::new("neg-ts").with_time_sig_event(ts_ev("tsg-neg", -10, 3, 4)?);
    assert!(matches!(
        validate_project(&neg_ts),
        Err(DocError::Validation(_))
    ));

    let bad_ts: TimeSignatureEvent = serde_json::from_str(
        r#"{"id":"tsg-bad","tick":0,"signature":{"numerator":4,"denominator":3}}"#,
    )?;
    assert!(matches!(
        validate_project(&Project::new("bad-ts").with_time_sig_event(bad_ts)),
        Err(DocError::Core(_))
    ));
    Ok(())
}
