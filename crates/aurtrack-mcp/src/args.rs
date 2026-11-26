use std::ffi::OsString;
use std::path::PathBuf;

use crate::error::McpError;
use crate::protocol::{SERVER_NAME, SERVER_VERSION};

/// MCP 服务运行配置，由命令行参数解析得到。
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServeOptions {
    /// 是否以进程内无头 `RuntimeSession` 直接执行命令，而非连接桌面端 IPC 会话。
    pub local: bool,
    /// 仅在 `--local` 模式下有效：是否启用实时音频输出设备。
    pub audio: bool,
    /// 仅在 `--local` 模式下有效：启动时预加载的工程目录路径。
    pub project: Option<PathBuf>,
    /// 仅在 IPC 模式下有效：显式指定会话描述文件路径，缺省时按默认规则解析。
    pub session: Option<PathBuf>,
}

/// 命令行解析后的顶层执行动作，确保 `--help` 与 `--version` 在接触 stdio 或 IPC 前即刻返回。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Help,
    Version,
    Serve(ServeOptions),
}

/// 生成简洁的中文命令行帮助文本。
pub fn format_help() -> String {
    format!(
        "\
{SERVER_NAME} {SERVER_VERSION} — Aurtrack v1 MCP（Model Context Protocol）JSON-RPC 2.0 服务端

用法：
  {SERVER_NAME} [选项]

选项：
  -h, --help             显示本帮助信息并立即退出
  -V, --version          显示版本号并立即退出
      --local            以进程内无头 RuntimeSession 模式运行（不连接桌面端）
      --audio            启用本地实时音频输出（仅与 --local 联用）
      --project <dir>    启动时加载指定工程文件夹（仅与 --local 联用）
      --session <path>   指定桌面端 IPC 会话文件路径（缺省时读取默认会话路径）

说明：
  - 默认以懒连接 IPC 模式运行：initialize 与 tools/list 始终成功，首次 tools/call 时再连接桌面端。
  - stdout 仅用于输出 JSON-RPC 2.0 单行帧，所有诊断信息仅写入 stderr。"
    )
}

/// 生成单行版本文本。
pub fn format_version() -> String {
    format!("{SERVER_NAME} {SERVER_VERSION}")
}

/// 解析命令行参数（不含 argv[0]），优先响应 `--help`/`--version` 并校验参数互斥约束。
pub fn parse_cli_args<I, S>(args: I) -> Result<CliAction, McpError>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut iter = args.into_iter().map(Into::into);
    let mut options = ServeOptions::default();

    while let Some(raw_arg) = iter.next() {
        let Some(flag) = raw_arg.to_str() else {
            return Err(McpError::InvalidArgs(
                "命令行参数包含无效的 UTF-8 字符".to_owned(),
            ));
        };

        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--local" => options.local = true,
            "--audio" => options.audio = true,
            "--project" => {
                options.project = Some(take_path_value("--project", iter.next())?);
            },
            "--session" => {
                options.session = Some(take_path_value("--session", iter.next())?);
            },
            other => {
                if let Some(value) = other.strip_prefix("--project=") {
                    options.project = Some(parse_inline_path("--project", value)?);
                } else if let Some(value) = other.strip_prefix("--session=") {
                    options.session = Some(parse_inline_path("--session", value)?);
                } else {
                    return Err(McpError::InvalidArgs(format!(
                        "不支持的参数 `{other}`，请使用 --help 查看可用选项"
                    )));
                }
            },
        }
    }

    validate_options(&options)?;
    Ok(CliAction::Serve(options))
}

fn take_path_value(flag: &str, value: Option<OsString>) -> Result<PathBuf, McpError> {
    let Some(raw) = value else {
        return Err(McpError::InvalidArgs(format!("选项 `{flag}` 缺少路径参数")));
    };
    if raw.is_empty() {
        return Err(McpError::InvalidArgs(format!(
            "选项 `{flag}` 的路径参数不能为空"
        )));
    }
    Ok(PathBuf::from(raw))
}

fn parse_inline_path(flag: &str, value: &str) -> Result<PathBuf, McpError> {
    if value.is_empty() {
        return Err(McpError::InvalidArgs(format!(
            "选项 `{flag}` 的路径参数不能为空"
        )));
    }
    Ok(PathBuf::from(value))
}

fn validate_options(options: &ServeOptions) -> Result<(), McpError> {
    if options.audio && !options.local {
        return Err(McpError::InvalidArgs(
            "选项 `--audio` 仅能在 `--local` 本地运行时模式下使用".to_owned(),
        ));
    }
    if options.project.is_some() && !options.local {
        return Err(McpError::InvalidArgs(
            "选项 `--project` 仅能在 `--local` 本地运行时模式下使用".to_owned(),
        ));
    }
    if options.local && options.session.is_some() {
        return Err(McpError::InvalidArgs(
            "选项 `--local` 与 `--session` 互斥，请择一指定运行模式".to_owned(),
        ));
    }
    Ok(())
}
