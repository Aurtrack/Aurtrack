//! 节点图与节点目录纯函数快照映射层：将 `aurtrack-graph` 静态目录与工程节点组转换为前端 Specta DTO。

use std::collections::BTreeMap;

use aurtrack_core::GroupId;
use aurtrack_doc::{DeviceSlot, PresetSummary, Project};
use aurtrack_graph::{
    Connection, GroupSocket, Node, NodeCategory, NodeGroup, NodeGroupInterface, PortDirection,
    PortSpec, PortSpecRef, RepeatCarrySlot, RepeatZoneSpec, SocketType, all_node_types,
    builtin_groups, find_node_type, node_types, resolve_node_ports,
};

use crate::dto_nodes::{
    GraphConnectionDto, GraphNodeDto, GroupSocketDto, NodeGroupDetailDto, NodeParamEntryDto,
    NodeTypeInfoDto, PortSpecDto, RepeatCarrySlotDto, RepeatZoneSpecDto, UserPresetDto,
};
use crate::snapshot::parameter_unit_to_str;

/// 将端口信号类型枚举映射为与前端 `SocketType` 对齐的 snake_case 协议字符串。
pub fn socket_type_to_str(socket: SocketType) -> &'static str {
    match socket {
        SocketType::AudioStereo => "audio_stereo",
        SocketType::AudioMono => "audio_mono",
        SocketType::Int => "int",
        SocketType::Note => "note",
        SocketType::Control | _ => "control",
    }
}

/// 将节点功能分类枚举映射为与前端 `NodeCategory` 对齐的 snake_case 协议字符串。
pub fn node_category_to_str(category: NodeCategory) -> &'static str {
    match category {
        NodeCategory::Input => "input",
        NodeCategory::Output => "output",
        NodeCategory::Oscillator => "oscillator",
        NodeCategory::Math => "math",
        NodeCategory::Envelope => "envelope",
        NodeCategory::Filter => "filter",
        NodeCategory::Delay => "delay",
        NodeCategory::Sampler => "sampler",
        NodeCategory::Group => "group",
        NodeCategory::Zone => "zone",
        NodeCategory::Routing | _ => "routing",
    }
}

/// 将用户预设目录扫描得到的 `PresetSummary` 映射为纯 `number` Specta DTO。
pub fn preset_summary_to_dto(summary: PresetSummary) -> UserPresetDto {
    UserPresetDto {
        path: summary.path.to_string_lossy().into_owned(),
        name: summary.name,
        description: summary.description,
        author: summary.author,
        tags: summary.tags,
        is_instrument: summary.is_instrument,
        node_count: u32::try_from(summary.node_count).unwrap_or(u32::MAX),
        group_count: u32::try_from(summary.group_count).unwrap_or(u32::MAX),
        has_repeat_zone: summary.has_repeat_zone,
        has_samples: summary.has_samples,
    }
}

/// 导出统一节点类型目录的全部静态原语与端口元数据 DTO。
pub fn node_catalog_to_dto() -> Vec<NodeTypeInfoDto> {
    all_node_types()
        .iter()
        .map(|spec| NodeTypeInfoDto {
            id: spec.id.to_owned(),
            name: spec.name.to_owned(),
            category: node_category_to_str(spec.category).to_owned(),
            inputs: spec
                .inputs
                .iter()
                .copied()
                .map(port_spec_ref_to_dto)
                .collect(),
            outputs: spec
                .outputs
                .iter()
                .copied()
                .map(port_spec_ref_to_dto)
                .collect(),
        })
        .collect()
}

/// 将工程节点组库中的指定节点组转换为包含动态解析端口与引用计数的完整详情 DTO。
///
/// `usage_count` 统计该节点组在当前工程中的全部引用次数（全部轨道/总线 `DeviceSlot::NodeGroup`
/// 槽位引用次数 + 全部节点组内部嵌套 `node.group` 实例引用次数），与数据块单用户化语义严格一致。
pub fn group_detail_to_dto(
    project: &Project,
    group_id: &str,
) -> Result<NodeGroupDetailDto, String> {
    let gid = GroupId::new(group_id).map_err(|err| format!("节点组 ID 非法：{err}"))?;
    let group = project
        .groups
        .get(&gid)
        .ok_or_else(|| format!("工程节点组库中不存在节点组 `{group_id}`"))?;

    let is_builtin = builtin_groups().contains_key(&group.id);
    let usage_count = count_group_usages(project, &group.id);

    let inputs = group
        .interface
        .inputs
        .iter()
        .map(group_socket_to_dto)
        .collect();
    let outputs = group
        .interface
        .outputs
        .iter()
        .map(group_socket_to_dto)
        .collect();

    let mut nodes = Vec::with_capacity(group.graph.nodes.len());
    for node in group.graph.nodes.values() {
        nodes.push(graph_node_to_dto(node, &group.interface, &project.groups)?);
    }

    let connections = group
        .graph
        .connections
        .iter()
        .map(connection_to_dto)
        .collect();

    Ok(NodeGroupDetailDto {
        id: group.id.as_str().to_owned(),
        name: group.name.clone(),
        is_instrument: group.is_instrument,
        is_builtin,
        usage_count,
        inputs,
        outputs,
        nodes,
        connections,
    })
}

