use aurtrack_core::{
    AutomationLaneId, AutomationPointId, BusId, Gain, GroupId, NodeId, Tick, TrackId,
};
use aurtrack_graph::{
    Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PortRef, SocketType,
    node_types,
};

use crate::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, BusIdExt, DeviceSlot,
    DocError, Project, Track, TrackKind, automation_target_bounds, validate_project,
};

use super::{BoxError, TestResult, build_rich_project};

fn pt(id: &str, tick: i64, value: f64) -> Result<AutomationPoint, BoxError> {
    Ok(AutomationPoint::new(
        AutomationPointId::new(id)?,
        Tick(tick),
        value,
    ))
}

fn lane(
    id: &str,
    target: AutomationTarget,
    points: Vec<AutomationPoint>,
) -> Result<AutomationLane, BoxError> {
    Ok(AutomationLane::new(AutomationLaneId::new(id)?, target).with_points(points))
}

fn dev_target(device: &str, key: &str) -> Result<AutomationTarget, BoxError> {
    Ok(AutomationTarget::DeviceParam {
        device_id: NodeId::new(device)?,
        param_key: key.to_owned(),
    })
}

fn validate_single_lane(
    target: AutomationTarget,
    points: Vec<AutomationPoint>,
) -> Result<Result<(), DocError>, BoxError> {
    let project = build_rich_project()?.with_automation_lane(lane("aml-test", target, points)?);
    Ok(validate_project(&project))
}

fn build_unbounded_group_project(socket_type: SocketType) -> Result<Project, BoxError> {
    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(NodeId::new("in")?, node_types::GROUP_INPUT))?;
    graph.add_node(Node::new(NodeId::new("out")?, node_types::GROUP_OUTPUT))?;
    graph.connect(Connection::new(
        PortRef::new(NodeId::new("in")?, "audio"),
        PortRef::new(NodeId::new("out")?, "audio"),
    ))?;
    let group_id = GroupId::new("grp-custom-unbounded")?;
    let interface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("audio", "输入", SocketType::AudioStereo),
            GroupSocket::new("free", "无界参数", socket_type),
        ],
        vec![GroupSocket::new("audio", "输出", SocketType::AudioStereo)],
    );
    let group = NodeGroup::new(group_id.clone(), "无界参数节点组", false, interface, graph);
    let track = Track::new(TrackId::new("trk-u")?, "自定义", TrackKind::Audio)
        .with_device(DeviceSlot::node_group(NodeId::new("nde-u")?, group_id));
    Ok(Project::new("无界测试").with_group(group).with_track(track))
}

