//! 命令执行循环：支持单命令调用、`--stdin` 持久 JSONL 会话（坏行自愈不崩溃）与 `--hold` 驻留。

use std::io::{self, BufRead, Write};

use aurtrack_command::CommandRequest;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::args::{BackendMode, CliConfig, InputMode, OutputFormat, RequestDefaults};
use crate::backend::{Backend, error_json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StdinRequestLine {
    cmd: String,
    #[serde(default)]
    args: Option<Value>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    gesture_id: Option<String>,
}

/// 在已就绪的后端上执行配置指定的单命令或 `--stdin` JSONL 流，返回是否全部成功。
pub fn execute<R, W1, W2>(
    backend: &mut Backend,
    config: &CliConfig,
    stdin: &mut R,
    stdout: &mut W1,
    stderr: &mut W2,
) -> bool
where
    R: BufRead,
    W1: Write,
    W2: Write,
{
    let all_ok = match &config.input {
        InputMode::Single { cmd, args } => execute_single(
            backend,
            cmd,
            args.clone(),
            &config.defaults,
            config.output,
            stdout,
            stderr,
        ),
        InputMode::Stdin => execute_stdin_loop(
            backend,
            &config.defaults,
            config.output,
            stdin,
            stdout,
            stderr,
        ),
    };

    if all_ok && matches!(config.backend, BackendMode::Local { hold: true, .. }) {
        hold_until_stdin_signal(stdin, stderr);
    }

    all_ok
}

fn execute_single<W1, W2>(
    backend: &mut Backend,
    cmd: &str,
    args: Value,
    defaults: &RequestDefaults,
    output: OutputFormat,
    stdout: &mut W1,
    stderr: &mut W2,
) -> bool
where
    W1: Write,
    W2: Write,
{
    let request = build_request(
        cmd.to_owned(),
        args,
        defaults.dry_run,
        defaults.gesture_id.as_deref(),
    );
    let outcome = backend.dispatch(request);
    if write_json_line(stdout, &outcome.payload, output).is_err() {
        return false;
    }
    if let Some(hint) = outcome.stderr_hint {
        let _ = writeln!(stderr, "{hint}");
        let _ = stderr.flush();
    }
    outcome.ok
}

fn execute_stdin_loop<R, W1, W2>(
    backend: &mut Backend,
    defaults: &RequestDefaults,
    output: OutputFormat,
    stdin: &mut R,
    stdout: &mut W1,
    stderr: &mut W2,
) -> bool
where
    R: BufRead,
    W1: Write,
    W2: Write,
{
    let mut all_ok = true;
    let mut line_buf = String::new();
    let mut line_no: usize = 0;

    loop {
        line_buf.clear();
        line_no = line_no.saturating_add(1);
        match stdin.read_line(&mut line_buf) {
            Ok(0) => break,
            Ok(_) => {},
            Err(err) => {
                let payload = error_json(
                    "invalid_args",
                    &format!("读取标准输入第 {line_no} 行失败：{err}"),
                );
                let _ = write_json_line(stdout, &payload, output);
                return false;
            },
        }

        let trimmed = line_buf.trim();
        if trimmed.is_empty() {
            continue;
        }

        match parse_stdin_request(trimmed, line_no, defaults) {
            Ok(request) => {
                let outcome = backend.dispatch(request);
                if write_json_line(stdout, &outcome.payload, output).is_err() {
                    return false;
                }
                if let Some(hint) = outcome.stderr_hint {
                    let _ = writeln!(stderr, "{hint}");
                    let _ = stderr.flush();
                }
                if !outcome.ok {
                    all_ok = false;
                }
            },
            Err(message) => {
                // 单行解析失败时输出结构化 invalid_args 错误并继续处理后续行，保证会话不中断。
                let payload = error_json("invalid_args", &message);
                if write_json_line(stdout, &payload, output).is_err() {
                    return false;
                }
                all_ok = false;
            },
        }
    }

    all_ok
}

fn parse_stdin_request(
    line: &str,
    line_no: usize,
    defaults: &RequestDefaults,
) -> Result<CommandRequest, String> {
    let parsed: StdinRequestLine = serde_json::from_str(line)
        .map_err(|err| format!("第 {line_no} 行 JSON 命令无效：{err}"))?;
    if parsed.cmd.trim().is_empty() {
        return Err(format!("第 {line_no} 行缺少有效的 `cmd` 字段"));
    }

    let args = match parsed.args {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(Value::Object(map)) => Value::Object(map),
        Some(_) => {
            return Err(format!("第 {line_no} 行的 `args` 字段必须是 JSON 对象"));
        },
    };

    let dry_run = parsed.dry_run || defaults.dry_run;
    let gesture_id = parsed
        .gesture_id
        .as_deref()
        .or(defaults.gesture_id.as_deref());
    Ok(build_request(parsed.cmd, args, dry_run, gesture_id))
}

fn build_request(
    cmd: String,
    args: Value,
    dry_run: bool,
    gesture_id: Option<&str>,
) -> CommandRequest {
    let mut request = CommandRequest::new(cmd, args).with_dry_run(dry_run);
    if let Some(id) = gesture_id {
        request = request.with_gesture_id(id);
    }
    request
}

fn hold_until_stdin_signal<R, W>(stdin: &mut R, stderr: &mut W)
where
    R: BufRead,
    W: Write,
{
    let _ = writeln!(
        stderr,
        "本地运行时保持运行中，按回车键或发送 EOF 结束会话。"
    );
    let _ = stderr.flush();
    let mut wait_buf = String::new();
    let _ = stdin.read_line(&mut wait_buf);
}

/// 将 JSON 响应按排版格式写入输出流并立即刷新，保证交互式 JSONL 管道实时可见。
pub(crate) fn write_json_line<W: Write>(
    writer: &mut W,
    value: &Value,
    format: OutputFormat,
) -> io::Result<()> {
    let serialized = match format {
        OutputFormat::Compact => serde_json::to_string(value),
        OutputFormat::Pretty => serde_json::to_string_pretty(value),
    }
    .map_err(io::Error::other)?;
    writer.write_all(serialized.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}
