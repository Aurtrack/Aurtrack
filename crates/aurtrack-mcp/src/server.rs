use std::ffi::OsString;
use std::io::{self, BufRead, BufWriter, Write};
use std::process::ExitCode;

use aurtrack_ipc::{IpcError, MAX_FRAME_BYTES, read_bounded_line};
use serde_json::{Map, Value, json};

use crate::args::{CliAction, format_help, format_version, parse_cli_args};
use crate::backend::McpBackend;
use crate::error::McpError;
use crate::protocol::{
    IncomingRequest, JSONRPC_INTERNAL_ERROR, JSONRPC_INVALID_REQUEST, JSONRPC_METHOD_NOT_FOUND,
    JSONRPC_PARSE_ERROR, JSONRPC_VERSION, JsonRpcResponse, initialize_result, parse_incoming_line,
    parse_tool_call, tool_call_result, tools_list_result,
};

/// 标准输入单行 JSON-RPC 报文字节上限（与本地 IPC 共用 4 MiB 上限，防止无换行输入耗尽内存）。
pub const MAX_STDIO_LINE_BYTES: usize = MAX_FRAME_BYTES;

/// Aurtrack MCP JSON-RPC 2.0 服务端，负责有界帧读写与协议方法派发。
#[derive(Debug)]
pub struct McpServer {
    backend: McpBackend,
    max_line_bytes: usize,
}

impl McpServer {
    /// 使用给定执行后端与默认 4 MiB 单行上限创建 MCP 服务端。
    pub fn new(backend: McpBackend) -> Self {
        Self {
            backend,
            max_line_bytes: MAX_STDIO_LINE_BYTES,
        }
    }

    /// 覆盖允许读取的单行最大字节数（最小钳制为 `1`，便于单测验证超长报文保护）。
    #[must_use]
    pub fn with_max_line_bytes(mut self, max_line_bytes: usize) -> Self {
        self.max_line_bytes = max_line_bytes.max(1);
        self
    }

    /// 返回当前生效的单行最大字节上限。
    pub const fn max_line_bytes(&self) -> usize {
        self.max_line_bytes
    }

    /// 处理单行 JSON-RPC 2.0 文本；空白行或通知返回 `None`（不向 stdout 写入响应）。
    pub fn handle_line(&mut self, line: &str) -> Option<JsonRpcResponse> {
        if line.trim().is_empty() {
            return None;
        }
        match parse_incoming_line(line) {
            Ok(request) => self.dispatch_request(request),
            Err(error_response) => Some(error_response),
        }
    }

    /// 持续从 `reader` 有界读取换行分隔的 JSON-RPC 帧，将响应逐行写入 `writer`，诊断信息仅写入 `stderr`。
    pub fn serve<R, W, E>(
        &mut self,
        reader: &mut R,
        writer: &mut W,
        stderr: &mut E,
    ) -> Result<(), McpError>
    where
        R: BufRead,
        W: Write,
        E: Write,
    {
        loop {
            let line = match read_bounded_line(reader, self.max_line_bytes) {
                Ok(Some(line)) => line,
                Ok(None) => return Ok(()),
                Err(IpcError::FrameTooLarge { max_bytes }) => {
                    let err_resp = JsonRpcResponse::error(
                        Value::Null,
                        JSONRPC_INVALID_REQUEST,
                        format!("单行 JSON-RPC 请求超出最大长度限制（上限 {max_bytes} 字节）"),
                    );
                    let _ = write_json_line(writer, &err_resp);
                    let _ = writeln!(
                        stderr,
                        "aurtrack-mcp 错误：收到超长输入行（上限 {max_bytes} 字节），已终止会话"
                    );
                    return Err(McpError::FrameTooLarge { max_bytes });
                },
                Err(IpcError::Protocol(detail)) => {
                    // 非法 UTF-8 行已被 read_bounded_line 完整消费，返回解析错误后继续服务后续报文。
                    let err_resp = JsonRpcResponse::error(
                        Value::Null,
                        JSONRPC_PARSE_ERROR,
                        format!("输入行不是合法的 UTF-8 文本：{detail}"),
                    );
                    write_json_line(writer, &err_resp)?;
                    continue;
                },
                Err(IpcError::Io(io_err)) => return Err(McpError::Io(io_err)),
                Err(other) => {
                    let _ = writeln!(stderr, "aurtrack-mcp 读取输入流失败：{other}");
                    return Err(McpError::Io(io::Error::other(other.to_string())));
                },
            };

            if let Some(response) = self.handle_line(&line) {
                write_json_line(writer, &response)?;
            }
        }
    }