#[test]
fn legacy_v1_json_without_automation_field_deserializes_empty_and_defaults_hold() -> TestResult {
    let mut json_value = serde_json::to_value(build_rich_project()?)?;
    let Some(object) = json_value.as_object_mut() else {
        panic!("Project 序列化结果应为 JSON 对象");
    };
    assert!(object.remove("automation").is_some());

    let legacy: Project = serde_json::from_value(json_value)?;
    assert_eq!(legacy.automation, Vec::new());
    validate_project(&legacy)?;

    // 省略 enabled / points 与省略 curve 时应落回默认 true / [] / Linear。
    let minimal: AutomationLane = serde_json::from_str(
        r#"{"id":"aml-min","target":{"type":"master_gain"},"points":[{"id":"amp-1","tick":0,"value":1.0}]}"#,
    )?;
    assert!(minimal.enabled);
    assert_eq!(minimal.points.len(), 1);
    assert_eq!(minimal.points[0].curve, AutomationCurve::Linear);

    let empty: AutomationLane =
        serde_json::from_str(r#"{"id":"aml-empty","target":{"type":"master_pan"}}"#)?;
    assert!(empty.enabled);
    assert_eq!(empty.points, Vec::new());
    Ok(())
}

#[test]
fn target_bounds_match_all_target_kinds() -> TestResult {
    let project = build_rich_project()?;
    let lead = TrackId::new("trk-lead")?;
    let reverb = BusId::new("bus-reverb")?;
    let gain = (0.0, f64::from(Gain::MAX_LINEAR));
    let (pan, mute, unbounded) = ((-1.0, 1.0), (0.0, 1.0), (f64::NEG_INFINITY, f64::INFINITY));

    let cases = [
        (
            AutomationTarget::TrackGain {
                track_id: lead.clone(),
            },
            gain,
        ),
        (
            AutomationTarget::TrackPan {
                track_id: lead.clone(),
            },
            pan,
        ),
        (
            AutomationTarget::TrackMute {
                track_id: lead.clone(),
            },
            mute,
        ),
        (
            AutomationTarget::TrackSendGain {
                track_id: lead,
                target_bus_id: reverb.clone(),
            },
            gain,
        ),
        (
            AutomationTarget::BusGain {
                bus_id: reverb.clone(),
            },
            gain,
        ),
        (
            AutomationTarget::BusPan {
                bus_id: reverb.clone(),
            },
            pan,
        ),
        (AutomationTarget::BusMute { bus_id: reverb }, mute),
        (AutomationTarget::MasterGain, gain),
        (AutomationTarget::MasterPan, pan),
        (dev_target("nde-lead-lpf", "cutoff")?, (20.0, 20_000.0)),
        (dev_target("nde-bus-delay", "mix")?, (0.0, 1.0)),
        (dev_target("nde-audio-clap", "0")?, unbounded),
    ];
    for (target, expected) in &cases {
        assert_eq!(automation_target_bounds(&project, target)?, *expected);
    }
    Ok(())
}

#[test]
fn valid_lanes_pass_validation_and_json_round_trip() -> TestResult {
    let lead = TrackId::new("trk-lead")?;
    let reverb = BusId::new("bus-reverb")?;
    let max_gain = f64::from(Gain::MAX_LINEAR);

    let lanes = vec![
        lane(
            "aml-trk-gain",
            AutomationTarget::TrackGain {
                track_id: lead.clone(),
            },
            vec![
                pt("amp-1", 0, 0.0)?,
                pt("amp-2", 960, 1.0)?.with_curve(AutomationCurve::Smooth),
                pt("amp-3", 1920, max_gain)?,
            ],
        )?,
        lane(
            "aml-trk-pan",
            AutomationTarget::TrackPan {
                track_id: lead.clone(),
            },
            vec![pt("amp-4", 0, -1.0)?, pt("amp-5", 480, 1.0)?],
        )?,
        lane(
            "aml-trk-mute",
            AutomationTarget::TrackMute {
                track_id: lead.clone(),
            },
            vec![
                pt("amp-6", 0, 0.0)?.with_curve(AutomationCurve::Step),
                pt("amp-7", 960, 1.0)?,
            ],
        )?,
        lane(
            "aml-send",
            AutomationTarget::TrackSendGain {
                track_id: lead,
                target_bus_id: reverb.clone(),
            },
            vec![pt("amp-8", 0, 0.25)?, pt("amp-9", 1920, 0.75)?],
        )?,
        lane(
            "aml-bus-gain",
            AutomationTarget::BusGain { bus_id: reverb },
            vec![pt("amp-10", 0, 0.8)?],
        )?,
        lane("aml-master-gain", AutomationTarget::MasterGain, Vec::new())?.with_enabled(false),
        lane(
            "aml-lpf-cutoff",
            dev_target("nde-lead-lpf", "cutoff")?,
            vec![pt("amp-11", 0, 200.0)?, pt("amp-12", 3840, 12_000.0)?],
        )?,
        lane(
            "aml-bus-delay-mix",
            dev_target("nde-bus-delay", "mix")?,
            vec![pt("amp-13", 0, 0.1)?, pt("amp-14", 960, 0.9)?],
        )?,
        lane(
            "aml-clap-0",
            dev_target("nde-audio-clap", "0")?,
            vec![pt("amp-15", 0, -12.5)?, pt("amp-16", 960, 42_000.0)?],
        )?,
    ];

    let mut project = build_rich_project()?;
    for item in lanes {
        project = project.with_automation_lane(item);
    }
    let master_id = AutomationLaneId::new("aml-master-gain")?;
    assert!(project.find_automation_lane(&master_id).is_some());
    assert!(project.find_automation_lane_mut(&master_id).is_some());

    validate_project(&project)?;
    let decoded: Project = serde_json::from_str(&serde_json::to_string(&project)?)?;
    assert_eq!(decoded, project);
    Ok(())
}

#[test]
fn unbounded_control_and_int_sockets_and_sort_points_work() -> TestResult {
    for socket_type in [SocketType::Control, SocketType::Int] {
        let target = dev_target("nde-u", "free")?;
        let project = build_unbounded_group_project(socket_type)?.with_automation_lane(lane(
            "aml-u",
            target.clone(),
            vec![
                pt("amp-u1", 0, -5_000_000.0)?,
                pt("amp-u2", 960, 5_000_000.0)?,
            ],
        )?);
        assert_eq!(
            automation_target_bounds(&project, &target)?,
            (f64::NEG_INFINITY, f64::INFINITY)
        );
        validate_project(&project)?;
    }

    let mut unsorted = lane(
        "aml-sort",
        AutomationTarget::MasterGain,
        vec![
            pt("amp-b", 960, 1.0)?,
            pt("amp-z", 0, 0.2)?,
            pt("amp-a", 960, 0.8)?,
            pt("amp-m", 480, 0.5)?,
        ],
    )?;
    unsorted.sort_points();
    let ordered: Vec<&str> = unsorted.points.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ordered, vec!["amp-z", "amp-m", "amp-a", "amp-b"]);
    Ok(())
}

