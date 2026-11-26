use aurtrack_command::CommandError;
use aurtrack_core::CoreError;
use aurtrack_doc::DocError;
use aurtrack_dsp::DspError;
use aurtrack_engine::EngineError;
use aurtrack_host::HostError;
use aurtrack_io::IoError;
use aurtrack_media::MediaError;
use thiserror::Error;

/// 运行时会话、音频设备生命周期、媒体缓存、波形查询与插件宿主的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("基础音频类型或处理器错误：{0}")]
    Core(#[from] CoreError),

    /// 使用 `Box` 控制枚举体积，避免大型文档错误放大上层 `Result`。
    #[error("工程文档错误：{0}")]
    Doc(#[source] Box<DocError>),

    #[error("节点图编译错误：{0}")]
    Dsp(#[from] DspError),

    #[error("媒体编解码或波形缓存错误：{0}")]
    Media(#[from] MediaError),

    #[error("CLAP 插件宿主错误：{0}")]
    Host(#[from] HostError),

    #[error("音频引擎错误：{0}")]
    Engine(#[from] EngineError),

    #[error("音频设备输出错误：{0}")]
    Io(#[from] IoError),

    #[error("命令执行错误：{0}")]
    Command(#[from] CommandError),

    #[error("文件系统读写失败：{0}")]
    Filesystem(#[from] std::io::Error),

    #[error("目标对象不存在：{0}")]
    NotFound(String),

    #[error("运行时状态不合法：{0}")]
    InvalidState(String),

    #[error("参数不合法：{0}")]
    InvalidArgs(String),
}

impl From<DocError> for RuntimeError {
    fn from(error: DocError) -> Self {
        Self::Doc(Box::new(error))
    }
}

impl RuntimeError {
    /// 将运行时错误归一化为统一协议层 `CommandError`，便于向 CLI、IPC 与 MCP 返回稳定错误码。
    pub(crate) fn into_command_error(self) -> CommandError {
        match self {
            Self::Command(error) => error,
            Self::Doc(error) => CommandError::DocError(error),
            Self::NotFound(message) => CommandError::NotFound(message),
            Self::InvalidArgs(message) => CommandError::InvalidArgs(message),
            Self::Core(error) => CommandError::ValidationFailed(error.to_string()),
            Self::InvalidState(message) => CommandError::ValidationFailed(message),
            other @ (Self::Dsp(_)
            | Self::Media(_)
            | Self::Host(_)
            | Self::Engine(_)
            | Self::Io(_)
            | Self::Filesystem(_)) => CommandError::InternalError(other.to_string()),
        }
    }
}