    fn dispatch_request(&mut self, request: IncomingRequest) -> Option<JsonRpcResponse> {
        let id = request.id?;
        if request.method == "notifications/initialized" {
            return None;
        }

        let response = match request.method.as_str() {
            "initialize" => JsonRpcResponse::ok(id, initialize_result()),
            "ping" => JsonRpcResponse::ok(id, Value::Object(Map::new())),
            "tools/list" => JsonRpcResponse::ok(id, tools_list_result()),
            "tools/call" => match parse_tool_call(request.params) {
                Ok(cmd_request) => {
                    let envelope = self.backend.dispatch(cmd_request);
                    JsonRpcResponse::ok(id, tool_call_result(&envelope))
                },
                Err((code, message)) => JsonRpcResponse::error(id, code, message),
            },
            other => JsonRpcResponse::error(
                id,
                JSONRPC_METHOD_NOT_FOUND,
                format!("不支持的 MCP 方法：{other}"),
            ),
        };
        Some(response)
    }
}

/// 在当前进程的标准输入/输出上启动 MCP JSON-RPC 2.0 伺服循环（诊断信息仅输出至 stderr）。
pub fn serve_stdio(backend: McpBackend) -> Result<(), McpError> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let stderr = io::stderr();

    let mut reader = stdin.lock();
    let mut writer = BufWriter::new(stdout.lock());
    let mut err_writer = stderr.lock();

    McpServer::new(backend).serve(&mut reader, &mut writer, &mut err_writer)
}

/// 二进制主入口：解析命令行参数并启动 MCP 服务，返回标准退出码。
pub fn run_cli() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let stderr = io::stderr();

    let mut reader = stdin.lock();
    let mut writer = BufWriter::new(stdout.lock());
    let mut err_writer = stderr.lock();

    run_cli_with_io(
        std::env::args_os().skip(1),
        &mut reader,
        &mut writer,
        &mut err_writer,
    )
}

/// 可注入 IO 与参数列表的 CLI 执行入口，确保 `--help`/`--version` 在接触 stdio 或 IPC 前立即返回 0。
pub fn run_cli_with_io<I, S, R, W, E>(
    args: I,
    reader: &mut R,
    stdout: &mut W,
    stderr: &mut E,
) -> ExitCode
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
    R: BufRead,
    W: Write,
    E: Write,
{
    match parse_cli_args(args) {
        Ok(CliAction::Help) => write_text_and_exit(stdout, stderr, &format_help()),
        Ok(CliAction::Version) => write_text_and_exit(stdout, stderr, &format_version()),
        Ok(CliAction::Serve(options)) => {
            let backend = match McpBackend::from_options(&options) {
                Ok(backend) => backend,
                Err(err) => {
                    let _ = writeln!(stderr, "aurtrack-mcp 启动失败：{err}");
                    return ExitCode::FAILURE;
                },
            };

            match McpServer::new(backend).serve(reader, stdout, stderr) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    let _ = writeln!(stderr, "aurtrack-mcp 运行中止：{err}");
                    ExitCode::FAILURE
                },
            }
        },
        Err(err) => {
            let _ = writeln!(stderr, "aurtrack-mcp 错误：{err}");
            ExitCode::from(2)
        },
    }
}

fn write_text_and_exit<W: Write, E: Write>(stdout: &mut W, stderr: &mut E, text: &str) -> ExitCode {
    if let Err(err) = writeln!(stdout, "{text}").and_then(|()| stdout.flush()) {
        let _ = writeln!(stderr, "aurtrack-mcp 输出失败：{err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn write_json_line<W: Write>(writer: &mut W, response: &JsonRpcResponse) -> Result<(), McpError> {
    let encoded = serde_json::to_string(response).unwrap_or_else(|err| {
        json!({
            "jsonrpc": JSONRPC_VERSION,
            "id": Value::Null,
            "error": {
                "code": JSONRPC_INTERNAL_ERROR,
                "message": format!("序列化 JSON-RPC 响应失败：{err}"),
            },
        })
        .to_string()
    });
    writer.write_all(encoded.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}
