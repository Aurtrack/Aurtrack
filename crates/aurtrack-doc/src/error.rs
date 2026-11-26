use std::path::PathBuf;

use aurtrack_core::{AssetId, CoreError};
use aurtrack_graph::GraphError;
use thiserror::Error;

/// 工程文档校验、文件夹读写、归档导入导出与 Schema 生成的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum DocError {
    #[error("不支持的工程格式版本 {found}，当前仅支持版本 {supported}")]
    UnsupportedFormatVersion { found: u32, supported: u32 },

    #[error("基础域类型校验失败：{0}")]
    Core(#[from] CoreError),

    /// 使用 `Box` 控制 `DocError` 枚举尺寸，避免大型图错误放大全链路 `Result`。
    #[error("节点图校验失败：{0}")]
    Graph(#[source] Box<GraphError>),

    #[error("工程校验失败：{0}")]
    Validation(String),

    #[error("检测到重复的 {kind} 标识：{id}")]
    DuplicateId { kind: &'static str, id: String },

    #[error("引用的 {kind} 不存在：{id}")]
    MissingReference { kind: &'static str, id: String },

    #[error("缺少媒体文件（素材 {asset_id}）：{}", path.display())]
    MissingMediaFile { asset_id: AssetId, path: PathBuf },

    #[error("检测到非法路径穿越或越界路径，已拒绝：{0}")]
    PathTraversal(String),

    #[error("文件读写失败（{}）：{source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON 序列化或解析失败：{0}")]
    Json(#[from] serde_json::Error),

    #[error("工程归档处理失败：{0}")]
    Zip(#[from] zip::result::ZipError),
}

impl DocError {
    /// 携带具体路径构造 IO 错误，便于向用户定位故障文件。
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

impl From<GraphError> for DocError {
    fn from(err: GraphError) -> Self {
        Self::Graph(Box::new(err))
    }
}
