use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{GroupId, NodeId};
use aurtrack_graph::{
    Node, NodeGraph, NodeGroup, NodeGroupInterface, REPEAT_ITERATION_PORT, SocketType, node_types,
};

use super::lower::{LowerCtx, lower_primitive_node};
use super::zones::{
    ActiveAdjacency, ScopeItem, ZoneInfo, direct_child_zones, discover_repeat_zones,
    topological_scope_items,
};
use super::{IncomingMap, IrBuilder, PortValue};
use crate::DspError;
use crate::ir::{CarryBinding, RepeatRegion, StructuredStmt, ValId, ValType};

/// 节点组内联展开的最大嵌套深度（与校验层防递归环形成纵深防御）。
const MAX_INLINE_DEPTH: usize = 32;

type RepeatSlotMeta = (String, ValType, ValId, ValId, ValId);

struct GraphLowerEnv<'a, 's> {
    graph: &'a NodeGraph,
    group_inputs: Option<&'a BTreeMap<String, PortValue>>,
    groups: &'a BTreeMap<GroupId, NodeGroup>,
    incoming: &'a IncomingMap,
    adj: &'a ActiveAdjacency,
    zones: &'a [ZoneInfo],
    builder: &'a mut IrBuilder<'s>,
    port_values: BTreeMap<(NodeId, String), PortValue>,
    depth: usize,
}

/// 递归降级一张图（顶层或被内联的节点组），返回输出端口到 SSA 值的映射。
pub(super) fn lower_graph(
    graph: &NodeGraph,
    group_interface: Option<&NodeGroupInterface>,
    group_inputs: Option<&BTreeMap<String, PortValue>>,
    groups: &BTreeMap<GroupId, NodeGroup>,
    builder: &mut IrBuilder<'_>,
    out: &mut Vec<StructuredStmt>,
    depth: usize,
) -> Result<BTreeMap<String, PortValue>, DspError> {
    let live_nodes = graph.reachable_from_output();
    let adj = ActiveAdjacency::build(graph, &live_nodes);
    let incoming = IncomingMap::build(graph, &live_nodes);
    let zones = discover_repeat_zones(graph, &live_nodes, &adj)?;

    let mut env = GraphLowerEnv {
        graph,
        group_inputs,
        groups,
        incoming: &incoming,
        adj: &adj,
        zones: &zones,
        builder,
        port_values: BTreeMap::new(),
        depth,
    };
    lower_scope(&mut env, &live_nodes, out)?;
    extract_graph_outputs(&mut env, &live_nodes, group_interface, out)
}

fn lower_scope(
    env: &mut GraphLowerEnv<'_, '_>,
    scope_nodes: &BTreeSet<NodeId>,
    out: &mut Vec<StructuredStmt>,
) -> Result<(), DspError> {
    let graph = env.graph;
    let child_zones = direct_child_zones(scope_nodes, env.zones);
    let items = topological_scope_items(scope_nodes, &child_zones, env.zones, env.adj)?;

    for item in items {
        match item {
            ScopeItem::Node(node_id) => {
                if let Some(node) = graph.nodes.get(&node_id) {
                    lower_scope_node(env, node, out)?;
                }
            },
            ScopeItem::Zone(zone_idx) => lower_repeat_zone(env, zone_idx, out)?,
        }
    }
    Ok(())
}

fn lower_scope_node(
    env: &mut GraphLowerEnv<'_, '_>,
    node: &Node,
    out: &mut Vec<StructuredStmt>,
) -> Result<(), DspError> {
    match node.type_id.as_str() {
        node_types::GROUP_INPUT => {
            if let Some(inputs) = env.group_inputs {
                for (port_id, &val) in inputs {
                    env.port_values
                        .insert((node.id.clone(), port_id.clone()), val);
                }
            }
            Ok(())
        },
        node_types::GROUP_OUTPUT | node_types::AUDIO_OUTPUT => Ok(()),
        node_types::NODE_GROUP => inline_group_node(env, node, out),
        _ => {
            let mut ctx = LowerCtx {
                builder: env.builder,
                incoming: env.incoming,
                port_values: &mut env.port_values,
                out,
            };
            lower_primitive_node(&mut ctx, node)
        },
    }
}

