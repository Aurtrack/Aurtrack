use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{AssetId, GroupId, NodeId, ParameterUnit};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::GraphError;
use crate::registry::node_types;
use crate::types::{PortSpec, RepeatZoneConfig, SocketType};

/// 节点图中的单个纯数据节点（不包含任何 UI 坐标、颜色或渲染态）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    pub id: NodeId,
    pub type_id: String,
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_ref: Option<GroupId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_ref: Option<AssetId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_zone: Option<RepeatZoneConfig>,
    #[serde(default)]
    pub bypassed: bool,
}

impl Node {
    pub fn new(id: NodeId, type_id: impl Into<String>) -> Self {
        Self {
            id,
            type_id: type_id.into(),
            params: BTreeMap::new(),
            group_ref: None,
            asset_ref: None,
            repeat_zone: None,
            bypassed: false,
        }
    }

    #[must_use]
    pub fn with_param(mut self, key: impl Into<String>, value: f64) -> Self {
        self.params.insert(key.into(), value);
        self
    }

    #[must_use]
    pub fn with_group_ref(mut self, group_id: GroupId) -> Self {
        self.group_ref = Some(group_id);
        self
    }

    #[must_use]
    pub fn with_asset_ref(mut self, asset_id: AssetId) -> Self {
        self.asset_ref = Some(asset_id);
        self
    }

    #[must_use]
    pub fn with_repeat_zone(mut self, config: RepeatZoneConfig) -> Self {
        self.repeat_zone = Some(config);
        self
    }

    #[must_use]
    pub fn with_bypassed(mut self, bypassed: bool) -> Self {
        self.bypassed = bypassed;
        self
    }
}

/// 指向某个节点上特定端口的稳定引用。
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct PortRef {
    pub node: NodeId,
    pub port: String,
}

impl PortRef {
    pub fn new(node: NodeId, port: impl Into<String>) -> Self {
        Self {
            node,
            port: port.into(),
        }
    }
}

/// 节点之间的有向信号连线；`muted = true` 表示保留连线意图但不参与拓扑依赖与信号传递。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Connection {
    pub from: PortRef,
    pub to: PortRef,
    #[serde(default)]
    pub muted: bool,
}

impl Connection {
    pub fn new(from: PortRef, to: PortRef) -> Self {
        Self {
            from,
            to,
            muted: false,
        }
    }

    #[must_use]
    pub fn with_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

/// 统一的纯数据有向节点图（同时用于轨道处理链、乐器声部图与节点组内部图）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeGraph {
    #[serde(default)]
    pub nodes: BTreeMap<NodeId, Node>,
    #[serde(default)]
    pub connections: Vec<Connection>,
}

