use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use aurtrack_core::{BusId, GroupId, NodeId, TrackId};
use aurtrack_doc::{Bus, DeviceSlot, Project, Track, TrackKind};
use aurtrack_graph::{
    Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PRESET_DRUM_KICK,
    PRESET_DRUM_KIT, PRESET_FX_BITCRUSHER, PRESET_FX_CHORUS, PRESET_FX_COMPRESSOR, PRESET_FX_DELAY,
    PRESET_FX_EQ3, PRESET_FX_GAIN, PRESET_FX_GATE, PRESET_FX_LIMITER, PRESET_FX_LOWPASS,
    PRESET_FX_PHASER, PRESET_FX_REVERB, PRESET_FX_SATURATOR, PRESET_FX_SIDECHAIN_COMPRESSOR,
    PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC, PRESET_SYNTH_BASIC, PRESET_SYNTH_FM,
    PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD, PRESET_SYNTH_PLUCK, PortRef, SocketType, all_node_types,
    node_types,
};
use serde_json::json;

use crate::commands_nodes::{
    get_group_graph_blocking, load_ui_layout_blocking, save_ui_layout_blocking,
};
use crate::dialogs::sanitize_preset_file_name;
use crate::snapshot::built_in_preset_summaries;
use crate::snapshot_nodes::{group_detail_to_dto, node_catalog_to_dto, preset_summary_to_dto};
use crate::state::DesktopState;

const VALID_CATEGORIES: &[&str] = &[
    "input",
    "output",
    "oscillator",
    "math",
    "envelope",
    "filter",
    "dynamics",
    "delay",
    "sampler",
    "routing",
    "group",
    "zone",
];

const VALID_SOCKET_TYPES: &[&str] = &["audio_stereo", "audio_mono", "control", "int", "note"];

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_nanos());
    std::env::temp_dir().join(format!(
        "aurtrack-desktop-{label}-{}-{nanos}",
        std::process::id()
    ))
}

#[test]
fn node_catalog_exposes_all_primitives_with_valid_snake_case_metadata() {
    let catalog = node_catalog_to_dto();
    let expected_count = all_node_types().len();
    assert_eq!(expected_count, 55);
    assert_eq!(catalog.len(), expected_count);

    let mut seen_ids = BTreeSet::new();
    for item in &catalog {
        assert!(
            seen_ids.insert(item.id.clone()),
            "节点目录出现重复类型 ID：{}",
            item.id
        );
        assert!(!item.name.is_empty(), "节点 `{}` 缺少名称", item.id);
        assert!(
            VALID_CATEGORIES.contains(&item.category.as_str()),
            "节点 `{}` 分类 `{}` 不符合 snake_case 契约",
            item.id,
            item.category
        );
        for port in item.inputs.iter().chain(item.outputs.iter()) {
            assert!(
                VALID_SOCKET_TYPES.contains(&port.socket_type.as_str()),
                "节点 `{}` 端口 `{}` 类型 `{}` 不符合 snake_case 契约",
                item.id,
                port.id,
                port.socket_type
            );
        }
    }

    let Some(stereo_mix) = catalog
        .iter()
        .find(|item| item.id == node_types::STEREO_MIX)
    else {
        panic!("节点目录缺少 stereo.mix 原语");
    };
    assert_eq!(stereo_mix.category, "routing");
    assert!(
        stereo_mix
            .inputs
            .iter()
            .any(|port| port.id == "audio" && port.multi_input),
        "stereo.mix 的 audio 输入端口应标注 multi_input=true"
    );
    assert!(
        catalog
            .iter()
            .any(|item| item.id == node_types::IO_SIDECHAIN_IN),
        "节点目录缺少 io.sidechain_in 原语"
    );
}

