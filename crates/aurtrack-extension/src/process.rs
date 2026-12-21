use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use aurtrack_command::CommandRequest;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ExtensionError;
use crate::manifest::{DiscoveredExtension, ExtensionAction};
use crate::runner::{ExtensionContext, ExtensionPlan};
use crate::security::resolve_safe_program;

/// 外部扩展子进程标准输出的最大字节上限（1 MiB）。
pub const MAX_PROCESS_OUTPUT_BYTES: usize = 1_048_576;

const MAX_PROCESS_STDERR_BYTES: usize = 65_536;
const DEFAULT_PROCESS_TIMEOUT_MS: u64 = 5_000;
const MIN_PROCESS_TIMEOUT_MS: u64 = 100;
const MAX_PROCESS_TIMEOUT_MS: u64 = 30_000;
const POLL_INTERVAL_MS: u64 = 10;

pub(crate) struct ProcessSpec<'a> {
    pub(crate) program: &'a str,
    pub(crate) args: &'a [String],
    pub(crate) timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
struct ProcessOutput {
    commands: Vec<CommandRequest>,
    #[serde(default)]
    message: Option<String>,
}

/// 在受限工作目录、超时控制与输出体积上限内执行进程型扩展动作并解析其命令规划。
pub(crate) fn run_process_action(
    ext: &DiscoveredExtension,
    action: &ExtensionAction,
    spec: &ProcessSpec<'_>,
    resolved_params: &BTreeMap<String, Value>,
    ctx: &ExtensionContext,
) -> Result<ExtensionPlan, ExtensionError> {
    let Some(root_dir) = ext.root_dir.as_deref() else {
        return Err(ExtensionError::PermissionDenied(
            "进程型扩展缺少有效的本地根目录上下文".to_owned(),
        ));
    };
    let resolved_program = resolve_safe_program(root_dir, spec.program)?;
    let timeout = spec
        .timeout_ms
        .unwrap_or(DEFAULT_PROCESS_TIMEOUT_MS)
        .clamp(MIN_PROCESS_TIMEOUT_MS, MAX_PROCESS_TIMEOUT_MS);

    let mut child = Command::new(&resolved_program)
        .args(spec.args)
        .current_dir(root_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    write_process_input(
        &mut child,
        &ext.manifest.id,
        &action.id,
        resolved_params,
        ctx,
    )?;

    let stdout_handle = child
        .stdout
        .take()
        .map(|pipe| thread::spawn(move || read_bounded(pipe, MAX_PROCESS_OUTPUT_BYTES + 1)));
    let stderr_handle = child
        .stderr
        .take()
        .map(|pipe| thread::spawn(move || read_bounded(pipe, MAX_PROCESS_STDERR_BYTES)));

    let status = match wait_with_timeout(&mut child, timeout) {
        Ok(status) => status,
        Err(err) => {
            if let Some(handle) = stdout_handle {
                let _ = handle.join();
            }
            if let Some(handle) = stderr_handle {
                let _ = handle.join();
            }
            return Err(err);
        },
    };

    let stdout_bytes = join_pipe_reader(stdout_handle)?;
    let stderr_bytes = join_pipe_reader(stderr_handle)?;
    parse_process_output(ext, action, status, &stdout_bytes, &stderr_bytes)
}

fn parse_process_output(
    ext: &DiscoveredExtension,
    action: &ExtensionAction,
    status: ExitStatus,
    stdout_bytes: &[u8],
    stderr_bytes: &[u8],
) -> Result<ExtensionPlan, ExtensionError> {
    if stdout_bytes.len() > MAX_PROCESS_OUTPUT_BYTES {
        return Err(ExtensionError::OutputTooLarge {
            max_bytes: MAX_PROCESS_OUTPUT_BYTES,
        });
    }
    if !status.success() {
        let stderr_text = String::from_utf8_lossy(stderr_bytes);
        let detail = stderr_text.trim();
        let code_text = status
            .code()
            .map_or_else(|| "信号终止".to_owned(), |code| format!("{code}"));
        let suffix = if detail.is_empty() {
            String::new()
        } else {
            format!("：{detail}")
        };
        return Err(ExtensionError::ProcessFailed(format!(
            "子进程退出状态异常（{code_text}）{suffix}"
        )));
    }

    let parsed: ProcessOutput = serde_json::from_slice(stdout_bytes).map_err(|err| {
        ExtensionError::ProcessFailed(format!("子进程标准输出 JSON 解析失败：{err}"))
    })?;
    let message = parsed.message.unwrap_or_else(|| {
        format!(
            "已执行扩展 `{}` 的进程动作 `{}`",
            ext.manifest.name, action.label
        )
    });
    Ok(ExtensionPlan::new(parsed.commands, message))
}

fn write_process_input(
    child: &mut Child,
    extension_id: &str,
    action_id: &str,
    params: &BTreeMap<String, Value>,
    ctx: &ExtensionContext,
) -> Result<(), ExtensionError> {
    let Some(mut stdin) = child.stdin.take() else {
        return Ok(());
    };
    let payload = serde_json::to_vec(&json!({
        "extension_id": extension_id,
        "action_id": action_id,
        "params": params,
        "context": ctx,
    }))
    .map_err(|err| ExtensionError::ProcessFailed(format!("序列化子进程输入 JSON 失败：{err}")))?;

    if let Err(err) = stdin.write_all(&payload)
        && err.kind() != std::io::ErrorKind::BrokenPipe
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ExtensionError::Io(err));
    }
    drop(stdin);
    Ok(())
}

fn wait_with_timeout(child: &mut Child, timeout_ms: u64) -> Result<ExitStatus, ExtensionError> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let poll = Duration::from_millis(POLL_INTERVAL_MS);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        let now = Instant::now();
        if now >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ExtensionError::Timeout { timeout_ms });
        }
        thread::sleep(poll.min(deadline.saturating_duration_since(now)));
    }
}

fn read_bounded<R: Read>(reader: R, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    reader.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn join_pipe_reader(
    handle: Option<thread::JoinHandle<std::io::Result<Vec<u8>>>>,
) -> Result<Vec<u8>, ExtensionError> {
    let Some(join_handle) = handle else {
        return Ok(Vec::new());
    };
    let io_result = join_handle.join().map_err(|_| {
        ExtensionError::ProcessFailed("读取子进程管道的辅助线程异常终止".to_owned())
    })?;
    Ok(io_result?)
}
