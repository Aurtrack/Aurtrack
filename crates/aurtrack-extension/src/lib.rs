//! 职责：
//! - 定义 Aurtrack v1 扩展清单协议（`ExtensionManifest`、`ExtensionPermission`、`ExtensionAction` 等）与脱敏摘要模型
//! - 提供扩展清单静态校验、进程路径穿越阻断（`resolve_safe_program`）与最小权限命令白名单治理（`check_command_allowed`）
//! - 提供强类型参数补齐校验与声明式宏模板递归替换引擎（`resolve_params`、`render_macro_commands`）
//! - 提供三大内置音乐工作流扩展（母带处理链、混音总线模板、和弦进行生成器）、多层级目录发现与超时受限子进程沙箱规划器
//!
//! 禁止：
//! - 直接持有或绕过统一命令层修改工程文档、音频引擎状态或实时音频线程
//! - 允许扩展递归调用 `extension.*`、访问未授权命令或通过路径穿越逃逸扩展根目录
//! - 引入任何 `unsafe` 代码或新增外部第三方依赖

#![forbid(unsafe_code)]

pub mod builtins;
pub mod error;
pub mod manifest;
pub mod runner;
pub mod security;
pub mod template;

mod builtins_chords;
mod process;

#[cfg(test)]
mod tests;

pub use builtins::{
    ACTION_APPLY_MASTERING_CHAIN, ACTION_CREATE_MIX_TEMPLATE, ACTION_GENERATE_CHORDS,
    EXT_CHORD_PROGRESSION, EXT_MASTERING_CHAIN, EXT_MIX_TEMPLATE, builtin_extensions,
};
pub use error::ExtensionError;
pub use manifest::{
    DiscoveredExtension, ExtensionAction, ExtensionActionKind, ExtensionActionSummary,
    ExtensionManifest, ExtensionParamKind, ExtensionParamSpec, ExtensionPermission,
    ExtensionSource, ExtensionSummary, MacroCommandTemplate,
};
pub use runner::{
    ExtensionContext, ExtensionPlan, MAX_PROCESS_OUTPUT_BYTES, discover_extensions,
    plan_extension_action, user_extensions_dir,
};
pub use security::{check_command_allowed, resolve_safe_program, validate_manifest};
pub use template::{render_macro_commands, resolve_params};
