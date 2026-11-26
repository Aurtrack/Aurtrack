//! 职责：
//! - 提供 Aurtrack v1 仅绑定本机回环（`127.0.0.1:0`）的安全本地会话 IPC 服务与客户端
//! - 通过 256 位 CSPRNG 随机 Bearer 令牌、常量时间比对与 Unix `0o600` 原子会话文件实现本地鉴权
//! - 通过有界行读取（上限 4 MiB）、连接数上限、每连接读写超时与可 `join` 的优雅关闭防范本地 DoS 与资源泄漏
//! - 通过回调闭包解耦命令执行器，供桌面宿主、CLI 与 MCP 复用同一线协议
//!
//! 禁止：
//! - 依赖 `aurtrack-runtime`、音频引擎、插件宿主或前端 UI crate
//! - 绑定非回环地址或允许未认证请求进入命令处理回调
//! - 引入 `unsafe` 代码、无界线程派生或无界行读取

#![forbid(unsafe_code)]

pub mod client;
pub mod error;
pub mod server;
pub mod session_file;
pub mod wire;

mod server_conn;

pub use client::{
    DEFAULT_CONNECT_TIMEOUT, DEFAULT_IO_TIMEOUT as CLIENT_DEFAULT_IO_TIMEOUT, IpcClient,
};
pub use error::IpcError;
pub use server::{
    DEFAULT_IO_TIMEOUT, DEFAULT_MAX_CONNECTIONS, ServerConfig, ServerHandle, start_server,
    start_server_with_config,
};
pub use session_file::{
    PROTOCOL_VERSION, SESSION_DIR_NAME, SESSION_FILE_ENV, SESSION_FILE_NAME, SessionDescriptor,
    TOKEN_BYTES_LEN, default_session_file, generate_bearer_token, read_session_file,
    remove_session_file_if_matches, resolve_session_file, write_session_file,
};
pub use wire::{
    CODE_UNAUTHORIZED, MAX_FRAME_BYTES, WireRequest, WireResponse, constant_time_eq,
    read_bounded_line,
};