#[test]
fn built_in_preset_summaries_returns_all_twenty_two_presets_in_order() {
    let presets = built_in_preset_summaries();
    let expected_ids = [
        PRESET_PIANO_TRANSPARENT,
        PRESET_SYNTH_BASIC,
        PRESET_SYNTH_FM,
        PRESET_SYNTH_LEAD,
        PRESET_SYNTH_PAD,
        PRESET_DRUM_KICK,
        PRESET_DRUM_KIT,
        PRESET_SYNTH_PLUCK,
        PRESET_SAMPLER_BASIC,
        PRESET_FX_EQ3,
        PRESET_FX_COMPRESSOR,
        PRESET_FX_SIDECHAIN_COMPRESSOR,
        PRESET_FX_LIMITER,
        PRESET_FX_GATE,
        PRESET_FX_SATURATOR,
        PRESET_FX_BITCRUSHER,
        PRESET_FX_LOWPASS,
        PRESET_FX_DELAY,
        PRESET_FX_REVERB,
        PRESET_FX_CHORUS,
        PRESET_FX_PHASER,
        PRESET_FX_GAIN,
    ];

    let actual_ids: Vec<&str> = presets.iter().map(|item| item.group_id.as_str()).collect();
    assert_eq!(actual_ids, expected_ids);

    for (idx, preset) in presets.iter().enumerate() {
        let expected_cat = if idx < 9 { "instrument" } else { "effect" };
        assert_eq!(
            preset.category, expected_cat,
            "预设 `{}` 分类不匹配",
            preset.group_id
        );
        assert_ne!(preset.name, "");
        assert_ne!(preset.description, "");
        assert!(preset.node_count > 0);
    }
}

#[test]
fn group_detail_resolves_piano_transparent_repeat_zone_and_dynamic_ports() {
    let state = match DesktopState::new_headless() {
        Ok(state) => state,
        Err(err) => panic!("初始化无头桌面状态失败：{err}"),
    };

    let detail = match get_group_graph_blocking(&state.session_arc(), PRESET_PIANO_TRANSPARENT) {
        Ok(dto) => dto,
        Err(err) => panic!("读取透明多泛音钢琴节点图详情失败：{err}"),
    };

    assert_eq!(detail.id, PRESET_PIANO_TRANSPARENT);
    assert!(detail.is_instrument);
    assert!(detail.is_builtin);
    assert_eq!(detail.usage_count, 1);
    assert_ne!(detail.connections.len(), 0);

    let Some(group_in) = detail.nodes.iter().find(|node| node.id == "in") else {
        panic!("钢琴节点组缺少 group.input 节点");
    };
    assert_eq!(group_in.category, "group");
    assert_eq!(group_in.inputs.len(), 0);
    assert_eq!(group_in.outputs.len(), detail.inputs.len());
    assert!(
        group_in
            .outputs
            .iter()
            .any(|port| port.id == "inharmonicity")
    );

    let Some(group_out) = detail.nodes.iter().find(|node| node.id == "out") else {
        panic!("钢琴节点组缺少 group.output 节点");
    };
    assert_eq!(group_out.inputs.len(), detail.outputs.len());
    assert_eq!(group_out.outputs.len(), 0);

    let Some(rep_in) = detail.nodes.iter().find(|node| node.id == "rep_in") else {
        panic!("钢琴节点组缺少 rep_in 重复区入口节点");
    };
    assert_eq!(rep_in.category, "zone");
    let Some(zone) = &rep_in.repeat_zone else {
        panic!("rep_in 缺少 repeat_zone 元数据");
    };
    assert_eq!(zone.zone_id, "piano_partials");
    assert_eq!(zone.iterations, 8);
    assert_eq!(zone.carry_slots.len(), 1);
    assert_eq!(zone.carry_slots[0].id, "acc");
    assert_eq!(zone.carry_slots[0].socket_type, "audio_mono");
    assert!(rep_in.inputs.iter().any(|port| port.id == "acc"));
    assert!(
        rep_in
            .outputs
            .iter()
            .any(|port| port.id == "iteration" && port.socket_type == "int")
    );
    assert!(rep_in.outputs.iter().any(|port| port.id == "acc"));

    let Some(rep_out) = detail.nodes.iter().find(|node| node.id == "rep_out") else {
        panic!("钢琴节点组缺少 rep_out 重复区出口节点");
    };
    assert!(rep_out.repeat_zone.is_some());
    assert!(rep_out.inputs.iter().any(|port| port.id == "acc"));
    assert!(rep_out.outputs.iter().any(|port| port.id == "acc"));

    let Some(adsr) = detail.nodes.iter().find(|node| node.id == "adsr") else {
        panic!("钢琴节点组缺少 adsr 包络节点");
    };
    assert_eq!(adsr.category, "envelope");
    assert!(adsr.params.iter().any(|entry| entry.key == "attack"));
}

