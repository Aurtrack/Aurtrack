//! 命令行参数解析与中文帮助/版本输出，避免引入重型第三方参数解析依赖。

use std::path::PathBuf;

use serde_json::{Map, Value};

/// 命令行解析完成后的顶层执行动作。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum CliAction {
    /// 立即打印中文帮助文档并退出（不连接 IPC、不初始化运行时）。
    Help,
    /// 立即打印版本信息并退出（不连接 IPC、不初始化运行时）。
    Version,
    /// 已通过参数校验的正常执行配置。
    Run(CliConfig),
}

/// 已校验的 CLI 执行配置。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CliConfig {
    pub backend: BackendMode,
    pub input: InputMode,
    pub output: OutputFormat,
    pub defaults: RequestDefaults,
}

/// 命令后端运行模式。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendMode {
    /// 连接运行中的桌面端安全 IPC 会话。
    Ipc { session_file: Option<PathBuf> },
    /// 在当前进程内启动嵌入式无头运行时会话。
    Local {
        audio: bool,
        project_dir: Option<PathBuf>,
        hold: bool,
    },
}

/// 命令输入模式。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum InputMode {
    /// 单条命令模式：`aurtrack [选项] <命令> [JSON参数]` 或 `--args <JSON>`。
    Single { cmd: String, args: Value },
    /// 持续读取标准输入 JSONL 命令流模式（`--stdin`）。
    Stdin,
}

/// 标准输出 JSON 排版模式。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    /// 单行紧凑 JSON（默认，适合脚本管道与 JSONL 交互）。
    Compact,
    /// 缩进美观 JSON（`--pretty`）。
    Pretty,
}

/// 命令请求信封的 CLI 级默认值。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestDefaults {
    pub dry_run: bool,
    pub gesture_id: Option<String>,
}

/// 命令行参数解析错误，携带已识别的输出排版偏好以便统一输出错误信封。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub output: OutputFormat,
}

