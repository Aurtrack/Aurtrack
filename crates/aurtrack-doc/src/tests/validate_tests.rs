use aurtrack_core::{
    AssetId, BusId, ClipId, Gain, GroupId, MidiPitch, NodeId, NoteId, Tick, TrackId,
};
use aurtrack_graph::{
    GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PRESET_FX_GAIN,
    PRESET_SYNTH_BASIC, SocketType, node_types,
};

use crate::{
    Bus, BusIdExt, BusSend, Clip, ClipContent, DeviceSlot, DocError, Note, PROJECT_FORMAT_VERSION,
    Project, Track, TrackKind, validate_project,
};

use super::{TestResult, build_rich_project};

#[test]
fn rich_project_passes_validation() -> TestResult {
    let project = build_rich_project()?;
    validate_project(&project)?;
    Ok(())
}

#[test]
fn rejects_unsupported_format_version_and_invalid_bars_or_loop() -> TestResult {
    let mut bad_version = Project::new("版本超前");
    bad_version.format_version = PROJECT_FORMAT_VERSION + 1;
    assert!(matches!(
        validate_project(&bad_version),
        Err(DocError::UnsupportedFormatVersion {
            found: 2,
            supported: 1
        })
    ));

    let zero_bars = Project::new("零小节").with_length_bars(0);
    assert!(matches!(
        validate_project(&zero_bars),
        Err(DocError::Validation(_))
    ));

    let neg_loop = Project::new("负循环").with_loop_range(false, Tick(-1), Tick(960));
    assert!(matches!(
        validate_project(&neg_loop),
        Err(DocError::Validation(_))
    ));

    let empty_loop = Project::new("空循环").with_loop_range(false, Tick(960), Tick(960));
    assert!(matches!(
        validate_project(&empty_loop),
        Err(DocError::Validation(_))
    ));

    // 已启用循环且超过工程总长必须拒绝；未启用时仅要求 `0 <= loop_start < loop_end`。
    let over_active = Project::new("超界循环")
        .with_length_bars(1)
        .with_loop_range(true, Tick::ZERO, Tick(960 * 4 * 4));
    assert!(matches!(
        validate_project(&over_active),
        Err(DocError::Validation(_))
    ));

    let over_inactive = Project::new("未启用超界")
        .with_length_bars(1)
        .with_loop_range(false, Tick::ZERO, Tick(960 * 4 * 4));
    validate_project(&over_inactive)?;
    Ok(())
}

#[test]
fn rejects_duplicate_track_clip_note_bus_and_node_ids() -> TestResult {
    // 重复轨道 ID。
    let dup_track_id = TrackId::new("trk-dup")?;
    let dup_tracks = Project::new("重复轨道")
        .with_track(Track::new(dup_track_id.clone(), "A", TrackKind::Midi))
        .with_track(Track::new(dup_track_id, "B", TrackKind::Midi));
    assert!(matches!(
        validate_project(&dup_tracks),
        Err(DocError::DuplicateId { kind: "track", .. })
    ));

    // 跨轨道重复片段 ID。
    let dup_clip_id = ClipId::new("clp-dup")?;
    let dup_clips = Project::new("重复片段")
        .with_track(
            Track::new(TrackId::generate(), "A", TrackKind::Midi).with_clip(Clip::new_midi(
                dup_clip_id.clone(),
                "C1",
                Tick::ZERO,
                Tick(960),
                Vec::new(),
            )),
        )
        .with_track(
            Track::new(TrackId::generate(), "B", TrackKind::Midi).with_clip(Clip::new_midi(
                dup_clip_id,
                "C2",
                Tick::ZERO,
                Tick(960),
                Vec::new(),
            )),
        );
    assert!(matches!(
        validate_project(&dup_clips),
        Err(DocError::DuplicateId { kind: "clip", .. })
    ));

    // 重复音符 ID。
    let dup_note_id = NoteId::new("nte-dup")?;
    let dup_notes = Project::new("重复音符").with_track(
        Track::new(TrackId::generate(), "MIDI", TrackKind::Midi).with_clip(Clip::new_midi(
            ClipId::generate(),
            "Clip",
            Tick::ZERO,
            Tick(1920),
            vec![
                Note::new(dup_note_id.clone(), MidiPitch::C4, Tick::ZERO, Tick(480)),
                Note::new(dup_note_id, MidiPitch::A4, Tick(480), Tick(480)),
            ],
        )),
    );
    assert!(matches!(
        validate_project(&dup_notes),
        Err(DocError::DuplicateId { kind: "note", .. })
    ));

    // 重复自定义总线 ID 与占用保留主总线 ID。
    let dup_bus_id = BusId::new("bus-fx")?;
    let dup_buses = Project::new("重复总线")
        .with_bus(Bus::new(dup_bus_id.clone(), "FX1"))
        .with_bus(Bus::new(dup_bus_id, "FX2"));
    assert!(matches!(
        validate_project(&dup_buses),
        Err(DocError::DuplicateId { kind: "bus", .. })
    ));

    let reserved_master = Project::new("占用主总线").with_bus(Bus::new(BusId::master(), "非法主"));
    assert!(matches!(
        validate_project(&reserved_master),
        Err(DocError::DuplicateId { kind: "bus", .. })
    ));

    // 跨总线与轨道重复设备槽 NodeId。
    let shared_node_id = NodeId::new("nde-shared")?;
    let fx_gain = GroupId::new(PRESET_FX_GAIN)?;
    let dup_nodes = Project::new("重复节点")
        .with_bus(
            Bus::new(BusId::new("bus-aux")?, "Aux").with_device(DeviceSlot::node_group(
                shared_node_id.clone(),
                fx_gain.clone(),
            )),
        )
        .with_track(
            Track::new(TrackId::generate(), "Track", TrackKind::Midi)
                .with_device(DeviceSlot::node_group(shared_node_id, fx_gain)),
        );
    assert!(matches!(
        validate_project(&dup_nodes),
        Err(DocError::DuplicateId { kind: "node", .. })
    ));
    Ok(())
}

