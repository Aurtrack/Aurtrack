use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::NodeId;

use crate::error::GraphError;
use crate::graph::NodeGraph;
use crate::registry::{REPEAT_ITERATION_PORT, node_types};
use crate::types::{MAX_REPEAT_ITERATIONS, RepeatZoneSpec};

/// 校验图内全部重复区入口/出口配对、迭代次数范围（1..=64）与携带槽合法性。
pub(super) fn validate_repeat_zones(
    graph: &NodeGraph,
) -> Result<Vec<(String, NodeId, NodeId)>, GraphError> {
    let mut inputs: BTreeMap<&str, (&NodeId, &RepeatZoneSpec)> = BTreeMap::new();
    let mut outputs: BTreeMap<&str, (&NodeId, &RepeatZoneSpec)> = BTreeMap::new();

    for (id, node) in &graph.nodes {
        let is_in = node.type_id == node_types::ZONE_REPEAT_INPUT;
        let is_out = node.type_id == node_types::ZONE_REPEAT_OUTPUT;
        if !is_in && !is_out {
            continue;
        }
        let Some(spec) = &node.repeat_zone else {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: String::new(),
                reason: format!("重复区节点 `{id}` 缺少 repeat_zone 规格配置"),
            });
        };
        validate_repeat_spec(spec)?;

        let bucket = if is_in { &mut inputs } else { &mut outputs };
        if bucket.insert(spec.zone_id.as_str(), (id, spec)).is_some() {
            let role = if is_in { "入口" } else { "出口" };
            return Err(GraphError::InvalidRepeatZone {
                zone_id: spec.zone_id.clone(),
                reason: format!("同一重复区存在多个{role}节点"),
            });
        }
    }

    let mut pairs = Vec::with_capacity(inputs.len());
    for (zone_id, (in_id, in_spec)) in &inputs {
        let Some((out_id, out_spec)) = outputs.remove(zone_id) else {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: (*zone_id).to_owned(),
                reason: "缺少配对的 `zone.repeat.output` 出口节点".to_owned(),
            });
        };
        if *in_spec != out_spec {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: (*zone_id).to_owned(),
                reason: "重复区入口与出口声明的迭代次数或携带槽不一致".to_owned(),
            });
        }
        pairs.push(((*zone_id).to_owned(), (*in_id).clone(), out_id.clone()));
    }

    if let Some((dangling_zone, _)) = outputs.into_iter().next() {
        return Err(GraphError::InvalidRepeatZone {
            zone_id: dangling_zone.to_owned(),
            reason: "缺少配对的 `zone.repeat.input` 入口节点".to_owned(),
        });
    }
    Ok(pairs)
}

fn validate_repeat_spec(spec: &RepeatZoneSpec) -> Result<(), GraphError> {
    if spec.zone_id.trim().is_empty() {
        return Err(GraphError::InvalidRepeatZone {
            zone_id: spec.zone_id.clone(),
            reason: "重复区 zone_id 不能为空".to_owned(),
        });
    }
    if !(1..=MAX_REPEAT_ITERATIONS).contains(&spec.iterations) {
        return Err(GraphError::InvalidRepeatZone {
            zone_id: spec.zone_id.clone(),
            reason: format!(
                "迭代次数 {} 超出允许范围 [1, {MAX_REPEAT_ITERATIONS}]",
                spec.iterations
            ),
        });
    }
    let mut seen = BTreeSet::new();
    for slot in &spec.carry_slots {
        if slot.id.trim().is_empty() {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: spec.zone_id.clone(),
                reason: "携带槽标识不能为空".to_owned(),
            });
        }
        if slot.id == REPEAT_ITERATION_PORT {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: spec.zone_id.clone(),
                reason: format!("携带槽标识不能使用保留端口名 `{REPEAT_ITERATION_PORT}`"),
            });
        }
        if !seen.insert(slot.id.as_str()) {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: spec.zone_id.clone(),
                reason: format!("存在重复的携带槽标识 `{}`", slot.id),
            });
        }
        if let Some(default) = slot.default_value
            && !default.is_finite()
        {
            return Err(GraphError::InvalidRepeatZone {
                zone_id: spec.zone_id.clone(),
                reason: format!("携带槽 `{}` 的默认值不是有限数", slot.id),
            });
        }
    }
    Ok(())
}

/// 校验每个重复区的出口不位于自身入口的活跃上游，保障展开时的单向因果序。
pub(super) fn validate_repeat_zone_causality(
    graph: &NodeGraph,
    pairs: &[(String, NodeId, NodeId)],
) -> Result<(), GraphError> {
    if pairs.is_empty() {
        return Ok(());
    }
    let mut incoming: BTreeMap<&NodeId, Vec<&NodeId>> = BTreeMap::new();
    for conn in &graph.connections {
        if !conn.muted {
            incoming
                .entry(&conn.to.node)
                .or_default()
                .push(&conn.from.node);
        }
    }

    for (zone_id, in_id, out_id) in pairs {
        let mut stack = vec![in_id];
        let mut visited = BTreeSet::new();
        while let Some(current) = stack.pop() {
            if !visited.insert(current) {
                continue;
            }
            if current == out_id {
                return Err(GraphError::InvalidRepeatZone {
                    zone_id: zone_id.clone(),
                    reason: "重复区出口位于其自身入口的活跃上游，违反单向因果顺序".to_owned(),
                });
            }
            if let Some(parents) = incoming.get(current) {
                stack.extend(parents.iter().copied());
            }
        }
    }
    Ok(())
}
