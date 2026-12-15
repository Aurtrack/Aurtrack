use std::io;

use aurtrack_core::CoreError;
use thiserror::Error;

/// CLAP 插件宿主与扫描器的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum HostError {
    #[error("插件宿主 I/O 失败：{0}")]
    Io(#[from] io::Error),
    #[error("加载 CLAP 插件失败：{0}")]
    Load(String),
    #[error("插件 ID 不合法：{0}")]
    InvalidPluginId(String),
    #[error("音频缓冲参数不合法：{0}")]
    InvalidBuffer(String),
    #[error("插件端口不满足立体声约束：{0}")]
    UnsupportedPorts(String),
    #[error("插件状态存取失败：{0}")]
    State(String),
    #[error("插件音频处理失败：{0}")]
    Process(String),
    #[error("隔离扫描插件 `{path}` 失败：{reason}")]
    Scanner { path: String, reason: String },
    #[error("隔离扫描插件 `{path}` 超时（>{timeout_ms} ms），已强制终止子进程")]
    ScannerTimeout { path: String, timeout_ms: u64 },
    #[error("插件 GUI 操作失败：{0}")]
    Gui(String),
    #[error("插件主线程控制通道已关闭")]
    MainThreadClosed,
    #[error("{0}")]
    Core(#[from] CoreError),
}

impl From<HostError> for CoreError {
    fn from(error: HostError) -> Self {
        match error {
            HostError::Core(core_error) => core_error,
            other => Self::Processor(other.to_string()),
        }
    }
}