#[test]
fn rejects_non_positive_note_duration_and_clip_kind_mismatch() {
    let zero_note = Project::new("零时值音符").with_track(
        Track::new(TrackId::generate(), "MIDI", TrackKind::Midi).with_clip(Clip::new_midi(
            ClipId::generate(),
            "Clip",
            Tick::ZERO,
            Tick(960),
            vec![Note::new(
                NoteId::generate(),
                MidiPitch::C4,
                Tick::ZERO,
                Tick::ZERO,
            )],
        )),
    );
    assert!(matches!(
        validate_project(&zero_note),
        Err(DocError::Validation(_))
    ));

    let mismatched = Project::new("轨道片段类型不匹配").with_track(
        Track::new(TrackId::generate(), "MIDI", TrackKind::Midi).with_clip(Clip::new(
            ClipId::generate(),
            "误放音频",
            Tick::ZERO,
            Tick(960),
            ClipContent::audio(AssetId::generate()),
        )),
    );
    assert!(matches!(
        validate_project(&mismatched),
        Err(DocError::Validation(_))
    ));
}

#[test]
fn rejects_missing_asset_bus_and_group_references() -> TestResult {
    let missing_asset = Project::new("缺失素材").with_track(
        Track::new(TrackId::generate(), "Audio", TrackKind::Audio).with_clip(Clip::new_audio(
            ClipId::generate(),
            "Clip",
            Tick::ZERO,
            Tick(960),
            AssetId::new("ast-missing")?,
        )),
    );
    assert!(matches!(
        validate_project(&missing_asset),
        Err(DocError::MissingReference { kind: "asset", .. })
    ));

    let missing_output_bus = Project::new("缺失输出总线").with_track(
        Track::new(TrackId::generate(), "Track", TrackKind::Midi)
            .with_output_bus(BusId::new("bus-ghost")?),
    );
    assert!(matches!(
        validate_project(&missing_output_bus),
        Err(DocError::MissingReference { kind: "bus", .. })
    ));

    let missing_send_bus = Project::new("缺失发送总线").with_track(
        Track::new(TrackId::generate(), "Track", TrackKind::Midi)
            .with_send(BusSend::new(BusId::new("bus-ghost")?, Gain::new(0.5))),
    );
    assert!(matches!(
        validate_project(&missing_send_bus),
        Err(DocError::MissingReference { kind: "bus", .. })
    ));

    let missing_group = Project::new("缺失节点组").with_track(
        Track::new(TrackId::generate(), "Track", TrackKind::Midi).with_device(
            DeviceSlot::node_group(NodeId::generate(), GroupId::new("grp-missing")?),
        ),
    );
    assert!(matches!(
        validate_project(&missing_group),
        Err(DocError::MissingReference { kind: "group", .. })
    ));

    // 设备槽参数超界与非有限数拒绝。
    let out_of_range = Project::new("参数超界").with_track(
        Track::new(TrackId::generate(), "Synth", TrackKind::Midi).with_device(
            DeviceSlot::node_group(NodeId::generate(), GroupId::new(PRESET_SYNTH_BASIC)?)
                .with_node_param("cutoff", 99_999.0),
        ),
    );
    assert!(matches!(
        validate_project(&out_of_range),
        Err(DocError::Validation(_))
    ));
    Ok(())
}

#[test]
fn rejects_invalid_node_group_library_via_aurtrack_graph() -> TestResult {
    // 构造一个缺少 `group.output` 的非法节点组并加入工程，验证委托 `validate_group_library` 生效。
    let mut broken_graph = NodeGraph::new();
    broken_graph.add_node(Node::new(NodeId::new("in")?, node_types::GROUP_INPUT))?;
    let broken_group = NodeGroup::new(
        GroupId::new("grp-broken")?,
        "损坏节点组",
        false,
        NodeGroupInterface::new(
            vec![GroupSocket::new("audio", "输入", SocketType::AudioStereo)],
            vec![GroupSocket::new("audio", "输出", SocketType::AudioStereo)],
        ),
        broken_graph,
    );

    let project = Project::new("损坏组库").with_group(broken_group);
    assert!(matches!(
        validate_project(&project),
        Err(DocError::Graph(_))
    ));
    Ok(())
}
