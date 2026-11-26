use aurtrack_core::{AssetId, CoreError, GroupId, NodeId};
use aurtrack_graph::GraphError;
use thiserror::Error;

/// 节点图编译、采样资源绑定与实时块执行器的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Error)]
pub enum DspError {
    #[error("基础音频类型错误：{0}")]
    Core(#[from] CoreError),

    #[error("节点图校验失败：{0}")]
    Graph(#[from] GraphError),

    #[error("节点图缺少有效的立体声音频输出端口")]
    MissingAudioOutput,

    #[error("节点 {node} 使用了编译器尚未支持的节点类型：{node_type}")]
    UnsupportedNodeType { node: NodeId, node_type: String },

    #[error("采样回放节点 {node} 未绑定采样资源，请设置 asset_ref 或在 SampleBank 提供默认采样")]
    UnboundSampleAsset { node: NodeId },

    #[error("采样回放节点 {node} 引用的采样资源不存在：{asset_id}")]
    MissingSampleAsset { node: NodeId, asset_id: AssetId },

    #[error("采样数据不合法：{reason}")]
    InvalidSampleData { reason: String },

    #[error("节点组 {group} 内联展开深度超出安全上限（最大 {max_depth} 层）")]
    GroupInlineDepthExceeded { group: GroupId, max_depth: usize },

    #[error("编译后指令数量超出实时预算上限：{instructions} > {limit}")]
    ProgramTooLarge { instructions: usize, limit: usize },

    #[error("复音数配置不合法：{requested}，允许范围为 {min}..={max}")]
    InvalidPolyphony { requested: u16, min: u16, max: u16 },

    #[error("参数 `{key}` 不合法：{reason}")]
    InvalidParameter { key: String, reason: String },

    #[error("重复区 `{zone_id}` 无法编译：{reason}")]
    InvalidRepeatZone { zone_id: String, reason: String },

    #[error("节点 {node} 的端口 `{port}` 绑定失败：{reason}")]
    InvalidPortBinding {
        node: NodeId,
        port: String,
        reason: String,
    },
}

impl DspError {
    /// 转换为 `aurtrack_core::CoreError`，便于通过 `BlockProcessor` 契约向上传递。
    pub fn into_core_error(self) -> CoreError {
        match self {
            Self::Core(err) => err,
            other => CoreError::Processor(other.to_string()),
        }
    }
}