fn inline_group_node(
    env: &mut GraphLowerEnv<'_, '_>,
    node: &Node,
    out: &mut Vec<StructuredStmt>,
) -> Result<(), DspError> {
    let groups = env.groups;
    let Some(group_id) = &node.group_ref else {
        return Err(DspError::InvalidPortBinding {
            node: node.id.clone(),
            port: "group_ref".to_owned(),
            reason: "节点组实例缺少目标组引用".to_owned(),
        });
    };
    if env.depth >= MAX_INLINE_DEPTH {
        return Err(DspError::GroupInlineDepthExceeded {
            group: group_id.clone(),
            max_depth: MAX_INLINE_DEPTH,
        });
    }
    let Some(target) = groups.get(group_id) else {
        return Err(DspError::InvalidPortBinding {
            node: node.id.clone(),
            port: "group_ref".to_owned(),
            reason: format!("引用的节点组 `{group_id}` 不存在"),
        });
    };

    let child_inputs = collect_group_call_inputs(env, node, &target.interface, out)?;
    if node.bypassed {
        for out_sock in &target.interface.outputs {
            if let Some(&passed) = child_inputs.get(&out_sock.id) {
                env.port_values
                    .insert((node.id.clone(), out_sock.id.clone()), passed);
            } else if let Some(val) =
                emit_default_socket_value(env.builder, out, out_sock.socket_type)
            {
                env.port_values
                    .insert((node.id.clone(), out_sock.id.clone()), val);
            }
        }
        return Ok(());
    }

    let child_outputs = lower_graph(
        &target.graph,
        Some(&target.interface),
        Some(&child_inputs),
        groups,
        env.builder,
        out,
        env.depth + 1,
    )?;
    for (out_port, val) in child_outputs {
        env.port_values.insert((node.id.clone(), out_port), val);
    }
    Ok(())
}

fn collect_group_call_inputs(
    env: &mut GraphLowerEnv<'_, '_>,
    node: &Node,
    interface: &NodeGroupInterface,
    out: &mut Vec<StructuredStmt>,
) -> Result<BTreeMap<String, PortValue>, DspError> {
    let mut inputs = BTreeMap::new();
    let mut ctx = LowerCtx {
        builder: env.builder,
        incoming: env.incoming,
        port_values: &mut env.port_values,
        out,
    };
    for socket in &interface.inputs {
        let bound = match socket.socket_type {
            SocketType::AudioStereo => {
                PortValue::Val(ctx.read_stereo(node, &socket.id)?, ValType::Stereo)
            },
            SocketType::Control | SocketType::AudioMono | SocketType::Int => PortValue::Val(
                ctx.read_scalar(node, &socket.id, socket.default_value.unwrap_or(0.0))?,
                ValType::Scalar,
            ),
            SocketType::Note if ctx.has_active_note(node, &socket.id) => PortValue::NoteActive,
            _ => continue,
        };
        inputs.insert(socket.id.clone(), bound);
    }
    Ok(inputs)
}

fn lower_repeat_zone(
    env: &mut GraphLowerEnv<'_, '_>,
    zone_idx: usize,
    out: &mut Vec<StructuredStmt>,
) -> Result<(), DspError> {
    let zones = env.zones;
    let graph = env.graph;
    let zone = &zones[zone_idx];
    let Some(in_node) = graph.nodes.get(&zone.in_node) else {
        return Err(DspError::InvalidRepeatZone {
            zone_id: zone.zone_id.clone(),
            reason: "重复区入口节点缺失".to_owned(),
        });
    };
    let Some(out_node) = graph.nodes.get(&zone.out_node) else {
        return Err(DspError::InvalidRepeatZone {
            zone_id: zone.zone_id.clone(),
            reason: "重复区出口节点缺失".to_owned(),
        });
    };

    let iter_val = env.builder.alloc_val();
    env.port_values.insert(
        (in_node.id.clone(), REPEAT_ITERATION_PORT.to_owned()),
        PortValue::Val(iter_val, ValType::Scalar),
    );

    let slot_meta = bind_repeat_entries(env, zone, in_node, out)?;
    let mut body_stmts = Vec::new();
    lower_scope(env, &zone.body_nodes, &mut body_stmts)?;
    let carries = bind_repeat_exits(env, zone, out_node, &slot_meta, &mut body_stmts)?;

    out.push(StructuredStmt::Repeat(RepeatRegion {
        iterations: zone.spec.iterations,
        iter_val,
        carries,
        body: body_stmts,
    }));
    Ok(())
}