impl ParseError {
    fn new(message: impl Into<String>, output: OutputFormat) -> Self {
        Self {
            message: message.into(),
            output,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawBackend {
    Ipc,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawInput {
    Single,
    Stdin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioSetting {
    Silent,
    Enabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldSetting {
    ExitImmediately,
    WaitStdin,
}

struct RawArgs {
    backend: RawBackend,
    audio: AudioSetting,
    hold: HoldSetting,
    input: RawInput,
    output: OutputFormat,
    session_file: Option<PathBuf>,
    project_dir: Option<PathBuf>,
    explicit_args: Option<String>,
    defaults: RequestDefaults,
    positionals: Vec<String>,
}

impl RawArgs {
    fn new() -> Self {
        Self {
            backend: RawBackend::Ipc,
            audio: AudioSetting::Silent,
            hold: HoldSetting::ExitImmediately,
            input: RawInput::Single,
            output: OutputFormat::Compact,
            session_file: None,
            project_dir: None,
            explicit_args: None,
            defaults: RequestDefaults {
                dry_run: false,
                gesture_id: None,
            },
            positionals: Vec::new(),
        }
    }
}

/// 解析不含 `argv[0]` 的命令行参数序列；`--help`/`-h` 与 `--version`/`-V` 会立即短路返回。
pub fn parse_args<I, S>(args: I) -> Result<CliAction, ParseError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut raw = RawArgs::new();
    let mut iter = args.into_iter().map(|item| item.as_ref().to_owned());
    let mut options_ended = false;

    while let Some(arg) = iter.next() {
        if options_ended {
            raw.positionals.push(arg);
            continue;
        }
        if let Some(action) = parse_option(&arg, &mut iter, &mut raw)? {
            return Ok(action);
        }
        if arg == "--" {
            options_ended = true;
        }
    }

    finalize_config(raw).map(CliAction::Run)
}

fn parse_option<I>(
    arg: &str,
    iter: &mut I,
    raw: &mut RawArgs,
) -> Result<Option<CliAction>, ParseError>
where
    I: Iterator<Item = String>,
{
    match arg {
        "-h" | "--help" => return Ok(Some(CliAction::Help)),
        "-V" | "--version" => return Ok(Some(CliAction::Version)),
        "--" => return Ok(None),
        "--local" => raw.backend = RawBackend::Local,
        "--audio" => raw.audio = AudioSetting::Enabled,
        "--dry-run" => raw.defaults.dry_run = true,
        "--pretty" => raw.output = OutputFormat::Pretty,
        "--stdin" => raw.input = RawInput::Stdin,
        "--hold" => raw.hold = HoldSetting::WaitStdin,
        "--session" => {
            let value = take_non_empty_value("--session", iter, raw.output)?;
            raw.session_file = Some(PathBuf::from(value));
        },
        "--project" => {
            let value = take_non_empty_value("--project", iter, raw.output)?;
            raw.project_dir = Some(PathBuf::from(value));
        },
        "--gesture" => {
            let value = take_non_empty_value("--gesture", iter, raw.output)?;
            raw.defaults.gesture_id = Some(value);
        },
        "--args" => {
            let value = take_raw_value("--args", iter, raw.output)?;
            set_explicit_args(raw, value)?;
        },
        _ if arg.starts_with('-') && arg != "-" => {
            parse_equals_option(arg, raw)?;
        },
        _ => raw.positionals.push(arg.to_owned()),
    }
    Ok(None)
}

fn parse_equals_option(arg: &str, raw: &mut RawArgs) -> Result<(), ParseError> {
    if let Some((flag, value)) = arg.split_once('=') {
        match flag {
            "--session" => {
                ensure_non_empty("--session", value, raw.output)?;
                raw.session_file = Some(PathBuf::from(value));
                return Ok(());
            },
            "--project" => {
                ensure_non_empty("--project", value, raw.output)?;
                raw.project_dir = Some(PathBuf::from(value));
                return Ok(());
            },
            "--gesture" => {
                ensure_non_empty("--gesture", value, raw.output)?;
                raw.defaults.gesture_id = Some(value.to_owned());
                return Ok(());
            },
            "--args" => return set_explicit_args(raw, value.to_owned()),
            _ => {},
        }
    }
    Err(ParseError::new(
        format!("未知选项：`{arg}`（请运行 `aurtrack --help` 查看可用选项）"),
        raw.output,
    ))
}

fn take_raw_value<I>(flag: &str, iter: &mut I, output: OutputFormat) -> Result<String, ParseError>
where
    I: Iterator<Item = String>,
{
    iter.next()
        .ok_or_else(|| ParseError::new(format!("选项 `{flag}` 缺少参数值"), output))
}

fn take_non_empty_value<I>(
    flag: &str,
    iter: &mut I,
    output: OutputFormat,
) -> Result<String, ParseError>
where
    I: Iterator<Item = String>,
{
    let value = take_raw_value(flag, iter, output)?;
    ensure_non_empty(flag, &value, output)?;
    Ok(value)
}

fn ensure_non_empty(flag: &str, value: &str, output: OutputFormat) -> Result<(), ParseError> {
    if value.trim().is_empty() {
        return Err(ParseError::new(
            format!("选项 `{flag}` 的参数值不能为空白"),
            output,
        ));
    }
    Ok(())
}

fn set_explicit_args(raw: &mut RawArgs, value: String) -> Result<(), ParseError> {
    if raw.explicit_args.is_some() {
        return Err(ParseError::new("不能重复指定 `--args` 选项", raw.output));
    }
    raw.explicit_args = Some(value);
    Ok(())
}

fn finalize_config(raw: RawArgs) -> Result<CliConfig, ParseError> {
    let output = raw.output;
    let backend = match raw.backend {
        RawBackend::Local => {
            if raw.session_file.is_some() {
                return Err(ParseError::new(
                    "`--session` 仅用于连接桌面端 IPC，不能与 `--local` 同时使用",
                    output,
                ));
            }
            BackendMode::Local {
                audio: raw.audio == AudioSetting::Enabled,
                project_dir: raw.project_dir,
                hold: raw.hold == HoldSetting::WaitStdin,
            }
        },
        RawBackend::Ipc => {
            if raw.audio == AudioSetting::Enabled {
                return Err(ParseError::new(
                    "`--audio` 仅支持与 `--local` 本地模式配合使用",
                    output,
                ));
            }
            if raw.project_dir.is_some() {
                return Err(ParseError::new(
                    "`--project` 仅支持与 `--local` 本地模式配合使用（桌面端模式请直接执行 `project.open` 命令）",
                    output,
                ));
            }
            if raw.hold == HoldSetting::WaitStdin {
                return Err(ParseError::new(
                    "`--hold` 仅支持与 `--local` 本地模式配合使用",
                    output,
                ));
            }
            BackendMode::Ipc {
                session_file: raw.session_file,
            }
        },
    };

    let input = build_input_mode(raw.input, raw.positionals, raw.explicit_args, output)?;
    Ok(CliConfig {
        backend,
        input,
        output,
        defaults: raw.defaults,
    })
}

fn build_input_mode(
    mode: RawInput,
    mut positionals: Vec<String>,
    explicit_args: Option<String>,
    output: OutputFormat,
) -> Result<InputMode, ParseError> {
    if mode == RawInput::Stdin {
        if !positionals.is_empty() || explicit_args.is_some() {
            return Err(ParseError::new(
                "`--stdin` 模式下不能同时指定命令名、位置参数或 `--args`",
                output,
            ));
        }
        return Ok(InputMode::Stdin);
    }

    if positionals.is_empty() {
        let msg = if explicit_args.is_some() {
            "已指定 `--args`，但缺少必填的命令名 `<cmd>`"
        } else {
            "缺少命令名 `<cmd>` 或 `--stdin` 标志（请运行 `aurtrack --help` 查看用法）"
        };
        return Err(ParseError::new(msg, output));
    }

    if positionals.len() > 2 {
        return Err(ParseError::new(
            format!(
                "多余的位置参数：`{}`（仅支持 `<cmd> [json_args]`）",
                positionals[2]
            ),
            output,
        ));
    }

    if positionals.len() == 2 && explicit_args.is_some() {
        return Err(ParseError::new(
            "不能同时指定 `--args` 与位置参数 `[json_args]`",
            output,
        ));
    }

    let positional_args = if positionals.len() == 2 {
        positionals.pop()
    } else {
        None
    };
    let cmd = positionals.remove(0);
    if cmd.trim().is_empty() {
        return Err(ParseError::new("命令名 `<cmd>` 不能为空白", output));
    }

    let raw_json = explicit_args.or(positional_args);
    let args = match raw_json {
        Some(text) => parse_args_object(&text, output)?,
        None => Value::Object(Map::new()),
    };
    Ok(InputMode::Single { cmd, args })
}

fn parse_args_object(raw: &str, output: OutputFormat) -> Result<Value, ParseError> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|err| ParseError::new(format!("命令参数 JSON 解析失败：{err}"), output))?;
    match value {
        Value::Object(_) => Ok(value),
        Value::Null => Ok(Value::Object(Map::new())),
        _ => Err(ParseError::new(
            "命令参数 JSON 必须是 JSON 对象（例如 `{}`）",
            output,
        )),
    }
}

/// 返回标准版本输出行。
pub fn format_version() -> String {
    format!("aurtrack {}\n", env!("CARGO_PKG_VERSION"))
}

/// 返回面向人类与 AI Agent 的简体中文使用说明。
pub fn format_help() -> String {
    format!(
        "\
aurtrack {version} — Aurtrack 命令行接口（面向人类、脚本与 AI Agent）

用法：
  aurtrack [选项] <命令> [JSON参数]
  aurtrack [选项] --stdin

选项：
  -h, --help             显示此帮助信息并立即退出（不连接 IPC，不初始化运行时）
  -V, --version          显示版本号并立即退出
      --local            使用进程内嵌入式无头运行时，不连接桌面端 IPC
      --audio            配合 --local 启用真实音频输出（默认静音离线模式）
      --project <目录>    配合 --local 在执行命令前先打开指定工程文件夹
      --hold             配合 --local 在命令完成后等待标准输入回车或 EOF 再退出
      --session <路径>    指定桌面端 IPC 的 session.json 路径（默认自动发现）
      --args <JSON>      以显式选项传入命令参数 JSON 对象（替代位置参数）
      --dry-run          开启预演校验模式（不修改工程，不递增修订号）
      --gesture <ID>     指定连续交互手势 ID，用于合并撤销记录
      --pretty           以缩进格式输出 JSON（默认单行紧凑 JSON，便于管道处理）
      --stdin            从标准输入读取 JSONL 命令流并在同一会话内持久执行

命令发现与示例：
  aurtrack system.describe
      向运行中的 Aurtrack 桌面端查询可用命令目录
  aurtrack --local system.describe
      在本地无头模式查看完整命令目录（无需启动桌面端）
  aurtrack --local system.describe '{{\"id\":\"track.create\",\"include_schema\":true}}'
      查看单条命令的详细参数 JSON Schema
  aurtrack --local --stdin < commands.jsonl
      在同一持久化本地会话中按行批量执行 JSONL 命令

退出码：
  0  全部命令执行成功（\"ok\": true）
  1  命令执行失败、连接失败或命令行参数错误
",
        version = env!("CARGO_PKG_VERSION")
    )
}
