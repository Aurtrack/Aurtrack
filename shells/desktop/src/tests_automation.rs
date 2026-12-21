use std::fmt::Display;
use std::path::Path;

use aurtrack_core::{
    AutomationLaneId, AutomationPointId, BusId, Gain, GroupId, NodeId, ParameterUnit, Tick, TrackId,
};
use aurtrack_doc::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, Bus, BusSend, DeviceSlot,
    Project, Track, TrackKind, validate_project,
};
use aurtrack_graph::{
    GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PRESET_FX_LOWPASS, SocketType,
    node_types,
};

use crate::dto::AutomationLaneDto;
use crate::snapshot::project_to_dto;

fn must<T, E: Display>(result: Result<T, E>, context: &str) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("{context}：{err}"),
    }
}

fn lane_id(raw: &str) -> AutomationLaneId {
    must(AutomationLaneId::new(raw), "自动化通道 ID 非法")
}

fn point_id(raw: &str) -> AutomationPointId {
    must(AutomationPointId::new(raw), "自动化控制点 ID 非法")
}

fn assert_close(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{label} 不匹配：actual={actual}, expected={expected}"
    );
}

fn find_lane<'a>(lanes: &'a [AutomationLaneDto], id: &str) -> &'a AutomationLaneDto {
    let Some(found) = lanes.iter().find(|lane| lane.id == id) else {
        panic!("快照缺少自动化通道 `{id}`");
    };
    found
}

fn build_unbounded_test_group() -> NodeGroup {
    let mut free = GroupSocket::new("free", "自由偏移", SocketType::Control);
    free.unit = ParameterUnit::Milliseconds;
    let single = GroupSocket::new("single", "单点偏移", SocketType::Control);
    let mut lower_only = GroupSocket::new("lower_only", "正向增益", SocketType::Control);
    lower_only.min = Some(0.0);
    let mut upper_only = GroupSocket::new("upper_only", "负向衰减", SocketType::Control);
    upper_only.max = Some(10.0);
    let mut graph = NodeGraph::default();
    let in_id = must(NodeId::new("g_in"), "节点 ID 非法");
    let out_id = must(NodeId::new("g_out"), "节点 ID 非法");
    graph
        .nodes
        .insert(in_id.clone(), Node::new(in_id, node_types::GROUP_INPUT));
    graph
        .nodes
        .insert(out_id.clone(), Node::new(out_id, node_types::GROUP_OUTPUT));
    let interface = NodeGroupInterface::new(vec![free, single, lower_only, upper_only], Vec::new());
    NodeGroup::new(
        must(GroupId::new("custom-unbounded"), "节点组 ID 非法"),
        "测试自定义组",
        false,
        interface,
        graph,
    )
}

fn build_automation_test_project() -> Project {
    let track_id = must(TrackId::new("trk-1"), "轨道 ID 非法");
    let bus_id = must(BusId::new("bus-reverb"), "总线 ID 非法");
    let lpf_id = must(NodeId::new("dev-lpf"), "设备 ID 非法");
    let clap_id = must(NodeId::new("dev-clap"), "CLAP 设备 ID 非法");
    let custom_id = must(NodeId::new("dev-custom"), "自定义设备 ID 非法");

    let track = Track::new(track_id.clone(), "主奏合成器", TrackKind::Midi)
        .with_send(BusSend::new(bus_id.clone(), Gain::new(0.5)))
        .with_device(DeviceSlot::node_group(
            lpf_id.clone(),
            must(GroupId::new(PRESET_FX_LOWPASS), "预设组 ID 非法"),
        ))
        .with_device(DeviceSlot::node_group(
            custom_id.clone(),
            must(GroupId::new("custom-unbounded"), "自定义组 ID 非法"),
        ))
        .with_device(DeviceSlot::clap_plugin(
            clap_id.clone(),
            "org.aurtrack.fixture",
            "/plugins/fixture.clap",
            "CLAP",
        ));

    let project = Project::new("自动化测试工程")
        .with_group(build_unbounded_test_group())
        .with_bus(Bus::new(bus_id.clone(), "混响总线"))
        .with_track(track);

    build_mixer_lanes(&track_id, &bus_id)
        .into_iter()
        .chain(build_device_lanes(lpf_id, &custom_id, clap_id))
        .fold(project, Project::with_automation_lane)
}

