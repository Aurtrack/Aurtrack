//! 职责：
//! - 实现 Aurtrack v1 的 MCP（Model Context Protocol，协议版本 `2024-11-05`）JSON-RPC 2.0 服务端
//! - 直接从 `aurtrack-command` 静态注册表动态派生 `tools/list` 工具目录与精确双向 `tools/call` 映射
//! - 默认提供面向桌面端 IPC 的懒连接后端（保证 `initialize` 与 `tools/list` 离线可用），并支持 `--local` 嵌入式无头运行时模式
//! - 通过有界单行读取（4 MiB 上限）与严格的 stdout/stderr 分离保障标准流传输安全
//!
//! 禁止：
//! - 手写命令列表或脱离 `schemars` 的参数 JSON Schema，或以字符串替换猜测 MCP 工具名映射
//! - 向 `stdout` 写入任何非 JSON-RPC 2.0 帧的日志或诊断输出
//! - 引入 `unsafe` 代码或在生产路径使用 `unwrap()` / `expect()`

#![forbid(unsafe_code)]

pub mod args;
pub mod backend;
pub mod error;
pub mod protocol;
pub mod server;

#[cfg(test)]
mod tests;

pub use args::{CliAction, ServeOptions, format_help, format_version, parse_cli_args};
pub use backend::{LazyIpcBackend, McpBackend};
pub use error::McpError;
pub use protocol::{
    JSONRPC_INTERNAL_ERROR, JSONRPC_INVALID_PARAMS, JSONRPC_INVALID_REQUEST,
    JSONRPC_METHOD_NOT_FOUND, JSONRPC_PARSE_ERROR, JSONRPC_VERSION, JsonRpcError, JsonRpcResponse,
    MCP_PROTOCOL_VERSION, SERVER_NAME, SERVER_VERSION,
};
pub use server::{MAX_STDIO_LINE_BYTES, McpServer, run_cli, run_cli_with_io, serve_stdio};
