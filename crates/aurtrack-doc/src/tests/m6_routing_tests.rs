use aurtrack_core::{
    AutomationLaneId, AutomationPointId, BusId, Gain, GroupId, NodeId, Tick, TrackId,
};
use aurtrack_graph::{PRESET_FX_DELAY, PRESET_FX_GAIN, PRESET_FX_LOWPASS};

use super::TestResult;
use crate::{
    AutomationLane, AutomationPoint, AutomationTarget, Bus, BusSend, DeviceSlot, DocError, Project,
    Track, TrackKind, automation_target_bounds, master_bus_id, project_schema_json,
    validate_project,
};

#[test]
fn legacy_json_missing_m6_fields_deserializes_with_defaults() -> TestResult {
    let base = Project::new("旧版工程").with_bus(Bus::new(BusId::new("bus-fx")?, "效果总线"));
    let mut value = serde_json::to_value(&base)?;

    let root = value
        .as_object_mut()
        .ok_or("序列化工程顶层不是 JSON 对象")?;
    root.remove("master_devices");

    let buses = root
        .get_mut("buses")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("序列化工程 buses 不是数组")?;
    let first_bus = buses
        .first_mut()
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("序列化总线不是 JSON 对象")?;
    first_bus.remove("output_bus");
    first_bus.remove("sends");

    let restored: Project = serde_json::from_value(value)?;
    assert_eq!(restored.master_devices.len(), 0);
    assert_eq!(restored.buses.len(), 1);
    assert_eq!(restored.buses[0].output_bus, master_bus_id());
    assert_eq!(restored.buses[0].sends.len(), 0);
    validate_project(&restored)?;
    Ok(())
}

#[test]
fn valid_bus_submix_hierarchy_and_bus_sends_pass_validation() -> TestResult {
    let drum_bus_id = BusId::new("bus-drums")?;
    let inst_bus_id = BusId::new("bus-instruments")?;
    let reverb_bus_id = BusId::new("bus-reverb")?;

    // 刻意将下游总线排在前面，验证静态校验与 DAG 检查不依赖声明顺序。
    let inst_bus = Bus::new(inst_bus_id.clone(), "乐器总编组")
        .with_output_bus(master_bus_id())
        .with_send(BusSend::new(reverb_bus_id.clone(), Gain::new(0.25)));
    let reverb_bus =
        Bus::new(reverb_bus_id.clone(), "混响总线").with_device(DeviceSlot::node_group(
            NodeId::new("nde-rev-delay")?,
            GroupId::new(PRESET_FX_DELAY)?,
        ));
    let drum_bus = Bus::new(drum_bus_id.clone(), "鼓组子混音")
        .with_output_bus(inst_bus_id)
        .with_send(BusSend::new(reverb_bus_id, Gain::new(0.4)).with_pre_fader(true))
        .with_send(BusSend::new(master_bus_id(), Gain::new(0.15)));

    let track = Track::new(TrackId::new("trk-kick")?, "底鼓", TrackKind::Audio)
        .with_output_bus(drum_bus_id);

    let project = Project::new("多级子混音")
        .with_bus(inst_bus)
        .with_bus(reverb_bus)
        .with_bus(drum_bus)
        .with_track(track)
        .with_master_device(
            DeviceSlot::node_group(
                NodeId::new("nde-master-gain")?,
                GroupId::new(PRESET_FX_GAIN)?,
            )
            .with_node_param("gain", 0.9),
        );

    validate_project(&project)?;
    Ok(())
}

