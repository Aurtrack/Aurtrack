use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::GroupId;

use crate::error::GraphError;
use crate::graph::{GroupSocket, NodeGraph, NodeGroup, NodeGroupInterface};
use crate::registry::node_types;

#[derive(Clone, Copy)]
pub(super) struct GroupLookup<'a> {
    pub(super) groups: &'a BTreeMap<GroupId, NodeGroup>,
    pub(super) current: Option<&'a NodeGroup>,
}

impl<'a> GroupLookup<'a> {
    pub(super) fn get(&self, id: &GroupId) -> Option<&'a NodeGroup> {
        if let Some(current) = self.current
            && current.id == *id
        {
            return Some(current);
        }
        self.groups.get(id)
    }

    pub(super) fn interface(&self) -> Option<&'a NodeGroupInterface> {
        self.current.map(|group| &group.interface)
    }
}

/// 校验节点组对外接口的端口命名唯一性与数值范围合法性。
pub(super) fn validate_group_interface(
    group_id: &GroupId,
    interface: &NodeGroupInterface,
) -> Result<(), GraphError> {
    validate_socket_list(group_id, "输入", &interface.inputs)?;
    validate_socket_list(group_id, "输出", &interface.outputs)?;
    Ok(())
}

fn validate_socket_list(
    group_id: &GroupId,
    label: &str,
    sockets: &[GroupSocket],
) -> Result<(), GraphError> {
    let mut seen = BTreeSet::new();
    for socket in sockets {
        if socket.id.trim().is_empty() {
            return Err(GraphError::InvalidGroupInterface {
                group: group_id.clone(),
                reason: format!("{label}端口标识不能为空"),
            });
        }
        if !seen.insert(socket.id.as_str()) {
            return Err(GraphError::InvalidGroupInterface {
                group: group_id.clone(),
                reason: format!("存在重复的{label}端口标识 `{}`", socket.id),
            });
        }
        validate_socket_bounds(group_id, socket)?;
    }
    Ok(())
}

fn validate_socket_bounds(group_id: &GroupId, socket: &GroupSocket) -> Result<(), GraphError> {
    if let Some(min) = socket.min
        && !min.is_finite()
    {
        return Err(GraphError::InvalidGroupInterface {
            group: group_id.clone(),
            reason: format!("端口 `{}` 的下限不是有限数", socket.id),
        });
    }
    if let Some(max) = socket.max
        && !max.is_finite()
    {
        return Err(GraphError::InvalidGroupInterface {
            group: group_id.clone(),
            reason: format!("端口 `{}` 的上限不是有限数", socket.id),
        });
    }
    if let (Some(min), Some(max)) = (socket.min, socket.max)
        && min > max
    {
        return Err(GraphError::InvalidGroupInterface {
            group: group_id.clone(),
            reason: format!("端口 `{}` 的下限 {min} 大于上限 {max}", socket.id),
        });
    }
    if let Some(default) = socket.default_value {
        if !default.is_finite() {
            return Err(GraphError::InvalidGroupInterface {
                group: group_id.clone(),
                reason: format!("端口 `{}` 的默认值不是有限数", socket.id),
            });
        }
        let below_min = socket.min.is_some_and(|lo| default < lo);
        let above_max = socket.max.is_some_and(|hi| default > hi);
        if below_min || above_max {
            return Err(GraphError::InvalidGroupInterface {
                group: group_id.clone(),
                reason: format!("端口 `{}` 的默认值 {default} 超出声明范围", socket.id),
            });
        }
    }
    Ok(())
}

/// 通过三色深度优先搜索检测节点组之间的直接或间接递归环路。
pub(super) fn check_group_recursion_from_graph(
    graph: &NodeGraph,
    lookup: GroupLookup<'_>,
    stack: &mut Vec<GroupId>,
    visited: &mut BTreeSet<GroupId>,
) -> Result<(), GraphError> {
    for node in graph.nodes.values() {
        if node.type_id != node_types::NODE_GROUP {
            continue;
        }
        let Some(target_id) = &node.group_ref else {
            return Err(GraphError::MissingGroupRef {
                node: node.id.clone(),
            });
        };
        if let Some(pos) = stack.iter().position(|existing| existing == target_id) {
            let mut chain = stack[pos..].to_vec();
            chain.push(target_id.clone());
            return Err(GraphError::GroupRecursionCycle { chain });
        }
        if visited.contains(target_id) {
            continue;
        }
        let Some(target_group) = lookup.get(target_id) else {
            return Err(GraphError::UnknownGroupRef {
                node: node.id.clone(),
                group: target_id.clone(),
            });
        };
        stack.push(target_id.clone());
        check_group_recursion_from_graph(&target_group.graph, lookup, stack, visited)?;
        stack.pop();
        visited.insert(target_id.clone());
    }
    Ok(())
}
