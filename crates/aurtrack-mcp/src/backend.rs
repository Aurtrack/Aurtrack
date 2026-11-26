use std::fmt;
use std::path::{Path, PathBuf};

use aurtrack_command::{CommandRequest, CommandResponse, ErrorBody, ErrorResponse, cmd_ids};
use aurtrack_ipc::{IpcClient, IpcError};
use aurtrack_runtime::{RuntimeConfig, RuntimeSession};
use serde_json::{Value, json};

use crate::args::ServeOptions;
use crate::error::McpError;

/// MCP 后端命令执行目标：支持进程内无头运行时、桌面端懒连接 IPC 会话与测试注入回调。
#[non_exhaustive]
pub enum McpBackend {
    /// 进程内嵌入式无头运行时（`Box` 包装以平衡枚举体积）。
    Local(Box<RuntimeSession>),
    /// 指向运行中桌面端会话的懒连接 IPC 客户端（`Box` 包装以平衡枚举体积）。
    Ipc(Box<LazyIpcBackend>),
    /// 自定义命令分发闭包，便于无外部依赖的协议单测。
    Custom(Box<dyn FnMut(CommandRequest) -> Value + Send>),
}

/// 懒连接本地 IPC 后端：延迟到首次 `tools/call` 才读取会话文件并建连，并在链路异常后自动复位以便后续重连。
#[derive(Debug)]
pub struct LazyIpcBackend {
    session_file: Option<PathBuf>,
    client: Option<IpcClient>,
}

impl LazyIpcBackend {
    fn new(session_file: Option<PathBuf>) -> Self {
        Self {
            session_file,
            client: None,
        }
    }

    /// 返回显式配置的会话文件路径（若为空则按默认策略解析）。
    pub fn session_file(&self) -> Option<&Path> {
        self.session_file.as_deref()
    }

    fn dispatch(&mut self, request: &CommandRequest) -> Value {
        if self.client.is_none() {
            let path = self
                .session_file
                .clone()
                .unwrap_or_else(aurtrack_ipc::default_session_file);
            match IpcClient::connect_file(&path) {
                Ok(client) => self.client = Some(client),
                Err(err) => return ipc_error_to_envelope(&err),
            }
        }

        let Some(client) = self.client.as_mut() else {
            return internal_error_envelope("IPC 客户端连接状态异常");
        };

        match client.execute(request) {
            Ok(response) => command_response_to_envelope(&response),
            Err(IpcError::RemoteCommand(body)) => error_body_to_envelope(&body),
            Err(err) => {
                // 传输、认证或会话失效后清空旧连接，确保桌面端重启后下一次调用可重新读取会话文件建连。
                self.client = None;
                ipc_error_to_envelope(&err)
            },
        }
    }
}

impl McpBackend {
    /// 按 CLI 运行选项构造对应后端（IPC 模式不执行任何前置连接）。
    pub fn from_options(options: &ServeOptions) -> Result<Self, McpError> {
        if options.local {
            Self::local(options.audio, options.project.as_deref())
        } else if let Some(path) = &options.session {
            Ok(Self::ipc_with_session_file(path.clone()))
        } else {
            Ok(Self::ipc_default())
        }
    }

    /// 启动嵌入式无头 `RuntimeSession`，并按需通过统一命令 `project.open` 预加载工程目录。
    pub fn local(audio: bool, project: Option<&Path>) -> Result<Self, McpError> {
        let config = RuntimeConfig::headless().with_audio_output(audio);
        let mut session =
            RuntimeSession::new(config).map_err(|err| McpError::RuntimeInit(err.to_string()))?;

        if let Some(dir) = project {
            open_startup_project(&mut session, dir)?;
        }

        Ok(Self::from_runtime(session))
    }

    /// 包装已创建的 `RuntimeSession` 作为本地执行后端。
    pub fn from_runtime(session: RuntimeSession) -> Self {
        Self::Local(Box::new(session))
    }

    /// 创建默认路径懒连接 IPC 后端（优先 `AURTRACK_SESSION_FILE`，否则默认缓存目录）。
    pub fn ipc_default() -> Self {
        Self::Ipc(Box::new(LazyIpcBackend::new(None)))
    }

    /// 创建指向指定会话文件的懒连接 IPC 后端。
    pub fn ipc_with_session_file(path: impl Into<PathBuf>) -> Self {
        Self::Ipc(Box::new(LazyIpcBackend::new(Some(path.into()))))
    }

    /// 创建自定义分发后端，便于隔离测试 MCP 协议行为。
    pub fn custom<F>(handler: F) -> Self
    where
        F: FnMut(CommandRequest) -> Value + Send + 'static,
    {
        Self::Custom(Box::new(handler))
    }

    /// 将统一命令请求派发至后端，始终返回包含布尔字段 `ok` 的协议 JSON 信封，绝不崩溃服务端。
    pub fn dispatch(&mut self, request: CommandRequest) -> Value {
        match self {
            Self::Local(session) => session.dispatch_to_json(request),
            Self::Ipc(ipc) => ipc.dispatch(&request),
            Self::Custom(handler) => handler(request),
        }
    }
}

impl fmt::Debug for McpBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(_) => formatter.write_str("McpBackend::Local(<RuntimeSession>)"),
            Self::Ipc(ipc) => formatter.debug_tuple("McpBackend::Ipc").field(ipc).finish(),
            Self::Custom(_) => formatter.write_str("McpBackend::Custom(<closure>)"),
        }
    }
}

fn open_startup_project(session: &mut RuntimeSession, dir: &Path) -> Result<(), McpError> {
    let Some(dir_str) = dir.to_str() else {
        return Err(McpError::ProjectOpen {
            path: dir.to_path_buf(),
            reason: "工程目录路径不是有效的 UTF-8 文本".to_owned(),
        });
    };

    let request = CommandRequest::new(cmd_ids::PROJECT_OPEN, json!({ "dir": dir_str }));
    let response = session.dispatch_to_json(request);
    if response.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }

    let reason = response
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("未知错误")
        .to_owned();
    Err(McpError::ProjectOpen {
        path: dir.to_path_buf(),
        reason,
    })
}

fn command_response_to_envelope(response: &CommandResponse) -> Value {
    serde_json::to_value(response).unwrap_or_else(|err| {
        internal_error_envelope(&format!("序列化远端命令成功响应失败：{err}"))
    })
}

fn ipc_error_to_envelope(err: &IpcError) -> Value {
    error_body_to_envelope(&err.to_error_body())
}

fn error_body_to_envelope(body: &ErrorBody) -> Value {
    let envelope = ErrorResponse::new(body.clone());
    serde_json::to_value(envelope).unwrap_or_else(|_| {
        json!({
            "ok": false,
            "error": {
                "code": body.code,
                "message": body.message,
            },
        })
    })
}

fn internal_error_envelope(message: &str) -> Value {
    json!({
        "ok": false,
        "error": {
            "code": "internal_error",
            "message": message,
        },
    })
}