#[test]
fn group_detail_resolves_reverb_preset_repeat_zone_and_stereo_carry() {
    let project = Project::new("混响测试工程");
    let detail = match group_detail_to_dto(&project, PRESET_FX_REVERB) {
        Ok(dto) => dto,
        Err(err) => panic!("读取内置混响节点图详情失败：{err}"),
    };

    assert_eq!(detail.id, PRESET_FX_REVERB);
    assert!(!detail.is_instrument);
    assert!(detail.is_builtin);
    assert_eq!(detail.usage_count, 0);

    let Some(rep_in) = detail.nodes.iter().find(|node| node.id == "rep_in") else {
        panic!("混响节点组缺少 rep_in 节点");
    };
    let Some(zone) = &rep_in.repeat_zone else {
        panic!("混响 rep_in 缺少 repeat_zone 配置");
    };
    assert_eq!(zone.zone_id, "reverb_taps");
    assert_eq!(zone.iterations, 6);
    assert_eq!(zone.carry_slots.len(), 1);
    assert_eq!(zone.carry_slots[0].id, "accum");
    assert_eq!(zone.carry_slots[0].socket_type, "audio_stereo");
    assert!(
        rep_in
            .inputs
            .iter()
            .any(|port| port.id == "accum" && port.socket_type == "audio_stereo")
    );
    assert!(
        rep_in
            .outputs
            .iter()
            .any(|port| port.id == "iteration" && port.socket_type == "int")
    );
    assert!(
        rep_in
            .outputs
            .iter()
            .any(|port| port.id == "accum" && port.socket_type == "audio_stereo")
    );
    assert!(group_detail_to_dto(&project, "group.missing").is_err());
}