fn bind_repeat_entries(
    env: &mut GraphLowerEnv<'_, '_>,
    zone: &ZoneInfo,
    in_node: &Node,
    out: &mut Vec<StructuredStmt>,
) -> Result<Vec<RepeatSlotMeta>, DspError> {
    let mut meta = Vec::with_capacity(zone.spec.carry_slots.len());
    for slot in &zone.spec.carry_slots {
        let (init_val, val_type) = {
            let mut ctx = LowerCtx {
                builder: env.builder,
                incoming: env.incoming,
                port_values: &mut env.port_values,
                out,
            };
            match slot.socket_type {
                SocketType::AudioStereo => (ctx.read_stereo(in_node, &slot.id)?, ValType::Stereo),
                SocketType::Control | SocketType::AudioMono | SocketType::Int => (
                    ctx.read_scalar(in_node, &slot.id, slot.default_value.unwrap_or(0.0))?,
                    ValType::Scalar,
                ),
                other => {
                    return Err(DspError::InvalidRepeatZone {
                        zone_id: zone.zone_id.clone(),
                        reason: format!("携带槽 `{}` 使用了不支持的端口类型：{other}", slot.id),
                    });
                },
            }
        };
        let entry_val = env.builder.alloc_val();
        let exit_val = env.builder.alloc_val();
        env.port_values.insert(
            (in_node.id.clone(), slot.id.clone()),
            PortValue::Val(entry_val, val_type),
        );
        meta.push((slot.id.clone(), val_type, init_val, entry_val, exit_val));
    }
    Ok(meta)
}

fn bind_repeat_exits(
    env: &mut GraphLowerEnv<'_, '_>,
    zone: &ZoneInfo,
    out_node: &Node,
    slot_meta: &[RepeatSlotMeta],
    body_stmts: &mut Vec<StructuredStmt>,
) -> Result<Vec<CarryBinding>, DspError> {
    let mut carries = Vec::with_capacity(slot_meta.len());
    for (slot_id, val_type, init_val, entry_val, exit_val) in slot_meta {
        let next_val = {
            let mut ctx = LowerCtx {
                builder: env.builder,
                incoming: env.incoming,
                port_values: &mut env.port_values,
                out: body_stmts,
            };
            match *val_type {
                ValType::Stereo => ctx.read_stereo(out_node, slot_id)?,
                ValType::Scalar => {
                    let fallback = zone
                        .spec
                        .carry_slots
                        .iter()
                        .find(|slot| slot.id == *slot_id)
                        .and_then(|slot| slot.default_value)
                        .unwrap_or(0.0);
                    ctx.read_scalar(out_node, slot_id, fallback)?
                },
            }
        };
        env.port_values.insert(
            (out_node.id.clone(), slot_id.clone()),
            PortValue::Val(*exit_val, *val_type),
        );
        carries.push(CarryBinding {
            entry_val: *entry_val,
            init_val: *init_val,
            next_val,
            exit_val: *exit_val,
        });
    }
    Ok(carries)
}

fn extract_graph_outputs(
    env: &mut GraphLowerEnv<'_, '_>,
    live_nodes: &BTreeSet<NodeId>,
    group_interface: Option<&NodeGroupInterface>,
    out: &mut Vec<StructuredStmt>,
) -> Result<BTreeMap<String, PortValue>, DspError> {
    let graph = env.graph;
    let mut outputs = BTreeMap::new();
    let target_type = if group_interface.is_some() {
        node_types::GROUP_OUTPUT
    } else {
        node_types::AUDIO_OUTPUT
    };
    let Some(out_node) = live_nodes
        .iter()
        .filter_map(|id| graph.nodes.get(id))
        .find(|node| node.type_id == target_type)
    else {
        return Err(DspError::MissingAudioOutput);
    };

    let mut ctx = LowerCtx {
        builder: env.builder,
        incoming: env.incoming,
        port_values: &mut env.port_values,
        out,
    };
    if let Some(interface) = group_interface {
        for socket in &interface.outputs {
            let val = match socket.socket_type {
                SocketType::AudioStereo => {
                    PortValue::Val(ctx.read_stereo(out_node, &socket.id)?, ValType::Stereo)
                },
                SocketType::Control | SocketType::AudioMono | SocketType::Int => PortValue::Val(
                    ctx.read_scalar(out_node, &socket.id, socket.default_value.unwrap_or(0.0))?,
                    ValType::Scalar,
                ),
                SocketType::Note if ctx.has_active_note(out_node, &socket.id) => {
                    PortValue::NoteActive
                },
                _ => continue,
            };
            outputs.insert(socket.id.clone(), val);
        }
    } else {
        let audio = ctx.read_stereo(out_node, "audio")?;
        outputs.insert("audio".to_owned(), PortValue::Val(audio, ValType::Stereo));
    }
    Ok(outputs)
}

fn emit_default_socket_value(
    builder: &mut IrBuilder<'_>,
    out: &mut Vec<StructuredStmt>,
    socket_type: SocketType,
) -> Option<PortValue> {
    match socket_type {
        SocketType::AudioStereo => Some(PortValue::Val(
            builder.emit_zero_stereo(out),
            ValType::Stereo,
        )),
        SocketType::Note => None,
        _ => Some(PortValue::Val(
            builder.emit_const(out, 0.0),
            ValType::Scalar,
        )),
    }
}
