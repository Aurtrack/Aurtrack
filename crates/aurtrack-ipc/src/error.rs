use std::io;
use std::path::PathBuf;

use aurtrack_command::ErrorBody;
use thiserror::Error;

/// 本地会话 IPC 的统一错误类型，涵盖传输、认证、限流、会话文件与协议编解码失败。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum IpcError {
    /// 底层系统 IO 错误（超时由 `Timeout` 单独承载）。
    #[error("IPC IO 错误：{0}")]
    Io(#[source] io::Error),

    /// JSON 序列化或反序列化失败。
    #[error("IPC JSON 编解码失败：{0}")]
    Json(#[from] serde_json::Error),

    /// Bearer 令牌缺失或不匹配。
    #[error("IPC 认证失败：{0}")]
    Unauthorized(String),

    /// 单行报文长度超出上限，拒绝继续读取以防无换行内存耗尽攻击。
    #[error("IPC 报文超出最大长度限制（上限 {max_bytes} 字节）")]
    FrameTooLarge { max_bytes: usize },

    /// 服务端活跃并发连接数已达上限。
    #[error("IPC 并发连接数已达上限（最大 {max_connections} 条）")]
    ConnectionLimitReached { max_connections: usize },

    /// 未找到运行中的本地会话或会话文件指向已失效端口。
    #[error("未找到运行中的 Aurtrack 会话（会话文件：{}）", path.display())]
    SessionNotRunning { path: PathBuf },

    /// 会话描述文件内容损坏、字段非法或协议版本不兼容。
    #[error("会话文件无效：{0}")]
    InvalidSession(String),

    /// 套接字连接、读取或写入超时。
    #[error("IPC 通信超时：{detail}")]
    Timeout { detail: String },

    /// 对端在完整响应返回前断开连接。
    #[error("IPC 连接已关闭：{0}")]
    ConnectionClosed(String),

    /// 系统安全随机数熵源不可用，拒绝降级为可预测令牌。
    #[error("无法从系统安全随机源生成会话令牌：{0}")]
    EntropyUnavailable(String),

    /// 报文格式违约或编码非法。
    #[error("IPC 协议错误：{0}")]
    Protocol(String),

    /// 远端命令处理器返回的业务错误，完整保留协议错误码与中文说明。
    #[error("远端命令执行失败 [{}]：{}", .0.code, .0.message)]
    RemoteCommand(ErrorBody),
}

impl IpcError {
    /// 返回稳定机器错误码，供服务端错误响应与上层 CLI/MCP 诊断复用。
    pub fn code(&self) -> &str {
        match self {
            Self::Io(_) => "ipc_io_error",
            Self::Json(_) => "ipc_json_error",
            Self::Unauthorized(_) => "unauthorized",
            Self::FrameTooLarge { .. } => "frame_too_large",
            Self::ConnectionLimitReached { .. } => "connection_limit_reached",
            Self::SessionNotRunning { .. } => "session_not_running",
            Self::InvalidSession(_) => "invalid_session",
            Self::Timeout { .. } => "ipc_timeout",
            Self::ConnectionClosed(_) => "connection_closed",
            Self::EntropyUnavailable(_) => "entropy_unavailable",
            Self::Protocol(_) => "ipc_protocol_error",
            Self::RemoteCommand(body) => body.code.as_str(),
        }
    }

    /// 转换为统一协议错误体，避免丢失已有的远端业务错误码。
    pub fn to_error_body(&self) -> ErrorBody {
        match self {
            Self::RemoteCommand(body) => body.clone(),
            _ => ErrorBody::new(self.code(), self.to_string()),
        }
    }

    /// 将底层 `io::Error` 归一化，区分超时与常规 IO 错误。
    pub fn from_io(err: io::Error) -> Self {
        if matches!(
            err.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ) {
            Self::Timeout {
                detail: err.to_string(),
            }
        } else {
            Self::Io(err)
        }
    }

    /// 判断是否属于可触发“读会话文件重连一次”的链路中断错误。
    /// 仅针对已断开的传输错误，避免对超时或业务/认证错误重复提交非幂等命令。
    pub(crate) fn is_retryable_disconnect(&self) -> bool {
        match self {
            Self::ConnectionClosed(_) => true,
            Self::Io(err) => matches!(
                err.kind(),
                io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::NotConnected
                    | io::ErrorKind::UnexpectedEof
            ),
            _ => false,
        }
    }
}

impl From<io::Error> for IpcError {
    fn from(err: io::Error) -> Self {
        Self::from_io(err)
    }
}
