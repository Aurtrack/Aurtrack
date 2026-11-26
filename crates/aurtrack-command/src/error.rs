use aurtrack_core::CoreError;
use aurtrack_doc::DocError;
use aurtrack_graph::GraphError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 协议层统一错误体，供 CLI JSON、IPC 与 MCP 错误响应复用。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

impl ErrorBody {
    /// 使用稳定错误码与中文错误说明构造错误体。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// 统一命令注册、参数解析、文档会话与撤销执行的错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum CommandError {
    #[error("未知命令：{0}")]
    UnknownCommand(String),

    #[error("命令参数非法：{0}")]
    InvalidArgs(String),

    #[error("目标对象不存在：{0}")]
    NotFound(String),

    #[error("校验失败：{0}")]
    ValidationFailed(String),

    #[error("没有可撤销的历史记录")]
    NothingToUndo,

    #[error("没有可重做的历史记录")]
    NothingToRedo,

    /// 使用 `Box` 控制枚举体积，避免大型文档错误放大全链路 `Result`。
    #[error("工程文档错误：{0}")]
    DocError(#[source] Box<DocError>),

    #[error("命令执行内部错误：{0}")]
    InternalError(String),
}

impl CommandError {
    /// 返回机器可稳定匹配的协议错误码。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnknownCommand(_) => "unknown_command",
            Self::InvalidArgs(_) => "invalid_args",
            Self::NotFound(_) => "not_found",
            Self::ValidationFailed(_) => "validation_failed",
            Self::NothingToUndo => "nothing_to_undo",
            Self::NothingToRedo => "nothing_to_redo",
            Self::DocError(_) => "doc_error",
            Self::InternalError(_) => "internal_error",
        }
    }

    /// 返回面向用户与 AI Agent 的简体中文错误说明。
    pub fn message(&self) -> String {
        self.to_string()
    }

    /// 转换为可序列化的协议错误体。
    pub fn to_error_body(&self) -> ErrorBody {
        ErrorBody::new(self.code(), self.to_string())
    }

    /// 将文档静态校验阶段返回的 `DocError` 归一化为 `ValidationFailed`。
    #[allow(clippy::needless_pass_by_value)]
    pub(crate) fn from_validation(err: DocError) -> Self {
        Self::ValidationFailed(err.to_string())
    }
}

impl From<DocError> for CommandError {
    fn from(err: DocError) -> Self {
        Self::DocError(Box::new(err))
    }
}

impl From<CoreError> for CommandError {
    fn from(err: CoreError) -> Self {
        Self::ValidationFailed(err.to_string())
    }
}

impl From<GraphError> for CommandError {
    fn from(err: GraphError) -> Self {
        Self::ValidationFailed(err.to_string())
    }
}
