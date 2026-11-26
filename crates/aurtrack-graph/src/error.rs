use aurtrack_core::{CoreError, GroupId, NodeId};
use thiserror::Error;

use crate::types::SocketType;

/// 节点图构建、拓扑排序与静态校验的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Error)]
pub enum GraphError {
    #[error("基础类型错误：{0}")]
    Core(#[from] CoreError),

    #[error("节点已存在：{0}")]
    DuplicateNode(NodeId),

    #[error("未知节点：{0}")]
    UnknownNode(NodeId),

    #[error("节点 {node} 使用了未知节点类型：{node_type}")]
    UnknownNodeType { node: NodeId, node_type: String },

    #[error("节点 {node} 不存在端口：{port}")]
    UnknownPort { node: NodeId, port: String },

    #[error("端口方向不匹配：节点 {node} 的端口 {port} 期望作为{expected}")]
    InvalidPortDirection {
        node: NodeId,
        port: String,
        expected: &'static str,
    },

    #[error(
        "端口类型不匹配：{from_node}.{from_port}（{from_type}）无法连接到 \
         {to_node}.{to_port}（{to_type}）"
    )]
    SocketTypeMismatch {
        from_node: NodeId,
        from_port: String,
        from_type: SocketType,
        to_node: NodeId,
        to_port: String,
        to_type: SocketType,
    },

    #[error("检测到图环路，涉及节点：{nodes:?}")]
    CycleDetected { nodes: Vec<NodeId> },

    #[error("输入端口 {node}.{port} 不支持多路连接，已存在活跃上游连线")]
    DuplicateInputConnection { node: NodeId, port: String },

    #[error("节点组实例 {node} 缺少目标组引用（group_ref）")]
    MissingGroupRef { node: NodeId },

    #[error("节点 {node} 引用了未知节点组：{group}")]
    UnknownGroupRef { node: NodeId, group: GroupId },

    #[error("检测到节点组递归环路：{chain:?}")]
    GroupRecursionCycle { chain: Vec<GroupId> },

    #[error("节点 {node} 的参数 {param} 数值 {value} 超出合法范围 [{min}, {max}]")]
    ParameterOutOfRange {
        node: NodeId,
        param: String,
        value: f64,
        min: f64,
        max: f64,
    },

    #[error("节点 {node} 的参数 {param} 不是有限数：{value}")]
    NonFiniteParameter {
        node: NodeId,
        param: String,
        value: f64,
    },

    #[error("节点 {node} 存在未定义的输入参数：{param}")]
    UnknownParameter { node: NodeId, param: String },

    #[error("节点图缺少有效输出节点（需包含 `audio.output` 或 `group.output`）")]
    MissingOutputNode,

    #[error("重复区配对非法（区标识 {zone_id}）：{reason}")]
    InvalidRepeatZone { zone_id: String, reason: String },

    #[error("节点组 {group} 的接口声明无效：{reason}")]
    InvalidGroupInterface { group: GroupId, reason: String },

    #[error("节点 {node} 的上下文配置无效：{reason}")]
    InvalidNodeContext { node: NodeId, reason: String },
}