impl NodeGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// 添加新节点；若节点 ID 已存在则拒绝。
    pub fn add_node(&mut self, node: Node) -> Result<(), GraphError> {
        if self.nodes.contains_key(&node.id) {
            return Err(GraphError::DuplicateNode(node.id));
        }
        self.nodes.insert(node.id.clone(), node);
        Ok(())
    }

    /// 移除指定节点，并级联清理与其相连的全部连线。
    pub fn remove_node(&mut self, id: &NodeId) -> Result<Node, GraphError> {
        let Some(removed) = self.nodes.remove(id) else {
            return Err(GraphError::UnknownNode(id.clone()));
        };
        self.connections
            .retain(|conn| conn.from.node != *id && conn.to.node != *id);
        Ok(removed)
    }

    /// 建立一条有向连线，要求起止节点均已在图中注册。
    pub fn connect(&mut self, connection: Connection) -> Result<(), GraphError> {
        if !self.nodes.contains_key(&connection.from.node) {
            return Err(GraphError::UnknownNode(connection.from.node));
        }
        if !self.nodes.contains_key(&connection.to.node) {
            return Err(GraphError::UnknownNode(connection.to.node));
        }
        self.connections.push(connection);
        Ok(())
    }

    /// 断开匹配起止端口的连线，返回是否实际移除了至少一条连线。
    pub fn disconnect(&mut self, from: &PortRef, to: &PortRef) -> bool {
        let before = self.connections.len();
        self.connections
            .retain(|conn| conn.from != *from || conn.to != *to);
        self.connections.len() < before
    }

    /// 基于 Kahn 算法计算确定性拓扑顺序（忽略 `muted` 连线）；若存在环路则返回涉及节点。
    pub fn topological_order(&self) -> Result<Vec<NodeId>, GraphError> {
        let mut in_degree: BTreeMap<NodeId, usize> =
            self.nodes.keys().map(|id| (id.clone(), 0)).collect();
        let mut outgoing: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();

        for conn in &self.connections {
            if conn.muted {
                continue;
            }
            if !self.nodes.contains_key(&conn.from.node) {
                return Err(GraphError::UnknownNode(conn.from.node.clone()));
            }
            if !self.nodes.contains_key(&conn.to.node) {
                return Err(GraphError::UnknownNode(conn.to.node.clone()));
            }
            // 按节点对去重后累计入度，避免同一对节点间多条连线重复计数。
            let inserted = outgoing
                .entry(conn.from.node.clone())
                .or_default()
                .insert(conn.to.node.clone());
            if inserted && let Some(degree) = in_degree.get_mut(&conn.to.node) {
                *degree += 1;
            }
        }

        let mut ready: BTreeSet<NodeId> = in_degree
            .iter()
            .filter_map(|(id, &degree)| (degree == 0).then_some(id.clone()))
            .collect();
        let mut order = Vec::with_capacity(self.nodes.len());

        while let Some(current) = ready.pop_first() {
            order.push(current.clone());
            if let Some(neighbors) = outgoing.get(&current) {
                for next in neighbors {
                    if let Some(degree) = in_degree.get_mut(next) {
                        *degree = degree.saturating_sub(1);
                        if *degree == 0 {
                            ready.insert(next.clone());
                        }
                    }
                }
            }
        }

        if order.len() != self.nodes.len() {
            let cycle_nodes = in_degree
                .into_iter()
                .filter_map(|(id, degree)| (degree > 0).then_some(id))
                .collect();
            return Err(GraphError::CycleDetected { nodes: cycle_nodes });
        }
        Ok(order)
    }

    /// 从图内输出节点（`audio.output` / `group.output`）沿活跃连线反向追踪，返回可达节点集合。
    pub fn reachable_from_output(&self) -> BTreeSet<NodeId> {
        let mut incoming: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for conn in &self.connections {
            if !conn.muted
                && self.nodes.contains_key(&conn.from.node)
                && self.nodes.contains_key(&conn.to.node)
            {
                incoming
                    .entry(conn.to.node.clone())
                    .or_default()
                    .push(conn.from.node.clone());
            }
        }

        // 建立重复区出口到入口的反向关联，防止死节点裁剪撕裂成对重复区。
        let mut repeat_inputs: BTreeMap<&str, Vec<NodeId>> = BTreeMap::new();
        for (id, node) in &self.nodes {
            if node.type_id == node_types::ZONE_REPEAT_INPUT
                && let Some(zone) = &node.repeat_zone
            {
                repeat_inputs
                    .entry(zone.zone_id.as_str())
                    .or_default()
                    .push(id.clone());
            }
        }

        let mut visited = BTreeSet::new();
        let mut stack: Vec<NodeId> = self
            .nodes
            .iter()
            .filter_map(|(id, node)| {
                matches!(
                    node.type_id.as_str(),
                    node_types::AUDIO_OUTPUT | node_types::GROUP_OUTPUT
                )
                .then_some(id.clone())
            })
            .collect();

        while let Some(current) = stack.pop() {
            if !visited.insert(current.clone()) {
                continue;
            }
            if let Some(parents) = incoming.get(&current) {
                for parent in parents {
                    if !visited.contains(parent) {
                        stack.push(parent.clone());
                    }
                }
            }
            if let Some(node) = self.nodes.get(&current)
                && node.type_id == node_types::ZONE_REPEAT_OUTPUT
                && let Some(zone) = &node.repeat_zone
                && let Some(inputs) = repeat_inputs.get(zone.zone_id.as_str())
            {
                for input_id in inputs {
                    if !visited.contains(input_id) {
                        stack.push(input_id.clone());
                    }
                }
            }
        }

        visited
    }
}

/// 节点组对外声明的单个输入或输出端口。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupSocket {
    pub id: String,
    pub name: String,
    pub socket_type: SocketType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default)]
    pub unit: ParameterUnit,
}

impl GroupSocket {
    pub fn new(id: impl Into<String>, name: impl Into<String>, socket_type: SocketType) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            socket_type,
            default_value: None,
            min: None,
            max: None,
            unit: ParameterUnit::Generic,
        }
    }

    #[must_use]
    pub fn with_range(mut self, default: f64, min: f64, max: f64, unit: ParameterUnit) -> Self {
        self.default_value = Some(default);
        self.min = Some(min);
        self.max = Some(max);
        self.unit = unit;
        self
    }

    /// 转换为通用端口规范，供 `group.input` / `group.output` / `node.group` 校验复用。
    pub fn to_port_spec(&self) -> PortSpec {
        PortSpec {
            id: self.id.clone(),
            name: self.name.clone(),
            socket_type: self.socket_type,
            default_value: self.default_value,
            min: self.min,
            max: self.max,
            unit: self.unit,
            multi_input: false,
        }
    }
}

/// 节点组显式公开的接口契约（输入与输出端口列表）。
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeGroupInterface {
    #[serde(default)]
    pub inputs: Vec<GroupSocket>,
    #[serde(default)]
    pub outputs: Vec<GroupSocket>,
}

impl NodeGroupInterface {
    pub fn new(inputs: Vec<GroupSocket>, outputs: Vec<GroupSocket>) -> Self {
        Self { inputs, outputs }
    }

    pub fn find_input(&self, id: &str) -> Option<&GroupSocket> {
        self.inputs.iter().find(|socket| socket.id == id)
    }

    pub fn find_output(&self, id: &str) -> Option<&GroupSocket> {
        self.outputs.iter().find(|socket| socket.id == id)
    }
}

/// 可复用、可内省的透明节点组（既是乐器预设，也是效果器与用户自定义子图容器）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeGroup {
    pub id: GroupId,
    pub name: String,
    pub is_instrument: bool,
    pub interface: NodeGroupInterface,
    pub graph: NodeGraph,
}

impl NodeGroup {
    pub fn new(
        id: GroupId,
        name: impl Into<String>,
        is_instrument: bool,
        interface: NodeGroupInterface,
        graph: NodeGraph,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            is_instrument,
            interface,
            graph,
        }
    }
}