#[test]
fn group_detail_counts_shared_slots_and_nested_group_references() {
    let gain_id = match GroupId::new(PRESET_FX_GAIN) {
        Ok(id) => id,
        Err(err) => panic!("构造增益组 ID 失败：{err}"),
    };
    let wrapper_id = match GroupId::new("user.wrapper") {
        Ok(id) => id,
        Err(err) => panic!("构造自定义组 ID 失败：{err}"),
    };

    let mut graph = NodeGraph::new();
    let in_id = match NodeId::new("in") {
        Ok(id) => id,
        Err(err) => panic!("构造节点 ID 失败：{err}"),
    };
    let sub_id = match NodeId::new("sub_gain") {
        Ok(id) => id,
        Err(err) => panic!("构造节点 ID 失败：{err}"),
    };
    let out_id = match NodeId::new("out") {
        Ok(id) => id,
        Err(err) => panic!("构造节点 ID 失败：{err}"),
    };

    for node in [
        Node::new(in_id.clone(), node_types::GROUP_INPUT),
        Node::new(sub_id.clone(), node_types::NODE_GROUP).with_group_ref(gain_id.clone()),
        Node::new(out_id.clone(), node_types::GROUP_OUTPUT),
    ] {
        if let Err(err) = graph.add_node(node) {
            panic!("添加测试节点失败：{err}");
        }
    }
    for conn in [
        Connection::new(
            PortRef::new(in_id, "audio"),
            PortRef::new(sub_id.clone(), "audio"),
        ),
        Connection::new(PortRef::new(sub_id, "audio"), PortRef::new(out_id, "audio")),
    ] {
        if let Err(err) = graph.connect(conn) {
            panic!("连接测试节点失败：{err}");
        }
    }

    let wrapper = NodeGroup::new(
        wrapper_id.clone(),
        "自定义串联增益",
        false,
        NodeGroupInterface::new(
            vec![GroupSocket::new(
                "audio",
                "立体声输入",
                SocketType::AudioStereo,
            )],
            vec![GroupSocket::new(
                "audio",
                "立体声输出",
                SocketType::AudioStereo,
            )],
        ),
        graph,
    );

    let track_id = match TrackId::new("trk-1") {
        Ok(id) => id,
        Err(err) => panic!("构造轨道 ID 失败：{err}"),
    };
    let bus_id = match BusId::new("bus-fx") {
        Ok(id) => id,
        Err(err) => panic!("构造总线 ID 失败：{err}"),
    };
    let slot_a = match NodeId::new("slot-a") {
        Ok(id) => id,
        Err(err) => panic!("构造槽位 ID 失败：{err}"),
    };
    let slot_b = match NodeId::new("slot-b") {
        Ok(id) => id,
        Err(err) => panic!("构造槽位 ID 失败：{err}"),
    };

    let project = Project::new("共享计数测试")
        .with_group(wrapper)
        .with_track(
            Track::new(track_id, "轨道 1", TrackKind::Midi)
                .with_device(DeviceSlot::node_group(slot_a, gain_id.clone())),
        )
        .with_bus(
            Bus::new(bus_id, "效果总线").with_device(DeviceSlot::node_group(slot_b, gain_id)),
        );

    // 1 个轨道槽位 + 1 个总线槽位 + 1 个嵌套 node.group = 3 次引用。
    let gain_detail = match group_detail_to_dto(&project, PRESET_FX_GAIN) {
        Ok(dto) => dto,
        Err(err) => panic!("读取增益组详情失败：{err}"),
    };
    assert_eq!(gain_detail.usage_count, 3);
    assert!(gain_detail.is_builtin);

    // 验证自定义组 `is_builtin == false` 且内部 `node.group` 节点标签使用被引用组名称并解析动态端口。
    let wrapper_detail = match group_detail_to_dto(&project, wrapper_id.as_str()) {
        Ok(dto) => dto,
        Err(err) => panic!("读取自定义组详情失败：{err}"),
    };
    assert!(!wrapper_detail.is_builtin);
    assert_eq!(wrapper_detail.usage_count, 0);

    let Some(sub_node) = wrapper_detail
        .nodes
        .iter()
        .find(|node| node.id == "sub_gain")
    else {
        panic!("自定义组缺少嵌套子组节点 sub_gain");
    };
    assert_eq!(sub_node.label, "立体声增益");
    assert_eq!(sub_node.category, "group");
    assert_eq!(sub_node.group_ref.as_deref(), Some(PRESET_FX_GAIN));
    assert!(sub_node.inputs.iter().any(|port| port.id == "gain"));
    assert!(sub_node.outputs.iter().any(|port| port.id == "audio"));
}