fn build_mixer_lanes(track_id: &TrackId, bus_id: &BusId) -> Vec<AutomationLane> {
    vec![
        AutomationLane::new(
            lane_id("lane-gain"),
            AutomationTarget::TrackGain {
                track_id: track_id.clone(),
            },
        )
        .with_points(vec![
            AutomationPoint::new(point_id("pt-1"), Tick(0), 0.25),
            AutomationPoint::new(point_id("pt-2"), Tick(960), 1.0)
                .with_curve(AutomationCurve::Smooth),
        ]),
        AutomationLane::new(
            lane_id("lane-pan"),
            AutomationTarget::TrackPan {
                track_id: track_id.clone(),
            },
        )
        .with_points(vec![
            AutomationPoint::new(point_id("pt-3"), Tick(480), -0.5)
                .with_curve(AutomationCurve::Step),
        ]),
        AutomationLane::new(
            lane_id("lane-mute"),
            AutomationTarget::TrackMute {
                track_id: track_id.clone(),
            },
        ),
        AutomationLane::new(
            lane_id("lane-send"),
            AutomationTarget::TrackSendGain {
                track_id: track_id.clone(),
                target_bus_id: bus_id.clone(),
            },
        ),
        AutomationLane::new(
            lane_id("lane-bus-gain"),
            AutomationTarget::BusGain {
                bus_id: bus_id.clone(),
            },
        ),
        AutomationLane::new(
            lane_id("lane-bus-pan"),
            AutomationTarget::BusPan {
                bus_id: bus_id.clone(),
            },
        ),
        AutomationLane::new(
            lane_id("lane-bus-mute"),
            AutomationTarget::BusMute {
                bus_id: bus_id.clone(),
            },
        ),
        AutomationLane::new(lane_id("lane-master"), AutomationTarget::MasterGain),
        AutomationLane::new(lane_id("lane-master-pan"), AutomationTarget::MasterPan),
    ]
}

fn build_device_lanes(lpf_id: NodeId, custom_id: &NodeId, clap_id: NodeId) -> Vec<AutomationLane> {
    vec![
        AutomationLane::new(
            lane_id("lane-lpf"),
            AutomationTarget::DeviceParam {
                device_id: lpf_id,
                param_key: "cutoff".to_owned(),
            },
        )
        .with_enabled(false)
        .with_points(vec![AutomationPoint::new(
            point_id("pt-4"),
            Tick(1920),
            1200.0,
        )]),
        AutomationLane::new(
            lane_id("lane-free"),
            AutomationTarget::DeviceParam {
                device_id: custom_id.clone(),
                param_key: "free".to_owned(),
            },
        )
        .with_points(vec![
            AutomationPoint::new(point_id("pt-5"), Tick(0), -10.0),
            AutomationPoint::new(point_id("pt-6"), Tick(960), 30.0),
        ]),
        AutomationLane::new(
            lane_id("lane-single"),
            AutomationTarget::DeviceParam {
                device_id: custom_id.clone(),
                param_key: "single".to_owned(),
            },
        )
        .with_points(vec![AutomationPoint::new(point_id("pt-7"), Tick(0), 100.0)]),
        AutomationLane::new(
            lane_id("lane-lower"),
            AutomationTarget::DeviceParam {
                device_id: custom_id.clone(),
                param_key: "lower_only".to_owned(),
            },
        )
        .with_points(vec![AutomationPoint::new(point_id("pt-8"), Tick(0), 50.0)]),
        AutomationLane::new(
            lane_id("lane-upper"),
            AutomationTarget::DeviceParam {
                device_id: custom_id.clone(),
                param_key: "upper_only".to_owned(),
            },
        ),
        AutomationLane::new(
            lane_id("lane-clap"),
            AutomationTarget::DeviceParam {
                device_id: clap_id,
                param_key: "0".to_owned(),
            },
        ),
    ]
}

