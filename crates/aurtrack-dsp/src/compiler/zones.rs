use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::NodeId;
use aurtrack_graph::{NodeGraph, RepeatZoneSpec, node_types};

use crate::DspError;

/// 单个重复区在静态图中的作用域划分结果。
#[derive(Debug, Clone)]
pub(crate) struct ZoneInfo {
    pub(crate) zone_id: String,
    pub(crate) in_node: NodeId,
    pub(crate) out_node: NodeId,
    pub(crate) spec: RepeatZoneSpec,
    /// 重复区体内的节点集合（不含 `in_node` 与 `out_node`，含嵌套子重复区节点）。
    pub(crate) body_nodes: BTreeSet<NodeId>,
    /// 完整节点集合：`body_nodes ∪ {in_node, out_node}`。
    pub(crate) full_nodes: BTreeSet<NodeId>,
}

/// 单个作用域内参与拓扑排序的超节点条目（普通节点或折叠后的直接子重复区）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ScopeItem {
    Node(NodeId),
    Zone(usize),
}

/// 图内活跃（非 muted）邻接表，仅包含从输出可达的节点。
pub(crate) struct ActiveAdjacency {
    pub(crate) outgoing: BTreeMap<NodeId, Vec<NodeId>>,
    pub(crate) incoming: BTreeMap<NodeId, Vec<NodeId>>,
}

impl ActiveAdjacency {
    pub(crate) fn build(graph: &NodeGraph, live_nodes: &BTreeSet<NodeId>) -> Self {
        let mut outgoing: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        let mut incoming: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for conn in &graph.connections {
            if conn.muted {
                continue;
            }
            if live_nodes.contains(&conn.from.node) && live_nodes.contains(&conn.to.node) {
                outgoing
                    .entry(conn.from.node.clone())
                    .or_default()
                    .push(conn.to.node.clone());
                incoming
                    .entry(conn.to.node.clone())
                    .or_default()
                    .push(conn.from.node.clone());
            }
        }
        Self { outgoing, incoming }
    }
}

/// 发现图中所有可达重复区，计算各自循环体节点集并校验嵌套合法性与无非法逃逸边。
pub(crate) fn discover_repeat_zones(
    graph: &NodeGraph,
    live_nodes: &BTreeSet<NodeId>,
    adj: &ActiveAdjacency,
) -> Result<Vec<ZoneInfo>, DspError> {
    let pairs = collect_live_zone_pairs(graph, live_nodes)?;
    let mut zones = Vec::with_capacity(pairs.len());

    for (zone_id, in_node, out_node, spec) in pairs {
        let desc_in = reachable_forward(&in_node, &out_node, &adj.outgoing);
        let anc_out = reachable_backward(&out_node, &in_node, &adj.incoming);
        let mut anc_in = reachable_backward_all(&in_node, &adj.incoming);
        anc_in.insert(in_node.clone());

        let core_body: BTreeSet<NodeId> = desc_in.intersection(&anc_out).cloned().collect();
        validate_no_zone_escape(&zone_id, &in_node, &out_node, &core_body, adj)?;

        let body_nodes =
            expand_private_invariants(graph, &core_body, &anc_out, &anc_in, &out_node, adj);
        let mut full_nodes = body_nodes.clone();
        full_nodes.insert(in_node.clone());
        full_nodes.insert(out_node.clone());

        zones.push(ZoneInfo {
            zone_id,
            in_node,
            out_node,
            spec,
            body_nodes,
            full_nodes,
        });
    }

    validate_zone_nesting(&zones)?;
    Ok(zones)
}

fn collect_live_zone_pairs(
    graph: &NodeGraph,
    live_nodes: &BTreeSet<NodeId>,
) -> Result<Vec<(String, NodeId, NodeId, RepeatZoneSpec)>, DspError> {
    let mut inputs: BTreeMap<String, (NodeId, RepeatZoneSpec)> = BTreeMap::new();
    let mut outputs: BTreeMap<String, NodeId> = BTreeMap::new();

    for id in live_nodes {
        let Some(node) = graph.nodes.get(id) else {
            continue;
        };
        if node.type_id == node_types::ZONE_REPEAT_INPUT {
            let Some(spec) = node.repeat_zone.clone() else {
                return Err(DspError::InvalidRepeatZone {
                    zone_id: String::new(),
                    reason: format!("重复区入口节点 `{id}` 缺少 repeat_zone 配置"),
                });
            };
            inputs.insert(spec.zone_id.clone(), (id.clone(), spec));
        } else if node.type_id == node_types::ZONE_REPEAT_OUTPUT {
            let Some(spec) = &node.repeat_zone else {
                return Err(DspError::InvalidRepeatZone {
                    zone_id: String::new(),
                    reason: format!("重复区出口节点 `{id}` 缺少 repeat_zone 配置"),
                });
            };
            outputs.insert(spec.zone_id.clone(), id.clone());
        }
    }

    let mut pairs = Vec::with_capacity(inputs.len());
    for (zone_id, (in_id, spec)) in inputs {
        let Some(out_id) = outputs.remove(&zone_id) else {
            return Err(DspError::InvalidRepeatZone {
                zone_id,
                reason: "重复区入口可达但缺少配对的可达出口节点".to_owned(),
            });
        };
        pairs.push((zone_id, in_id, out_id, spec));
    }
    if let Some((zone_id, _)) = outputs.into_iter().next() {
        return Err(DspError::InvalidRepeatZone {
            zone_id,
            reason: "重复区出口可达但缺少配对的可达入口节点".to_owned(),
        });
    }
    Ok(pairs)
}