#[test]
fn rejects_duplicate_and_invalid_ids_and_duplicate_targets() -> TestResult {
    let dup_lane = build_rich_project()?
        .with_automation_lane(lane("aml-dup", AutomationTarget::MasterGain, Vec::new())?)
        .with_automation_lane(lane("aml-dup", AutomationTarget::MasterPan, Vec::new())?);
    assert!(matches!(
        validate_project(&dup_lane),
        Err(DocError::DuplicateId {
            kind: "automation_lane",
            ..
        })
    ));

    let dup_target = build_rich_project()?
        .with_automation_lane(lane("aml-1", AutomationTarget::MasterGain, Vec::new())?)
        .with_automation_lane(lane("aml-2", AutomationTarget::MasterGain, Vec::new())?);
    assert!(matches!(
        validate_project(&dup_target),
        Err(DocError::Validation(_))
    ));

    let dup_point = build_rich_project()?
        .with_automation_lane(lane(
            "aml-1",
            AutomationTarget::MasterGain,
            vec![pt("amp-shared", 0, 1.0)?],
        )?)
        .with_automation_lane(lane(
            "aml-2",
            AutomationTarget::MasterPan,
            vec![pt("amp-shared", 960, 0.0)?],
        )?);
    assert!(matches!(
        validate_project(&dup_point),
        Err(DocError::DuplicateId {
            kind: "automation_point",
            ..
        })
    ));

    let bad_id_lane: AutomationLane =
        serde_json::from_str(r#"{"id":"bad/id","target":{"type":"master_gain"}}"#)?;
    let bad_id_project = build_rich_project()?.with_automation_lane(bad_id_lane);
    assert!(matches!(
        validate_project(&bad_id_project),
        Err(DocError::Core(_))
    ));
    Ok(())
}

#[test]
fn rejects_missing_or_invalid_automation_targets() -> TestResult {
    let missing_cases = [
        (
            AutomationTarget::TrackGain {
                track_id: TrackId::new("trk-missing")?,
            },
            "track",
        ),
        (
            AutomationTarget::BusGain {
                bus_id: BusId::new("bus-missing")?,
            },
            "bus",
        ),
        // 主总线不在 `project.buses` 中，应使用 `MasterGain` / `MasterPan`。
        (
            AutomationTarget::BusGain {
                bus_id: BusId::master(),
            },
            "bus",
        ),
        (
            AutomationTarget::TrackSendGain {
                track_id: TrackId::new("trk-drums")?,
                target_bus_id: BusId::new("bus-reverb")?,
            },
            "send",
        ),
        (dev_target("nde-ghost", "cutoff")?, "device"),
        (dev_target("nde-lead-lpf", "nonexistent")?, "param"),
    ];
    for (target, expected_kind) in missing_cases {
        let result = validate_single_lane(target, Vec::new())?;
        assert!(matches!(
            result,
            Err(DocError::MissingReference { kind, .. }) if kind == expected_kind
        ));
    }

    for (device, key) in [("nde-lead-lpf", "audio"), ("nde-lead-synth", "note")] {
        let result = validate_single_lane(dev_target(device, key)?, Vec::new())?;
        assert!(matches!(result, Err(DocError::Validation(_))));
    }
    for bad_key in ["gain", "-1", "", "4294967296"] {
        let result = validate_single_lane(dev_target("nde-audio-clap", bad_key)?, Vec::new())?;
        assert!(matches!(result, Err(DocError::Validation(_))));
    }
    Ok(())
}

#[test]
fn rejects_invalid_point_values_and_ticks() -> TestResult {
    let lead = TrackId::new("trk-lead")?;
    let max_gain = f64::from(Gain::MAX_LINEAR);

    let out_of_range = [
        (
            AutomationTarget::TrackGain {
                track_id: lead.clone(),
            },
            -0.01,
        ),
        (
            AutomationTarget::TrackGain {
                track_id: lead.clone(),
            },
            max_gain + 0.01,
        ),
        (AutomationTarget::TrackPan { track_id: lead }, -1.01),
        (dev_target("nde-lead-lpf", "cutoff")?, 19.9),
        (dev_target("nde-lead-lpf", "cutoff")?, 20_000.1),
    ];
    for (target, value) in out_of_range {
        let result = validate_single_lane(target, vec![pt("amp-1", 0, value)?])?;
        assert!(matches!(result, Err(DocError::Validation(_))));
    }

    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let result = validate_single_lane(
            dev_target("nde-audio-clap", "0")?,
            vec![pt("amp-1", 0, value)?],
        )?;
        assert!(matches!(result, Err(DocError::Validation(_))));
    }

    let bad_tick_sequences = [
        vec![pt("amp-1", -1, 1.0)?],
        vec![pt("amp-1", 960, 1.0)?, pt("amp-2", 480, 0.5)?],
        vec![pt("amp-1", 960, 1.0)?, pt("amp-2", 960, 0.5)?],
    ];
    for points in bad_tick_sequences {
        let result = validate_single_lane(AutomationTarget::MasterGain, points)?;
        assert!(matches!(result, Err(DocError::Validation(_))));
    }
    Ok(())
}