fn assert_mixer_lanes(lanes: &[AutomationLaneDto]) {
    let gain = find_lane(lanes, "lane-gain");
    assert_eq!(gain.target.kind, "track_gain");
    assert_eq!(gain.target.track_id.as_deref(), Some("trk-1"));
    assert_eq!(gain.value_kind, "gain");
    assert_eq!(gain.label, "音量");
    assert_eq!(gain.unit, "");
    assert!(gain.enabled);
    assert_close(gain.min, 0.0, "gain.min");
    assert_close(gain.max, f64::from(Gain::MAX_LINEAR), "gain.max");
    assert_eq!(gain.points.len(), 2);
    assert_eq!(gain.points[0].curve, "linear");
    assert_eq!(gain.points[1].curve, "smooth");
    assert_close(gain.points[1].tick, 960.0, "gain.points[1].tick");

    let pan = find_lane(lanes, "lane-pan");
    assert_eq!(pan.target.kind, "track_pan");
    assert_eq!(pan.value_kind, "pan");
    assert_eq!(pan.label, "声像");
    assert_close(pan.min, -1.0, "pan.min");
    assert_close(pan.max, 1.0, "pan.max");
    assert_eq!(pan.points[0].curve, "step");

    let mute = find_lane(lanes, "lane-mute");
    assert_eq!(mute.target.kind, "track_mute");
    assert_eq!(mute.value_kind, "mute");
    assert_eq!(mute.label, "静音");

    let send = find_lane(lanes, "lane-send");
    assert_eq!(send.target.kind, "track_send_gain");
    assert_eq!(send.target.target_bus_id.as_deref(), Some("bus-reverb"));
    assert_eq!(send.label, "发送 → 混响总线");

    let bus_gain = find_lane(lanes, "lane-bus-gain");
    assert_eq!(bus_gain.target.kind, "bus_gain");
    assert_eq!(bus_gain.label, "混响总线 · 音量");
    assert_eq!(find_lane(lanes, "lane-bus-pan").label, "混响总线 · 声像");
    assert_eq!(find_lane(lanes, "lane-bus-mute").label, "混响总线 · 静音");

    let master = find_lane(lanes, "lane-master");
    assert_eq!(master.target.kind, "master_gain");
    assert_eq!(master.target.track_id, None);
    assert_eq!(master.target.bus_id, None);
    assert_eq!(master.value_kind, "gain");
    assert_eq!(master.label, "主输出音量");
    assert_close(master.min, 0.0, "master.min");
    assert_close(master.max, f64::from(Gain::MAX_LINEAR), "master.max");
    assert_eq!(find_lane(lanes, "lane-master-pan").label, "主输出声像");
}

fn assert_device_lanes(lanes: &[AutomationLaneDto]) {
    let lpf = find_lane(lanes, "lane-lpf");
    assert_eq!(lpf.target.kind, "device_param");
    assert_eq!(lpf.target.device_id.as_deref(), Some("dev-lpf"));
    assert_eq!(lpf.target.param_key.as_deref(), Some("cutoff"));
    assert_eq!(lpf.value_kind, "param");
    assert_eq!(lpf.unit, "Hz");
    assert_eq!(lpf.label, "立体声低通滤波 · 截止频率");
    assert!(!lpf.enabled);
    assert_close(lpf.min, 20.0, "lpf.min");
    assert_close(lpf.max, 20_000.0, "lpf.max");

    let free = find_lane(lanes, "lane-free");
    assert_eq!(free.unit, "ms");
    assert!(free.min < -10.0 && free.max > 30.0);

    let single = find_lane(lanes, "lane-single");
    assert_close(single.min, 75.0, "single.min");
    assert_close(single.max, 125.0, "single.max");

    let lower = find_lane(lanes, "lane-lower");
    assert_close(lower.min, 0.0, "lower.min");
    assert_close(lower.max, 55.0, "lower.max");

    let upper = find_lane(lanes, "lane-upper");
    assert_close(upper.min, 9.0, "upper.min");
    assert_close(upper.max, 10.0, "upper.max");

    let clap = find_lane(lanes, "lane-clap");
    assert_eq!(clap.label, "CLAP · #0");
    assert_eq!(clap.unit, "");
    assert_close(clap.min, 0.0, "clap.min");
    assert_close(clap.max, 1.0, "clap.max");
}

#[test]
fn project_to_dto_maps_automation_lanes_with_finite_bounds_and_metadata() {
    let project = build_automation_test_project();
    must(validate_project(&project), "测试工程应通过文档校验");

    let snapshot = project_to_dto(&project, "proj-auto");
    assert_eq!(snapshot.automation.len(), 15);
    for lane in &snapshot.automation {
        assert!(
            lane.min.is_finite() && lane.max.is_finite() && lane.min < lane.max,
            "通道 `{}` 的范围必须有限且严格递增：[{}..{}]",
            lane.id,
            lane.min,
            lane.max
        );
    }

    assert_mixer_lanes(&snapshot.automation);
    assert_device_lanes(&snapshot.automation);

    let bindings_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/lib/bindings.ts");
    let bindings = must(
        std::fs::read_to_string(&bindings_path),
        "读取 ui/src/lib/bindings.ts 失败",
    );
    assert!(!bindings.contains("bigint"), "bindings.ts 不应包含 bigint");
    assert!(
        bindings.contains("automation: AutomationLaneDto[]"),
        "bindings.ts 缺少 ProjectSnapshotDto.automation 字段"
    );
}