fn reachable_forward(
    start: &NodeId,
    stop: &NodeId,
    outgoing: &BTreeMap<NodeId, Vec<NodeId>>,
) -> BTreeSet<NodeId> {
    let mut visited = BTreeSet::new();
    let mut stack = Vec::new();
    if let Some(nexts) = outgoing.get(start) {
        for next in nexts {
            if next != stop {
                stack.push(next.clone());
            }
        }
    }
    while let Some(curr) = stack.pop() {
        if curr == *stop || !visited.insert(curr.clone()) {
            continue;
        }
        if let Some(nexts) = outgoing.get(&curr) {
            for next in nexts {
                if next != stop && !visited.contains(next) {
                    stack.push(next.clone());
                }
            }
        }
    }
    visited
}

fn reachable_backward(
    start: &NodeId,
    stop: &NodeId,
    incoming: &BTreeMap<NodeId, Vec<NodeId>>,
) -> BTreeSet<NodeId> {
    let mut visited = BTreeSet::new();
    let mut stack = Vec::new();
    if let Some(prevs) = incoming.get(start) {
        for prev in prevs {
            if prev != stop {
                stack.push(prev.clone());
            }
        }
    }
    while let Some(curr) = stack.pop() {
        if curr == *stop || !visited.insert(curr.clone()) {
            continue;
        }
        if let Some(prevs) = incoming.get(&curr) {
            for prev in prevs {
                if prev != stop && !visited.contains(prev) {
                    stack.push(prev.clone());
                }
            }
        }
    }
    visited
}

fn reachable_backward_all(
    start: &NodeId,
    incoming: &BTreeMap<NodeId, Vec<NodeId>>,
) -> BTreeSet<NodeId> {
    let mut visited = BTreeSet::new();
    let mut stack = vec![start.clone()];
    while let Some(curr) = stack.pop() {
        if let Some(prevs) = incoming.get(&curr) {
            for prev in prevs {
                if visited.insert(prev.clone()) {
                    stack.push(prev.clone());
                }
            }
        }
    }
    visited
}

fn validate_no_zone_escape(
    zone_id: &str,
    in_node: &NodeId,
    out_node: &NodeId,
    core_body: &BTreeSet<NodeId>,
    adj: &ActiveAdjacency,
) -> Result<(), DspError> {
    let check_node = |src: &NodeId| -> Result<(), DspError> {
        if let Some(targets) = adj.outgoing.get(src) {
            for target in targets {
                if target != out_node && !core_body.contains(target) {
                    return Err(DspError::InvalidRepeatZone {
                        zone_id: zone_id.to_owned(),
                        reason: format!(
                            "循环内部节点 `{src}` 直接连向循环外节点 `{target}`，请经由 `zone.repeat.output` 导出"
                        ),
                    });
                }
            }
        }
        Ok(())
    };
    check_node(in_node)?;
    for member in core_body {
        check_node(member)?;
    }
    Ok(())
}

/// 将仅服务于当前重复区且不属于全局边界的纯辅助子树归入循环体，交由后续 LICM 显式提升。
fn expand_private_invariants(
    graph: &NodeGraph,
    core_body: &BTreeSet<NodeId>,
    anc_out: &BTreeSet<NodeId>,
    anc_in: &BTreeSet<NodeId>,
    out_node: &NodeId,
    adj: &ActiveAdjacency,
) -> BTreeSet<NodeId> {
    let mut body = core_body.clone();
    loop {
        let mut added = Vec::new();
        for candidate in anc_out {
            if body.contains(candidate) || anc_in.contains(candidate) || candidate == out_node {
                continue;
            }
            let Some(node) = graph.nodes.get(candidate) else {
                continue;
            };
            if !is_pure_invariant_candidate(&node.type_id) {
                continue;
            }
            let Some(targets) = adj.outgoing.get(candidate) else {
                continue;
            };
            let exclusive_to_zone = !targets.is_empty()
                && targets
                    .iter()
                    .all(|target| target == out_node || body.contains(target));
            if exclusive_to_zone {
                added.push(candidate.clone());
            }
        }
        if added.is_empty() {
            break;
        }
        for node_id in added {
            body.insert(node_id);
        }
    }
    body
}

