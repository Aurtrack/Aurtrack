use schemars::JsonSchema;
use schemars::schema::RootSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CommandError, ErrorBody};

/// 统一命令请求信封，跨 CLI、桌面端 IPC 与 MCP 工具调用保持同一语义契约。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommandRequest {
    pub cmd: String,
    #[serde(default)]
    pub args: Value,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture_id: Option<String>,
}

impl CommandRequest {
    /// 构造默认立即提交的命令请求。
    pub fn new(cmd: impl Into<String>, args: Value) -> Self {
        Self {
            cmd: cmd.into(),
            args,
            dry_run: false,
            gesture_id: None,
        }
    }

    /// 构造无参数命令请求（参数默认为空 JSON 对象）。
    pub fn empty(cmd: impl Into<String>) -> Self {
        Self::new(cmd, Value::Object(serde_json::Map::new()))
    }

    /// 开启或关闭预演校验模式（`dry_run = true` 不改动真实工程、不递增修订号）。
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    /// 绑定连续交互手势标识，支持参数拖拽等命令合并为单条撤销记录。
    #[must_use]
    pub fn with_gesture_id(mut self, gesture_id: impl Into<String>) -> Self {
        self.gesture_id = Some(gesture_id.into());
        self
    }
}

/// 统一命令成功响应信封。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CommandResponse {
    pub ok: bool,
    pub data: Value,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_token: Option<String>,
    pub revision: u64,
    pub dry_run: bool,
}

impl CommandResponse {
    /// 构造成功响应。
    pub fn ok(data: Value, revision: u64, dry_run: bool) -> Self {
        Self {
            ok: true,
            data,
            warnings: Vec::new(),
            undo_token: None,
            revision,
            dry_run,
        }
    }

    /// 附加非致命警告信息列表。
    #[must_use]
    pub fn with_warnings(mut self, warnings: Vec<String>) -> Self {
        self.warnings = warnings;
        self
    }

    /// 附加本次变更对应的撤销令牌。
    #[must_use]
    pub fn with_undo_token(mut self, undo_token: Option<String>) -> Self {
        self.undo_token = undo_token;
        self
    }
}

/// 统一命令失败响应信封。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorResponse {
    pub ok: bool,
    pub error: ErrorBody,
}

impl ErrorResponse {
    /// 根据错误体构造失败响应。
    pub fn new(error: ErrorBody) -> Self {
        Self { ok: false, error }
    }

    /// 将 `CommandError` 直接封装为失败响应信封。
    pub fn from_error(err: &CommandError) -> Self {
        Self::new(err.to_error_body())
    }
}

/// 命令的撤销历史策略。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UndoPolicy {
    /// 只读查询、持久化或会话重置类命令，不写入撤销栈。
    None,
    /// 每次提交产生一条独立工程快照撤销记录。
    Snapshot,
    /// 连续相同 `gesture_id` 的请求复用同一撤销基线，松手后一次撤销即可还原。
    CoalesceByGesture,
}

/// 命令执行路由：严格区分纯文档会话命令与需要音频引擎/宿主协作的运行时命令。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommandRoute {
    /// 由 `DocumentSession` 在纯文档层直接执行。
    Document,
    /// 由 `aurtrack-runtime` 拦截执行（参数 Schema 仍归统一注册表管理）。
    Runtime,
}

/// 静态命令元数据规范：命令 ID、精确 MCP 工具名、摘要、路由、撤销策略与 Schema 生成器。
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub id: &'static str,
    pub mcp_name: &'static str,
    pub summary: &'static str,
    pub route: CommandRoute,
    pub undo: UndoPolicy,
    pub schema: fn() -> RootSchema,
}

impl CommandSpec {
    /// 生成该命令参数结构体的完整 JSON Schema（由 `schemars` 自动派生）。
    pub fn args_schema(&self) -> RootSchema {
        (self.schema)()
    }
}
