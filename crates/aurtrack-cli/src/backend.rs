//! 命令执行后端抽象：统一封装进程内无头运行时（`RuntimeSession`）与桌面端认证 IPC 客户端。

use std::fmt;
use std::path::Path;

use aurtrack_command::{CommandRequest, ErrorBody, ErrorResponse, cmd_ids};
use aurtrack_ipc::{IpcClient, IpcError, default_session_file};
use aurtrack_runtime::{RuntimeConfig, RuntimeSession};
use serde_json::{Value, json};

use crate::args::BackendMode;

/// 单次命令分发后的统一输出，屏蔽本地运行时与远端 IPC 的返回差异。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DispatchOutcome {
    pub payload: Value,
    pub ok: bool,
    pub stderr_hint: Option<String>,
}

/// 后端初始化失败时的结构化错误载荷与可选 stderr 提示。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BackendInitError {
    pub payload: Value,
    pub stderr_hint: Option<String>,
}

/// 命令执行后端：按配置选择进程内无头运行时或桌面端回环 IPC。
#[non_exhaustive]
pub enum Backend {
    /// 进程内嵌入式运行时（装箱以缩小枚举栈占用）。
    Local(Box<RuntimeSession>),
    /// 连接桌面端本地会话的认证 IPC 客户端。
    Ipc(IpcClient),
}

impl fmt::Debug for Backend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(_) => formatter
                .debug_tuple("Local")
                .field(&"<RuntimeSession>")
                .finish(),
            Self::Ipc(client) => formatter.debug_tuple("Ipc").field(client).finish(),
        }
    }
}

impl Backend {
    /// 按解析后的后端模式建立本地运行时或 IPC 连接；仅在真正需要执行命令时调用。
    pub fn connect(mode: &BackendMode) -> Result<Self, BackendInitError> {
        match mode {
            BackendMode::Local {
                audio, project_dir, ..
            } => {
                let config = RuntimeConfig::headless().with_audio_output(*audio);
                let session = RuntimeSession::new(config).map_err(|err| {
                    let message = format!("初始化本地运行时失败：{err}");
                    BackendInitError {
                        payload: error_json("runtime_init_failed", &message),
                        stderr_hint: Some(format!("错误：{message}")),
                    }
                })?;
                let mut backend = Self::Local(Box::new(session));
                if let Some(dir) = project_dir {
                    backend.open_initial_project(dir)?;
                }
                Ok(backend)
            },
            BackendMode::Ipc { session_file } => {
                let target_path = session_file.clone().unwrap_or_else(default_session_file);
                let client = IpcClient::connect_file(&target_path)
                    .map_err(|err| ipc_error_to_init_error(&err))?;
                Ok(Self::Ipc(client))
            },
        }
    }

    /// 执行单条统一命令请求并返回结构化 JSON 响应与成败状态。
    pub fn dispatch(&mut self, request: CommandRequest) -> DispatchOutcome {
        match self {
            Self::Local(session) => {
                let payload = session.dispatch_to_json(request);
                let ok = payload.get("ok").and_then(Value::as_bool).unwrap_or(false);
                DispatchOutcome {
                    payload,
                    ok,
                    stderr_hint: None,
                }
            },
            Self::Ipc(client) => match client.execute(&request) {
                Ok(response) => match serde_json::to_value(&response) {
                    Ok(payload) => DispatchOutcome {
                        ok: response.ok,
                        payload,
                        stderr_hint: None,
                    },
                    Err(err) => {
                        let message = format!("序列化 IPC 响应失败：{err}");
                        DispatchOutcome {
                            payload: error_json("internal_error", &message),
                            ok: false,
                            stderr_hint: Some(format!("错误：{message}")),
                        }
                    },
                },
                Err(err) => ipc_error_to_outcome(&err),
            },
        }
    }

    fn open_initial_project(&mut self, dir: &Path) -> Result<(), BackendInitError> {
        let Some(dir_str) = dir.to_str() else {
            let message = format!("工程目录路径不是有效的 UTF-8 文本：{}", dir.display());
            return Err(BackendInitError {
                payload: error_json("invalid_args", &message),
                stderr_hint: Some(format!("错误：{message}")),
            });
        };
        let request = CommandRequest::new(cmd_ids::PROJECT_OPEN, json!({ "dir": dir_str }));
        let outcome = self.dispatch(request);
        if outcome.ok {
            Ok(())
        } else {
            Err(BackendInitError {
                payload: outcome.payload,
                stderr_hint: Some(format!("错误：打开工程目录失败（{}）", dir.display())),
            })
        }
    }
}

/// 构造统一协议失败响应 JSON（`{"ok":false,"error":{"code":...,"message":...}}`）。
pub(crate) fn error_json(code: &str, message: &str) -> Value {
    error_response_to_value(&ErrorResponse::new(ErrorBody::new(code, message)))
}

fn error_response_to_value(response: &ErrorResponse) -> Value {
    // ErrorResponse 仅含 bool 与字符串字段，正常不会序列化失败；
    // 仍提供确定性回退对象，确保生产路径零 unwrap/expect。
    serde_json::to_value(response).unwrap_or_else(|_| {
        json!({
            "ok": false,
            "error": {
                "code": response.error.code,
                "message": response.error.message,
            }
        })
    })
}

fn ipc_error_to_init_error(err: &IpcError) -> BackendInitError {
    let outcome = ipc_error_to_outcome(err);
    BackendInitError {
        payload: outcome.payload,
        stderr_hint: outcome.stderr_hint,
    }
}

fn ipc_error_to_outcome(err: &IpcError) -> DispatchOutcome {
    match err {
        IpcError::SessionNotRunning { path } => {
            let message = format!(
                "未找到运行中的 Aurtrack 桌面端会话（会话文件：{}）。请先启动 Aurtrack 桌面端，或传入 `--local` 在本地无头模式运行。",
                path.display()
            );
            DispatchOutcome {
                payload: error_json(err.code(), &message),
                ok: false,
                stderr_hint: Some(
                    "提示：未检测到运行中的 Aurtrack 桌面端会话；请先启动 Aurtrack 桌面端，或使用 `--local` 在本地模式运行。"
                        .to_owned(),
                ),
            }
        },
        IpcError::RemoteCommand(body) => DispatchOutcome {
            payload: error_response_to_value(&ErrorResponse::new(body.clone())),
            ok: false,
            stderr_hint: None,
        },
        _ => DispatchOutcome {
            payload: error_response_to_value(&ErrorResponse::new(err.to_error_body())),
            ok: false,
            stderr_hint: Some(format!(
                "提示：IPC 通信失败（{err}）；如需不依赖桌面端执行，可添加 `--local` 选项。"
            )),
        },
    }
}