/// 仅允许纯无状态计算节点被归类为循环私有不变量候选，避免误复制有状态振荡器/滤波器。
fn is_pure_invariant_candidate(type_id: &str) -> bool {
    matches!(
        type_id,
        node_types::VALUE_FLOAT
            | node_types::VALUE_INT
            | node_types::MATH_ADD
            | node_types::MATH_SUB
            | node_types::MATH_MUL
            | node_types::MATH_DIV
            | node_types::MATH_POW
            | node_types::MATH_SIN
            | node_types::MATH_COS
            | node_types::MATH_EXP
            | node_types::MATH_ABS
            | node_types::MATH_SQRT
            | node_types::MATH_TANH
            | node_types::MATH_CLAMP
            | node_types::MATH_MAP_RANGE
            | node_types::MATH_SELECT
            | node_types::STEREO_PAN
            | node_types::STEREO_GAIN
            | node_types::STEREO_WIDTH
            | node_types::STEREO_FROM_MONO
            | node_types::MONO_TO_STEREO_SPLIT
            | node_types::STEREO_MIX
    )
}

fn validate_zone_nesting(zones: &[ZoneInfo]) -> Result<(), DspError> {
    for (idx_a, zone_a) in zones.iter().enumerate() {
        for zone_b in zones.iter().skip(idx_a + 1) {
            let disjoint = zone_a.full_nodes.is_disjoint(&zone_b.full_nodes);
            let a_in_b = zone_a.full_nodes.is_subset(&zone_b.body_nodes);
            let b_in_a = zone_b.full_nodes.is_subset(&zone_a.body_nodes);
            if !disjoint && !a_in_b && !b_in_a {
                return Err(DspError::InvalidRepeatZone {
                    zone_id: zone_a.zone_id.clone(),
                    reason: format!(
                        "与重复区 `{}` 存在交叉重叠，仅允许互不相交或严格嵌套",
                        zone_b.zone_id
                    ),
                });
            }
        }
    }
    Ok(())
}

/// 返回在当前作用域 `scope_nodes` 内直接隶属（不被其他子重复区包裹）的重复区索引列表。
pub(crate) fn direct_child_zones(scope_nodes: &BTreeSet<NodeId>, zones: &[ZoneInfo]) -> Vec<usize> {
    let mut candidates = Vec::new();
    for (idx, zone) in zones.iter().enumerate() {
        if zone.full_nodes.is_subset(scope_nodes) {
            candidates.push(idx);
        }
    }
    candidates
        .iter()
        .copied()
        .filter(|&idx| {
            !candidates.iter().any(|&other| {
                other != idx && zones[idx].full_nodes.is_subset(&zones[other].body_nodes)
            })
        })
        .collect()
}

/// 将作用域内的普通节点与直接子重复区折叠为超节点并执行确定性 Kahn 拓扑排序。
pub(crate) fn topological_scope_items(
    scope_nodes: &BTreeSet<NodeId>,
    child_zones: &[usize],
    zones: &[ZoneInfo],
    adj: &ActiveAdjacency,
) -> Result<Vec<ScopeItem>, DspError> {
    let mut node_to_item: BTreeMap<NodeId, ScopeItem> = BTreeMap::new();
    let mut items: BTreeSet<ScopeItem> = BTreeSet::new();

    for &zone_idx in child_zones {
        let item = ScopeItem::Zone(zone_idx);
        items.insert(item.clone());
        for member in &zones[zone_idx].full_nodes {
            node_to_item.insert(member.clone(), item.clone());
        }
    }
    for node_id in scope_nodes {
        if !node_to_item.contains_key(node_id) {
            let item = ScopeItem::Node(node_id.clone());
            items.insert(item.clone());
            node_to_item.insert(node_id.clone(), item);
        }
    }

    let mut in_degree: BTreeMap<ScopeItem, usize> =
        items.iter().cloned().map(|it| (it, 0)).collect();
    let mut edges: BTreeMap<ScopeItem, BTreeSet<ScopeItem>> = BTreeMap::new();

    for src in scope_nodes {
        let Some(src_item) = node_to_item.get(src) else {
            continue;
        };
        if let Some(targets) = adj.outgoing.get(src) {
            for dst in targets {
                let Some(dst_item) = node_to_item.get(dst) else {
                    continue;
                };
                if src_item != dst_item
                    && edges
                        .entry(src_item.clone())
                        .or_default()
                        .insert(dst_item.clone())
                    && let Some(deg) = in_degree.get_mut(dst_item)
                {
                    *deg += 1;
                }
            }
        }
    }

    let mut ready: BTreeSet<ScopeItem> = in_degree
        .iter()
        .filter_map(|(item, &deg)| (deg == 0).then_some(item.clone()))
        .collect();
    let mut order = Vec::with_capacity(items.len());

    while let Some(current) = ready.pop_first() {
        order.push(current.clone());
        if let Some(nexts) = edges.get(&current) {
            for next in nexts {
                if let Some(deg) = in_degree.get_mut(next) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert(next.clone());
                    }
                }
            }
        }
    }

    if order.len() != items.len() {
        return Err(DspError::InvalidRepeatZone {
            zone_id: String::new(),
            reason: "重复区边界存在跨区循环依赖，无法生成有效因果顺序".to_owned(),
        });
    }
    Ok(order)
}
