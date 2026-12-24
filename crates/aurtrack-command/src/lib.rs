//! 职责：
//! - 定义 Aurtrack v1 统一命令协议信封（`CommandRequest`、`CommandResponse`、`ErrorResponse`）与稳定错误码
//! - 维护单套高正交静态命令注册表、基于 `schemars` 的参数 JSON Schema 生成与精确 MCP 工具名双向查表
//! - 提供纯文档命令会话 `DocumentSession`，实现有界撤销/重做栈、`gesture_id` 合并、`dry_run` 预演与原子事务批处理
//! - 提供省 token 的工程摘要（`project.summary`）与分页路径寻址查询（`project.query`）
//!
//! 禁止：
//! - 依赖音频引擎、实时音频 IO、插件宿主实现或前端 UI crate
//! - 手写脱离 Rust 参数结构体的 JSON Schema，或用字符串替换猜测 MCP 工具名映射
//! - 引入 `unsafe` 代码

#![forbid(unsafe_code)]

pub mod args;
pub mod error;
pub mod protocol;
pub mod registry;
pub mod session;

mod handlers;
mod registry_catalog;
mod registry_catalog_automation;
mod registry_catalog_group;
mod registry_catalog_runtime;
mod session_history;

pub use args::{
    BusSendSetArgs, ClipConsolidateArgs, ClipDuplicateArgs, ClipSliceTransientsArgs,
    DeviceSetSidechainArgs, ExtensionListArgs, ExtensionRunArgs, MidiCcAddArgs, MidiCcDeleteArgs,
    MidiCcUpdateArgs, ProjectCreateFromTemplateArgs, ProjectTemplatesArgs, RenderStemsArgs,
    TempoCreateArgs, TempoDeleteArgs, TempoUpdateArgs, TimeSigSetArgs, TrackDuplicateArgs,
    TrackReorderArgs,
};
pub use error::{CommandError, ErrorBody};
pub use protocol::{
    CommandRequest, CommandResponse, CommandRoute, CommandSpec, ErrorResponse, UndoPolicy,
};
pub use registry::{cmd_ids, find_by_mcp_name, find_command, registry};
pub use session::DocumentSession;
pub use session_history::{DEFAULT_MAX_HISTORY, HistoryStatus};