#[test]
fn ui_layout_commands_noop_when_unsaved_and_roundtrip_after_project_save() {
    let state = match DesktopState::new_headless() {
        Ok(state) => state,
        Err(err) => panic!("初始化无头桌面状态失败：{err}"),
    };
    let session = state.session_arc();

    // 未保存工程：读取返回 None，写入静默成功不报错。
    let initial = match load_ui_layout_blocking(&session) {
        Ok(val) => val,
        Err(err) => panic!("未保存工程读取布局失败：{err}"),
    };
    assert!(initial.is_none());
    if let Err(err) = save_ui_layout_blocking(&session, r#"{"version":1,"groups":{}}"#) {
        panic!("未保存工程写入布局应静默返回 Ok：{err}");
    }

    // 保存工程到临时目录后再写入与读取 ui_layout.json 边车。
    let project_dir = unique_temp_dir("ui-layout-project");
    let save_args = json!({ "dir": project_dir.to_string_lossy() }).to_string();
    let save_raw =
        match state.execute_command_json("project.save".to_owned(), &save_args, None, None) {
            Ok(raw) => raw,
            Err(err) => panic!("保存测试工程失败：{err}"),
        };
    let save_env: serde_json::Value = match serde_json::from_str(&save_raw) {
        Ok(val) => val,
        Err(err) => panic!("解析 project.save 响应失败：{err}"),
    };
    assert_eq!(save_env["ok"], json!(true));

    let payload =
        r#"{"version":1,"groups":{"preset.piano.transparent":{"nodes":{"in":{"x":40,"y":80}}}}}"#;
    if let Err(err) = save_ui_layout_blocking(&session, payload) {
        let _ = std::fs::remove_dir_all(&project_dir);
        panic!("已保存工程写入 ui_layout.json 失败：{err}");
    }
    let loaded = match load_ui_layout_blocking(&session) {
        Ok(val) => val,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&project_dir);
            panic!("已保存工程读取 ui_layout.json 失败：{err}");
        },
    };
    let _ = std::fs::remove_dir_all(&project_dir);

    assert_eq!(loaded.as_deref(), Some(payload));
}

#[test]
fn user_preset_dto_maps_exported_archive_and_sanitizes_file_name() {
    assert_eq!(sanitize_preset_file_name(None), "preset.aurpreset");
    assert_eq!(sanitize_preset_file_name(Some("  ")), "preset.aurpreset");
    assert_eq!(
        sanitize_preset_file_name(Some("My/Lead:01")),
        "My_Lead_01.aurpreset"
    );
    assert_eq!(
        sanitize_preset_file_name(Some("Piano.AURPRESET")),
        "Piano.AURPRESET"
    );

    let state = match DesktopState::new_headless() {
        Ok(state) => state,
        Err(err) => panic!("初始化无头桌面状态失败：{err}"),
    };
    let boot = match state.bootstrap_dto() {
        Ok(dto) => dto,
        Err(err) => panic!("读取引导快照失败：{err}"),
    };
    assert!(
        boot.project
            .groups
            .iter()
            .any(|g| g.id == PRESET_PIANO_TRANSPARENT && g.is_instrument)
    );
    assert!(
        boot.project
            .groups
            .iter()
            .any(|g| g.id == PRESET_FX_GAIN && !g.is_instrument)
    );

    let preset_dir = unique_temp_dir("user-presets");
    if let Err(err) = std::fs::create_dir_all(&preset_dir) {
        panic!("创建临时预设目录失败：{err}");
    }
    let out_file = preset_dir.join("piano.aurpreset");
    let export_args = json!({
        "group_id": PRESET_PIANO_TRANSPARENT,
        "output_path": out_file.to_string_lossy(),
        "name": "测试钢琴",
        "author": "Aurtrack QA",
        "tags": ["keys", "piano"],
        "include_samples": true
    })
    .to_string();
    let export_raw =
        match state.execute_command_json("preset.export".to_owned(), &export_args, None, None) {
            Ok(raw) => raw,
            Err(err) => panic!("执行 preset.export 失败：{err}"),
        };
    let export_env: serde_json::Value = match serde_json::from_str(&export_raw) {
        Ok(val) => val,
        Err(err) => panic!("解析 preset.export 响应失败：{err}"),
    };
    assert_eq!(export_env["ok"], json!(true));

    let items: Vec<_> = aurtrack_runtime::list_user_presets_in(&preset_dir)
        .into_iter()
        .map(preset_summary_to_dto)
        .collect();
    let _ = std::fs::remove_dir_all(&preset_dir);

    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.name, "测试钢琴");
    assert_eq!(item.author, "Aurtrack QA");
    assert_eq!(item.tags, vec!["keys".to_owned(), "piano".to_owned()]);
    assert!(item.is_instrument);
    assert!(item.has_repeat_zone);
    assert!(!item.has_samples);
    assert!(item.node_count > 0);
    assert_eq!(item.group_count, 1);
}
