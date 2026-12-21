//! Milestone 7 桌面快照测试：音频片段变速/倒放/移调字段、侧链输入递归探测与速度/拍号事件映射。

use aurtrack_core::{
    AssetId, BusId, ClipId, GroupId, NodeId, Tempo, TempoCurve, TempoEventId, Tick, TimeSigEventId,
    TimeSignature, TrackId,
};
use aurtrack_doc::{
    Bus, Clip, ClipContent, DeviceSlot, Project, SidechainSource, TempoEvent, TimeSignatureEvent,
    Track, TrackKind,
};
use aurtrack_graph::{
    Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PRESET_FX_GAIN,
    PRESET_FX_SIDECHAIN_COMPRESSOR, PortRef, SocketType, node_types,
};

use crate::snapshot::project_to_dto;

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    result.unwrap_or_else(|err| panic!("{ctx}：{err}"))
}

fn build_sidechain_wrapper_group(wrapper_id: GroupId, inner_id: GroupId) -> NodeGroup {
    let in_id = must_ok(NodeId::new("in"), "in id");
    let sub_id = must_ok(NodeId::new("sub_sc"), "sub id");
    let out_id = must_ok(NodeId::new("out"), "out id");
    let mut graph = NodeGraph::new();
    for node in [
        Node::new(in_id.clone(), node_types::GROUP_INPUT),
        Node::new(sub_id.clone(), node_types::NODE_GROUP).with_group_ref(inner_id),
        Node::new(out_id.clone(), node_types::GROUP_OUTPUT),
    ] {
        must_ok(graph.add_node(node), "添加包装节点失败");
    }
    must_ok(
        graph.connect(Connection::new(
            PortRef::new(in_id, "audio"),
            PortRef::new(sub_id.clone(), "audio"),
        )),
        "连接输入失败",
    );
    must_ok(
        graph.connect(Connection::new(
            PortRef::new(sub_id, "audio"),
            PortRef::new(out_id, "audio"),
        )),
        "连接输出失败",
    );
    NodeGroup::new(
        wrapper_id,
        "嵌套侧链压缩包装组",
        false,
        NodeGroupInterface::new(
            vec![GroupSocket::new("audio", "输入", SocketType::AudioStereo)],
            vec![GroupSocket::new("audio", "输出", SocketType::AudioStereo)],
        ),
        graph,
    )
}

