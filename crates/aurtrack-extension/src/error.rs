use thiserror::Error;

/// 扩展清单校验、发现、权限治理、模板渲染与子进程执行的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum ExtensionError {
    #[error("扩展清单无效：{0}")]
    InvalidManifest(String),

    #[error("未找到扩展：{0}")]
    NotFound(String),

    #[error("未找到扩展动作：{0}")]
    ActionNotFound(String),

    #[error("扩展参数无效：{0}")]
    InvalidParam(String),

    #[error("扩展权限不足：{0}")]
    PermissionDenied(String),

    #[error("宏模板渲染失败：{0}")]
    TemplateError(String),

    #[error("外部扩展子进程执行失败：{0}")]
    ProcessFailed(String),

    #[error("外部扩展子进程执行超时（超过 {timeout_ms} ms）")]
    Timeout { timeout_ms: u64 },

    #[error("外部扩展子进程输出超过上限（最大 {max_bytes} 字节）")]
    OutputTooLarge { max_bytes: usize },

    #[error("扩展 IO 错误：{0}")]
    Io(#[from] std::io::Error),
}

impl ExtensionError {
    /// 返回稳定的机器可读错误码，便于命令层与 IPC 统一映射。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidManifest(_) => "invalid_manifest",
            Self::NotFound(_) => "extension_not_found",
            Self::ActionNotFound(_) => "extension_action_not_found",
            Self::InvalidParam(_) => "invalid_param",
            Self::PermissionDenied(_) => "permission_denied",
            Self::TemplateError(_) => "template_error",
            Self::ProcessFailed(_) => "process_failed",
            Self::Timeout { .. } => "extension_timeout",
            Self::OutputTooLarge { .. } => "output_too_large",
            Self::Io(_) => "io_error",
        }
    }
}