#[test]
fn bus_routing_self_loops_and_multi_bus_cycles_fail_validation() -> TestResult {
    let a = BusId::new("bus-a")?;
    let b = BusId::new("bus-b")?;
    let c = BusId::new("bus-c")?;
    let d = BusId::new("bus-d")?;

    let assert_cycle_rejected = |project: &Project, label: &str| {
        let err = validate_project(project);
        assert!(
            matches!(err, Err(DocError::Validation(ref msg)) if msg.contains("检测到总线路由环路")),
            "{label} 应被判定为总线路由环路，实测：{err:?}"
        );
    };

    // 1. 输出自环：A -> A
    let self_out =
        Project::new("self-out").with_bus(Bus::new(a.clone(), "A").with_output_bus(a.clone()));
    assert_cycle_rejected(&self_out, "总线输出自环");

    // 2. 发送自环：A sends to A
    let self_send = Project::new("self-send")
        .with_bus(Bus::new(a.clone(), "A").with_send(BusSend::new(a.clone(), Gain::new(0.5))));
    assert_cycle_rejected(&self_send, "总线发送自环");

    // 3. 二元输出环路：A -> B -> A
    let cycle_2_out = Project::new("cycle-2-out")
        .with_bus(Bus::new(a.clone(), "A").with_output_bus(b.clone()))
        .with_bus(Bus::new(b.clone(), "B").with_output_bus(a.clone()));
    assert_cycle_rejected(&cycle_2_out, "二元输出环路");

    // 4. 二元混合环路：A -> B（输出），B -> A（发送）
    let cycle_2_send = Project::new("cycle-2-send")
        .with_bus(Bus::new(a.clone(), "A").with_output_bus(b.clone()))
        .with_bus(Bus::new(b.clone(), "B").with_send(BusSend::new(a.clone(), Gain::new(0.3))));
    assert_cycle_rejected(&cycle_2_send, "二元输出+发送环路");

    // 5. 三元环路：A -> B -> C -> A（另加外部无环节点 D -> A 防止误判）
    let cycle_3 = Project::new("cycle-3")
        .with_bus(Bus::new(d, "D").with_output_bus(a.clone()))
        .with_bus(Bus::new(a.clone(), "A").with_output_bus(b.clone()))
        .with_bus(Bus::new(b, "B").with_output_bus(c.clone()))
        .with_bus(Bus::new(c, "C").with_send(BusSend::new(a, Gain::new(0.2))));
    assert_cycle_rejected(&cycle_3, "三元总线路由环路");

    Ok(())
}

#[test]
fn bus_missing_targets_and_invalid_send_gain_fail_validation() -> TestResult {
    let missing_bus = BusId::new("bus-ghost")?;
    let a = BusId::new("bus-a")?;

    let bad_out = Project::new("bad-out")
        .with_bus(Bus::new(a.clone(), "A").with_output_bus(missing_bus.clone()));
    assert!(matches!(
        validate_project(&bad_out),
        Err(DocError::MissingReference { kind: "bus", .. })
    ));

    let bad_send_target = Project::new("bad-send-target")
        .with_bus(Bus::new(a.clone(), "A").with_send(BusSend::new(missing_bus, Gain::new(0.5))));
    assert!(matches!(
        validate_project(&bad_send_target),
        Err(DocError::MissingReference { kind: "bus", .. })
    ));

    let mut bad_send_gain = Project::new("bad-send-gain")
        .with_bus(Bus::new(a, "A").with_send(BusSend::new(master_bus_id(), Gain::new(0.5))));
    bad_send_gain.buses[0].sends[0].gain = serde_json::from_str("-1.0")?;
    assert!(matches!(
        validate_project(&bad_send_gain),
        Err(DocError::Validation(_))
    ));
    Ok(())
}