#[test]
fn snapshot_maps_m7_clip_stretch_sidechain_transitive_and_tempo_events() {
    let src_id = must_ok(TrackId::new("trk-src"), "src track id");
    let dst_id = must_ok(TrackId::new("trk-dst"), "dst track id");
    let bus_key_id = must_ok(BusId::new("bus-key"), "bus key id");
    let sc_gid = must_ok(GroupId::new(PRESET_FX_SIDECHAIN_COMPRESSOR), "sc gid");
    let gain_gid = must_ok(GroupId::new(PRESET_FX_GAIN), "gain gid");
    let wrapper_gid = must_ok(GroupId::new("user.sc_wrapper"), "wrapper gid");
    let t0 = must_ok(Tempo::new(100.0), "t0");
    let t1 = must_ok(Tempo::new(160.0), "t1");
    let sig34 = must_ok(TimeSignature::new(3, 4), "3/4");

    let audio_clip = Clip::new(
        ClipId::generate(),
        "拉伸片段",
        Tick(0),
        Tick(960),
        ClipContent::audio(AssetId::generate())
            .with_reversed(true)
            .with_playback_rate(1.5)
            .with_pitch_semitones(-3.0)
            .with_preserve_pitch(true),
    );
    let trk_src = Track::new(src_id.clone(), "源轨", TrackKind::Midi)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "MIDI",
            Tick(0),
            Tick(960),
            Vec::new(),
        ))
        .with_device(DeviceSlot::node_group(NodeId::generate(), gain_gid));
    let trk_dst = Track::new(dst_id, "侧链轨", TrackKind::Audio)
        .with_clip(audio_clip)
        .with_device(
            DeviceSlot::node_group(NodeId::generate(), sc_gid.clone())
                .with_sidechain_source(Some(SidechainSource::track(src_id, true))),
        )
        .with_device(
            DeviceSlot::node_group(NodeId::generate(), wrapper_gid.clone())
                .with_sidechain_source(Some(SidechainSource::bus(bus_key_id.clone()))),
        );

    let project = Project::new("M7快照")
        .with_group(build_sidechain_wrapper_group(wrapper_gid, sc_gid))
        .with_bus(Bus::new(bus_key_id, "Key Bus"))
        .with_track(trk_src)
        .with_track(trk_dst)
        .with_tempo_event(
            TempoEvent::new(TempoEventId::generate(), Tick(0), t0).with_curve(TempoCurve::Linear),
        )
        .with_tempo_event(TempoEvent::new(TempoEventId::generate(), Tick(3840), t1))
        .with_time_sig_event(TimeSignatureEvent::new(
            TimeSigEventId::generate(),
            Tick(3840),
            sig34,
        ));

    let dto = project_to_dto(&project, "proj-m7");

    // 1. MIDI 片段默认拉伸字段与音频片段实际拉伸/倒放/移调字段。
    let midi_clip = &dto.tracks[0].clips[0];
    assert!(!midi_clip.reversed);
    assert_eq!(midi_clip.playback_rate, 1.0);
    assert_eq!(midi_clip.pitch_semitones, 0.0);
    assert!(!midi_clip.preserve_pitch);

    let sc_clip = &dto.tracks[1].clips[0];
    assert!(sc_clip.reversed);
    assert_eq!(sc_clip.playback_rate, 1.5);
    assert_eq!(sc_clip.pitch_semitones, -3.0);
    assert!(sc_clip.preserve_pitch);

    // 2. 直接与传递嵌套子图的 has_sidechain_input 与 track/bus 侧链源映射。
    assert!(!dto.tracks[0].devices[0].has_sidechain_input);
    assert!(dto.tracks[0].devices[0].sidechain_source.is_none());

    let direct_sc = &dto.tracks[1].devices[0];
    assert!(direct_sc.has_sidechain_input);
    let Some(track_src) = direct_sc.sidechain_source.as_ref() else {
        panic!("缺少轨道侧链源 DTO");
    };
    assert_eq!(
        (
            track_src.kind.as_str(),
            track_src.id.as_str(),
            track_src.pre_fader
        ),
        ("track", "trk-src", true)
    );

    let nested_sc = &dto.tracks[1].devices[1];
    assert!(nested_sc.has_sidechain_input);
    let Some(bus_src) = nested_sc.sidechain_source.as_ref() else {
        panic!("缺少总线侧链源 DTO");
    };
    assert_eq!(
        (
            bus_src.kind.as_str(),
            bus_src.id.as_str(),
            bus_src.pre_fader
        ),
        ("bus", "bus-key", false)
    );

    // 3. 速度与拍号事件映射。
    assert_eq!(dto.tempo_events.len(), 2);
    assert_eq!(
        (
            dto.tempo_events[0].tick,
            dto.tempo_events[0].bpm,
            dto.tempo_events[0].curve.as_str(),
        ),
        (0.0, 100.0, "linear")
    );
    assert_eq!(
        (
            dto.tempo_events[1].tick,
            dto.tempo_events[1].bpm,
            dto.tempo_events[1].curve.as_str(),
        ),
        (3840.0, 160.0, "step")
    );
    assert_eq!(dto.time_sig_events.len(), 1);
    assert_eq!(
        (
            dto.time_sig_events[0].tick,
            dto.time_sig_events[0].numerator,
            dto.time_sig_events[0].denominator,
        ),
        (3840.0, 3, 4)
    );
}