#[test]
fn snapshot_maps_master_devices_bus_routing_sends_and_bus_send_automation() {
    use aurtrack_doc::MASTER_BUS_ID;
    use aurtrack_graph::PRESET_FX_EQ3;

    use crate::snapshot::{device_params_to_dto, project_to_dto_with_gui_state};
    use crate::snapshot_nodes::group_detail_to_dto;

    let drums_id = must(BusId::new("bus-drums"), "鼓组总线 ID 非法");
    let reverb_id = must(BusId::new("bus-reverb"), "混响总线 ID 非法");
    let submix_id = must(BusId::new("bus-submix"), "子混音总线 ID 非法");
    let master_eq_id = must(NodeId::new("dev-master-eq"), "主总线 EQ ID 非法");
    let master_clap_id = must(NodeId::new("dev-master-clap"), "主总线 CLAP ID 非法");

    let drums = Bus::new(drums_id.clone(), "鼓组总线")
        .with_output_bus(submix_id.clone())
        .with_send(BusSend::new(reverb_id.clone(), Gain::new(0.35)).with_pre_fader(true));
    let submix = Bus::new(submix_id.clone(), "子混音总线");
    let reverb = Bus::new(reverb_id.clone(), "混响总线");

    let bus_send_lane = AutomationLane::new(
        lane_id("lane-bus-send"),
        AutomationTarget::BusSendGain {
            bus_id: drums_id.clone(),
            target_bus_id: reverb_id.clone(),
        },
    )
    .with_points(vec![AutomationPoint::new(point_id("pt-bs"), Tick(0), 0.5)]);

    let project = Project::new("M6 桌面快照测试")
        .with_bus(drums)
        .with_bus(submix)
        .with_bus(reverb)
        .with_master_device(
            DeviceSlot::node_group(
                master_eq_id.clone(),
                must(GroupId::new(PRESET_FX_EQ3), "EQ3 组 ID 非法"),
            )
            .with_node_param("low_gain_db", 2.5),
        )
        .with_master_device(DeviceSlot::clap_plugin(
            master_clap_id.clone(),
            "org.demo.limiter",
            "/plugins/limiter.clap",
            "Master Limiter",
        ))
        .with_automation_lane(bus_send_lane);

    must(validate_project(&project), "M6 快照测试工程应通过文档校验");

    let dto = project_to_dto_with_gui_state(&project, "proj-m6", &|id| {
        if id == &master_clap_id {
            (true, true)
        } else {
            (false, false)
        }
    });

    // 校验主总线设备链与 CLAP GUI 状态映射。
    assert_eq!(dto.master_devices.len(), 2);
    assert_eq!(dto.master_devices[0].id, "dev-master-eq");
    assert_eq!(dto.master_devices[0].kind, "node_group");
    assert_eq!(dto.master_devices[1].id, "dev-master-clap");
    assert!(dto.master_devices[1].has_gui && dto.master_devices[1].gui_open);

    // 校验总线级联输出路由与总线发送列表映射。
    let drums_dto = &dto.buses[0];
    assert_eq!(drums_dto.output_bus_id, "bus-submix");
    assert_eq!(drums_dto.sends.len(), 1);
    assert_eq!(drums_dto.sends[0].target_bus_id, "bus-reverb");
    assert!(drums_dto.sends[0].pre_fader);
    assert_eq!(dto.buses[1].output_bus_id, MASTER_BUS_ID);

    // 校验 BusSendGain 自动化目标 DTO 与标签。
    let bs_lane = find_lane(&dto.automation, "lane-bus-send");
    assert_eq!(bs_lane.target.kind, "bus_send_gain");
    assert_eq!(bs_lane.target.bus_id.as_deref(), Some("bus-drums"));
    assert_eq!(bs_lane.target.target_bus_id.as_deref(), Some("bus-reverb"));
    assert_eq!(bs_lane.value_kind, "gain");
    assert_eq!(bs_lane.label, "鼓组总线 · 发送 → 混响总线");

    // 校验主总线设备槽参数读取与节点组引用计数。
    let Some(eq_group) = project
        .groups
        .get(&must(GroupId::new(PRESET_FX_EQ3), "EQ3 ID 非法"))
    else {
        panic!("工程缺少内置 EQ3 节点组");
    };
    let low_desc = aurtrack_core::ParameterDescriptor::new(
        0,
        "low_gain_db",
        "低频增益",
        -24.0,
        24.0,
        0.0,
        ParameterUnit::Decibels,
    );
    let mapped = device_params_to_dto(&project, &master_eq_id, &[low_desc]);
    assert_close(mapped[0].current, 2.5, "主总线 EQ3 参数覆盖值");

    let detail = must(
        group_detail_to_dto(&project, PRESET_FX_EQ3),
        "读取 EQ3 详情失败",
    );
    assert_eq!(detail.usage_count, 1);
    assert_eq!(eq_group.id.as_str(), PRESET_FX_EQ3);
}