#[test]
fn master_devices_duplicate_node_id_fails_validation() -> TestResult {
    let dup_id = NodeId::new("nde-dup-master")?;
    let gain_group = GroupId::new(PRESET_FX_GAIN)?;

    // 主总线内部设备 ID 重复
    let dup_in_master = Project::new("dup-master")
        .with_master_device(DeviceSlot::node_group(dup_id.clone(), gain_group.clone()))
        .with_master_device(DeviceSlot::node_group(dup_id.clone(), gain_group.clone()));
    assert!(matches!(
        validate_project(&dup_in_master),
        Err(DocError::DuplicateId { kind: "node", .. })
    ));

    // 主总线设备与轨道设备 ID 冲突
    let dup_cross = Project::new("dup-cross")
        .with_master_device(DeviceSlot::node_group(dup_id.clone(), gain_group.clone()))
        .with_track(
            Track::new(TrackId::new("trk-1")?, "轨 1", TrackKind::Audio)
                .with_device(DeviceSlot::node_group(dup_id, gain_group)),
        );
    assert!(matches!(
        validate_project(&dup_cross),
        Err(DocError::DuplicateId { kind: "node", .. })
    ));
    Ok(())
}

#[test]
fn bus_send_gain_and_master_device_param_automation_bounds_and_validation() -> TestResult {
    let sub_id = BusId::new("bus-sub")?;
    let fx_id = BusId::new("bus-fx")?;
    let master_lpf_id = NodeId::new("nde-master-lpf")?;

    let project = Project::new("m6-auto")
        .with_bus(
            Bus::new(sub_id.clone(), "Sub").with_send(BusSend::new(fx_id.clone(), Gain::new(0.5))),
        )
        .with_bus(Bus::new(fx_id.clone(), "FX"))
        .with_master_device(
            DeviceSlot::node_group(master_lpf_id.clone(), GroupId::new(PRESET_FX_LOWPASS)?)
                .with_node_param("cutoff", 4000.0),
        );

    let send_target = AutomationTarget::BusSendGain {
        bus_id: sub_id.clone(),
        target_bus_id: fx_id.clone(),
    };
    assert_eq!(
        send_target.to_string(),
        format!("bus:{sub_id}:send:{fx_id}")
    );
    let send_bounds = automation_target_bounds(&project, &send_target)?;
    assert_eq!(send_bounds, (0.0, f64::from(Gain::MAX_LINEAR)));

    // 指向不存在发送目标的总线发送自动化应报错。
    let missing_send = AutomationTarget::BusSendGain {
        bus_id: sub_id,
        target_bus_id: master_bus_id(),
    };
    assert!(matches!(
        automation_target_bounds(&project, &missing_send),
        Err(DocError::MissingReference { kind: "send", .. })
    ));

    // 指向主总线设备参数的自动化应正确找到设备并返回声明范围。
    let master_param_target = AutomationTarget::DeviceParam {
        device_id: master_lpf_id,
        param_key: "cutoff".to_owned(),
    };
    let (lo, hi) = automation_target_bounds(&project, &master_param_target)?;
    assert!(lo.is_finite() && hi.is_finite() && lo < hi);

    let with_lanes = project
        .with_automation_lane(
            AutomationLane::new(AutomationLaneId::new("aml-bus-send")?, send_target).with_points(
                vec![
                    AutomationPoint::new(AutomationPointId::new("amp-bs1")?, Tick::ZERO, 0.2),
                    AutomationPoint::new(AutomationPointId::new("amp-bs2")?, Tick(480), 0.9),
                ],
            ),
        )
        .with_automation_lane(
            AutomationLane::new(
                AutomationLaneId::new("aml-master-lpf")?,
                master_param_target,
            )
            .with_points(vec![
                AutomationPoint::new(AutomationPointId::new("amp-ml1")?, Tick::ZERO, 1200.0),
                AutomationPoint::new(AutomationPointId::new("amp-ml2")?, Tick(480), 8000.0),
            ]),
        );

    validate_project(&with_lanes)?;

    // 验证 JSON Schema 包含新增的 master_devices 属性。
    let schema_json = project_schema_json()?;
    let schema_value: serde_json::Value = serde_json::from_str(&schema_json)?;
    let has_master_devices = schema_value
        .get("properties")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|props| props.contains_key("master_devices"));
    assert!(
        has_master_devices,
        "Project Schema 应包含 master_devices 属性"
    );
    Ok(())
}