/// 统计节点组在全工程中的引用总次数（全部轨道、总线与主总线设备槽引用 + 全部嵌套 `node.group` 节点引用）。
fn count_group_usages(project: &Project, group_id: &GroupId) -> u32 {
    let slot_refs = project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .filter(|slot| {
            matches!(
                slot,
                DeviceSlot::NodeGroup { group_id: ref_id, .. } if ref_id == group_id
            )
        })
        .count();

    let nested_refs = project
        .groups
        .values()
        .flat_map(|group| group.graph.nodes.values())
        .filter(|node| {
            node.type_id == node_types::NODE_GROUP && node.group_ref.as_ref() == Some(group_id)
        })
        .count();

    u32::try_from(slot_refs.saturating_add(nested_refs)).unwrap_or(u32::MAX)
}

fn graph_node_to_dto(
    node: &Node,
    group_interface: &NodeGroupInterface,
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<GraphNodeDto, String> {
    let inputs = resolve_node_ports(node, PortDirection::Input, Some(group_interface), groups)
        .map_err(|err| format!("解析节点 `{}` 输入端口失败：{err}", node.id))?
        .iter()
        .map(port_spec_to_dto)
        .collect();
    let outputs = resolve_node_ports(node, PortDirection::Output, Some(group_interface), groups)
        .map_err(|err| format!("解析节点 `{}` 输出端口失败：{err}", node.id))?
        .iter()
        .map(port_spec_to_dto)
        .collect();

    let spec = find_node_type(&node.type_id);
    let label = resolve_node_label(node, spec.map(|item| item.name), groups);
    let category = spec
        .map_or("routing", |item| node_category_to_str(item.category))
        .to_owned();

    let params = node
        .params
        .iter()
        .map(|(key, &value)| NodeParamEntryDto {
            key: key.clone(),
            value,
        })
        .collect();

    Ok(GraphNodeDto {
        id: node.id.as_str().to_owned(),
        type_id: node.type_id.clone(),
        label,
        category,
        bypassed: node.bypassed,
        group_ref: node.group_ref.as_ref().map(|id| id.as_str().to_owned()),
        asset_ref: node.asset_ref.as_ref().map(|id| id.as_str().to_owned()),
        repeat_zone: node.repeat_zone.as_ref().map(repeat_zone_to_dto),
        params,
        inputs,
        outputs,
    })
}

fn resolve_node_label(
    node: &Node,
    static_name: Option<&str>,
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> String {
    if node.type_id == node_types::NODE_GROUP
        && let Some(target_id) = &node.group_ref
        && let Some(target_group) = groups.get(target_id)
    {
        return target_group.name.clone();
    }
    static_name.map_or_else(|| node.type_id.clone(), ToOwned::to_owned)
}

fn port_spec_ref_to_dto(port: PortSpecRef) -> PortSpecDto {
    PortSpecDto {
        id: port.id.to_owned(),
        name: port.name.to_owned(),
        socket_type: socket_type_to_str(port.socket_type).to_owned(),
        default_value: port.default_value,
        min: port.min,
        max: port.max,
        unit: parameter_unit_to_str(port.unit).to_owned(),
        multi_input: port.multi_input,
    }
}

fn port_spec_to_dto(port: &PortSpec) -> PortSpecDto {
    PortSpecDto {
        id: port.id.clone(),
        name: port.name.clone(),
        socket_type: socket_type_to_str(port.socket_type).to_owned(),
        default_value: port.default_value,
        min: port.min,
        max: port.max,
        unit: parameter_unit_to_str(port.unit).to_owned(),
        multi_input: port.multi_input,
    }
}

fn group_socket_to_dto(socket: &GroupSocket) -> GroupSocketDto {
    GroupSocketDto {
        id: socket.id.clone(),
        name: socket.name.clone(),
        socket_type: socket_type_to_str(socket.socket_type).to_owned(),
        default_value: socket.default_value,
        min: socket.min,
        max: socket.max,
        unit: parameter_unit_to_str(socket.unit).to_owned(),
    }
}

fn repeat_carry_slot_to_dto(slot: &RepeatCarrySlot) -> RepeatCarrySlotDto {
    RepeatCarrySlotDto {
        id: slot.id.clone(),
        name: slot.name.clone(),
        socket_type: socket_type_to_str(slot.socket_type).to_owned(),
        default_value: slot.default_value,
    }
}

fn repeat_zone_to_dto(zone: &RepeatZoneSpec) -> RepeatZoneSpecDto {
    RepeatZoneSpecDto {
        zone_id: zone.zone_id.clone(),
        iterations: zone.iterations,
        carry_slots: zone
            .carry_slots
            .iter()
            .map(repeat_carry_slot_to_dto)
            .collect(),
    }
}

fn connection_to_dto(conn: &Connection) -> GraphConnectionDto {
    GraphConnectionDto {
        from_node: conn.from.node.as_str().to_owned(),
        from_port: conn.from.port.clone(),
        to_node: conn.to.node.as_str().to_owned(),
        to_port: conn.to.port.clone(),
        muted: conn.muted,
    }
}
