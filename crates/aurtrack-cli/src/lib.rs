//! 职责：
//! - 提供 Aurtrack v1 统一命令行接口库入口（`run_cli` / `run_cli_os`），供 `aurtrack` 二进制与进程内单测复用
//! - 解析 CLI 选项（`--help`、`--version`、`--local`、`--audio`、`--session`、`--project`、`--dry-run`、`--gesture`、`--args`、`--pretty`、`--stdin`、`--hold`）
//! - 统一调度进程内 `aurtrack-runtime` 无头运行时与桌面端 `aurtrack-ipc` 安全会话，输出结构化 JSON / JSONL 信封
//!
//! 禁止：
//! - 在 `--help` 或 `--version` 分支触发任何 IPC 连接或音频运行时初始化
//! - 在 `--stdin` 模式下因单行畸形 JSON 中断或崩溃整个会话
//! - 引入 `unsafe` 代码或在生产路径使用 `unwrap()` / `expect()`

#![forbid(unsafe_code)]

pub mod args;
pub mod backend;
pub mod runner;

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::io::{BufRead, Write};

pub use args::{
    BackendMode, CliAction, CliConfig, InputMode, OutputFormat, ParseError, RequestDefaults,
    format_help, format_version, parse_args,
};
pub use backend::{Backend, BackendInitError, DispatchOutcome};

/// 所有命令执行成功时的进程退出码。
pub const EXIT_OK: i32 = 0;

/// 命令执行失败、后端连接失败或命令行参数错误时的进程退出码。
pub const EXIT_ERROR: i32 = 1;

/// 执行 Aurtrack CLI 主流程；`args` 为不含程序名（`argv[0]`）的参数序列。
pub fn run_cli<I, S, R, W1, W2>(args: I, stdin: &mut R, stdout: &mut W1, stderr: &mut W2) -> i32
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
    R: BufRead,
    W1: Write,
    W2: Write,
{
    let config = match parse_args(args) {
        Ok(CliAction::Help) => {
            return write_plain_text(stdout, &format_help());
        },
        Ok(CliAction::Version) => {
            return write_plain_text(stdout, &format_version());
        },
        Ok(CliAction::Run(config)) => config,
        Err(err) => {
            let payload = backend::error_json("invalid_args", &err.message);
            let _ = runner::write_json_line(stdout, &payload, err.output);
            let _ = writeln!(
                stderr,
                "提示：参数无效，请运行 `aurtrack --help` 查看完整用法。"
            );
            let _ = stderr.flush();
            return EXIT_ERROR;
        },
    };

    let mut backend = match Backend::connect(&config.backend) {
        Ok(backend) => backend,
        Err(init_err) => {
            let _ = runner::write_json_line(stdout, &init_err.payload, config.output);
            if let Some(hint) = init_err.stderr_hint {
                let _ = writeln!(stderr, "{hint}");
                let _ = stderr.flush();
            }
            return EXIT_ERROR;
        },
    };

    if runner::execute(&mut backend, &config, stdin, stdout, stderr) {
        EXIT_OK
    } else {
        EXIT_ERROR
    }
}

/// 面向系统原生 `OsString` 参数序列的入口，避免非 UTF-8 参数在 `std::env::args()` 中触发 panic。
pub fn run_cli_os<I, R, W1, W2>(args: I, stdin: &mut R, stdout: &mut W1, stderr: &mut W2) -> i32
where
    I: IntoIterator<Item = OsString>,
    R: BufRead,
    W1: Write,
    W2: Write,
{
    let mut utf8_args = Vec::new();
    for raw in args {
        match raw.into_string() {
            Ok(text) => utf8_args.push(text),
            Err(invalid) => {
                let message = format!(
                    "命令行参数包含无效的 UTF-8 编码：{}",
                    invalid.to_string_lossy()
                );
                let payload = backend::error_json("invalid_args", &message);
                let _ = runner::write_json_line(stdout, &payload, OutputFormat::Compact);
                let _ = writeln!(stderr, "错误：{message}");
                let _ = stderr.flush();
                return EXIT_ERROR;
            },
        }
    }
    run_cli(utf8_args, stdin, stdout, stderr)
}

fn write_plain_text<W: Write>(stdout: &mut W, text: &str) -> i32 {
    if stdout.write_all(text.as_bytes()).is_ok() && stdout.flush().is_ok() {
        EXIT_OK
    } else {
        EXIT_ERROR
    }
}
