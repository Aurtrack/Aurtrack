use std::ffi::CStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::clap_handlers::{
    inspect_handle, instantiate_plugin, load_clap_entry, probe_plugin_has_gui,
};
use crate::descriptor::{PluginCapabilities, PluginInfo, ScanFailure, ScanReport, ScannerPayload};
use crate::error::HostError;

/// 隔离扫描单个 `.clap` 文件的默认超时时间（5 秒）。
pub const DEFAULT_SCAN_TIMEOUT: Duration = Duration::from_secs(5);

/// 单个扫描子进程管道读取上限（4 MiB），避免坏插件刷屏撑爆宿主内存。
const MAX_SUBPROCESS_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// 独立进程防崩扫描器的运行配置。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct ScannerConfig {
    /// 可选显式指定 `aurtrack-plugin-scanner` 可执行文件路径；为空时自动探测。
    pub scanner_bin: Option<PathBuf>,
    /// 单个 `.clap` 插件扫描超时，超时后强制终止子进程。
    pub timeout: Duration,
}

impl ScannerConfig {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_scanner_bin(mut self, path: impl Into<PathBuf>) -> Self {
        self.scanner_bin = Some(path.into());
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            scanner_bin: None,
            timeout: DEFAULT_SCAN_TIMEOUT,
        }
    }
}

/// 跨平台默认插件目录：优先读取 `AURTRACK_CONFIG_DIR/plugins`，
/// 否则使用平台标准配置目录 `<config_dir>/Aurtrack/plugins`。
pub fn default_plugin_directory() -> Option<PathBuf> {
    if let Some(override_dir) = std::env::var_os("AURTRACK_CONFIG_DIR")
        && !override_dir.is_empty()
    {
        return Some(PathBuf::from(override_dir).join("plugins"));
    }
    dirs::config_dir().map(|config| config.join("Aurtrack").join("plugins"))
}

/// 在当前进程内直接读取单个 `.clap` 动态库导出的全部插件描述符。
///
/// 仅供独立扫描子进程 `aurtrack-plugin-scanner` 或受信任的测试夹具调用；
/// 宿主扫描第三方目录请使用 [`scan_plugin_isolated`] 或 [`scan_directory`]。
///
/// # Errors
/// 当动态库无法加载或未导出 `PluginFactory` 时返回 [`HostError::Load`]。
pub fn scan_plugin_in_process(path: &Path) -> Result<Vec<PluginInfo>, HostError> {
    let entry = load_clap_entry(path)?;
    let factory = entry.get_plugin_factory().ok_or_else(|| {
        HostError::Load(format!(
            "CLAP 动态库 `{}` 未导出 PluginFactory",
            path.display()
        ))
    })?;

    let path_str = path.display().to_string();
    let mut plugins = Vec::new();
    for descriptor in factory.plugin_descriptors() {
        let Some(id) = descriptor.id() else {
            continue;
        };
        let features = descriptor
            .features()
            .map(|feature| feature.to_string_lossy().into_owned())
            .collect();
        let has_gui = probe_plugin_has_gui(&entry, id);
        plugins.push(
            PluginInfo::new(
                id.to_string_lossy().into_owned(),
                cstr_to_string(descriptor.name()),
                cstr_to_string(descriptor.vendor()),
                cstr_to_string(descriptor.version()),
                cstr_to_string(descriptor.description()),
                features,
                path_str.clone(),
            )
            .with_has_gui(has_gui),
        );
    }
    Ok(plugins)
}

/// 在当前进程内临时实例化单个 CLAP 插件并查询其端口、参数、延迟与状态扩展能力。
///
/// # Errors
/// 当动态库加载或插件实例化失败时返回 [`HostError`]。
pub fn inspect_plugin_in_process(
    path: &Path,
    plugin_id: &str,
) -> Result<PluginCapabilities, HostError> {
    let mut instance = instantiate_plugin(path, plugin_id)?;
    let handle = instance.plugin_handle();
    Ok(inspect_handle(handle))
}

/// 通过独立子进程隔离扫描单个 `.clap` 文件（使用默认 5 秒超时）。
///
/// # Errors
/// 当找不到扫描器、子进程超时、崩溃或返回非法结果时返回 [`HostError`]。
pub fn scan_plugin_isolated(path: &Path) -> Result<Vec<PluginInfo>, HostError> {
    scan_plugin_isolated_with_config(path, &ScannerConfig::default())
}

/// 通过独立子进程隔离扫描单个 `.clap` 文件，单个插件崩溃或卡死绝不影响宿主进程。
///
/// # Errors
/// 当找不到扫描器、子进程超时、崩溃或返回非法结果时返回 [`HostError`]。
pub fn scan_plugin_isolated_with_config(
    path: &Path,
    config: &ScannerConfig,
) -> Result<Vec<PluginInfo>, HostError> {
    let scanner_bin = resolve_scanner_binary(config.scanner_bin.as_deref())?;
    let mut command = Command::new(&scanner_bin);
    command.arg(path);
    run_scanner_command(command, path, config.timeout)
}

/// 使用独立子进程隔离扫描单个目录下的全部 `.clap` 插件（默认 5 秒单插件超时）。
///
/// 仅扫描一层目录，不递归且绝不跟随符号链接。
///
/// # Errors
/// 当目录 I/O 读取失败时返回 [`HostError::Io`]；单个损坏插件记录到 [`ScanReport::failures`]。
pub fn scan_directory(directory: impl AsRef<Path>) -> Result<ScanReport, HostError> {
    scan_directory_with_config(directory, &ScannerConfig::default())
}

/// 使用自定义 [`ScannerConfig`] 隔离扫描目录下的全部 `.clap` 插件。
///
/// # Errors
/// 当目录 I/O 读取失败时返回 [`HostError::Io`]；单个损坏插件记录到 [`ScanReport::failures`]。
pub fn scan_directory_with_config(
    directory: impl AsRef<Path>,
    config: &ScannerConfig,
) -> Result<ScanReport, HostError> {
    let directory = directory.as_ref();
    if !directory.exists() {
        return Ok(ScanReport::default());
    }

    let mut report = ScanReport::default();
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        // 严禁跟随符号链接，防止目录逃逸与循环引用。
        if file_type.is_symlink() {
            continue;
        }
        // macOS 上 `.clap` 可以是 bundle 目录，Windows/Linux 上为普通动态库文件。
        let is_candidate = file_type.is_file() || (cfg!(target_os = "macos") && file_type.is_dir());
        if !is_candidate {
            continue;
        }

        let path = entry.path();
        let is_clap = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("clap"));
        if !is_clap {
            continue;
        }

        match scan_plugin_isolated_with_config(&path, config) {
            Ok(plugins) => report.plugins.extend(plugins),
            Err(error) => report.failures.push(ScanFailure::new(
                path.display().to_string(),
                error.to_string(),
            )),
        }
    }

    report
        .plugins
        .sort_by(|left, right| (&left.name, &left.id).cmp(&(&right.name, &right.id)));
    report
        .failures
        .sort_by(|left, right| left.path.cmp(&right.path));
    Ok(report)
}

fn cstr_to_string(value: Option<&CStr>) -> String {
    value.map_or_else(String::new, |item| item.to_string_lossy().into_owned())
}

const SCANNER_BIN_STEM: &str = "aurtrack-plugin-scanner";
const SCANNER_BIN_SUFFIX: &str = if cfg!(windows) { ".exe" } else { "" };
const SCANNER_BIN_NAME: &str = if cfg!(windows) {
    "aurtrack-plugin-scanner.exe"
} else {
    "aurtrack-plugin-scanner"
};

fn current_target_triple() -> Option<&'static str> {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "windows") if cfg!(target_env = "msvc") => Some("x86_64-pc-windows-msvc"),
        ("aarch64", "windows") if cfg!(target_env = "msvc") => Some("aarch64-pc-windows-msvc"),
        ("aarch64", "macos") => Some("aarch64-apple-darwin"),
        ("x86_64", "macos") => Some("x86_64-apple-darwin"),
        ("x86_64", "linux") if cfg!(target_env = "gnu") => Some("x86_64-unknown-linux-gnu"),
        ("aarch64", "linux") if cfg!(target_env = "gnu") => Some("aarch64-unknown-linux-gnu"),
        _ => None,
    }
}

fn is_sidecar_binary_name(name: &str) -> bool {
    let rest = name.strip_prefix("aurtrack-plugin-scanner-");
    let stem = if cfg!(windows) {
        rest.and_then(|s| s.strip_suffix(".exe").or_else(|| s.strip_suffix(".EXE")))
    } else {
        rest
    };
    stem.is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}

fn find_sidecar_in_dir(exe_dir: &Path, searched: &mut Vec<PathBuf>) -> Option<PathBuf> {
    let preferred = current_target_triple()
        .map(|t| exe_dir.join(format!("{SCANNER_BIN_STEM}-{t}{SCANNER_BIN_SUFFIX}")));
    first_existing(preferred, searched).or_else(|| {
        std::fs::read_dir(exe_dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(is_sidecar_binary_name)
            })
            .min()
    })
}

fn exe_fallback_candidates(exe_dir: &Path) -> Vec<PathBuf> {
    // 覆盖 Windows `resources/`、macOS `.app`、Linux `.deb/.AppImage` 与开发态 Cargo 目标目录。
    let mut out = vec![exe_dir.join("resources").join(SCANNER_BIN_NAME)];
    if let Some(p) = exe_dir.parent() {
        for sub in ["Resources", "lib/aurtrack", "share/aurtrack"] {
            out.push(p.join(sub).join(SCANNER_BIN_NAME));
        }
    }
    out.push(exe_dir.join("deps").join(SCANNER_BIN_NAME));
    out.extend(exe_dir.parent().map(|p| p.join(SCANNER_BIN_NAME)));
    out
}

fn resolve_scanner_binary(explicit: Option<&Path>) -> Result<PathBuf, HostError> {
    let env_bins: Vec<_> = ["AURTRACK_PLUGIN_SCANNER", "AURTRACK_PLUGIN_SCANNER_BIN"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .collect();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    let path_dirs: Vec<_> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    resolve_scanner_binary_from(explicit, &env_bins, exe_dir.as_deref(), &path_dirs)
}

fn first_existing(
    candidates: impl IntoIterator<Item = PathBuf>,
    searched: &mut Vec<PathBuf>,
) -> Option<PathBuf> {
    for path in candidates {
        if path.is_file() {
            return Some(path);
        }
        searched.push(path);
    }
    None
}

fn resolve_scanner_binary_from(
    explicit: Option<&Path>,
    env_bins: &[PathBuf],
    exe_dir: Option<&Path>,
    path_dirs: &[PathBuf],
) -> Result<PathBuf, HostError> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        return Err(HostError::Scanner {
            path: path.display().to_string(),
            reason: "显式指定的扫描器可执行文件不存在".to_string(),
        });
    }
    let mut searched = Vec::new();
    first_existing(env_bins.iter().cloned(), &mut searched)
        .or_else(|| {
            let dir = exe_dir?;
            first_existing([dir.join(SCANNER_BIN_NAME)], &mut searched)
                .or_else(|| find_sidecar_in_dir(dir, &mut searched))
                .or_else(|| first_existing(exe_fallback_candidates(dir), &mut searched))
        })
        .or_else(|| {
            path_dirs
                .iter()
                .filter(|d| !d.as_os_str().is_empty())
                .map(|d| d.join(SCANNER_BIN_NAME))
                .find(|p| p.is_file())
        })
        .ok_or_else(|| HostError::Scanner {
            path: SCANNER_BIN_NAME.to_string(),
            reason: format!(
                "未找到独立扫描器可执行文件 `{SCANNER_BIN_NAME}`（已查找：{searched:?} 及 PATH），请先构建 `aurtrack-plugin-scanner` 或设置 `AURTRACK_PLUGIN_SCANNER`"
            ),
        })
}

fn run_scanner_command(
    mut command: Command,
    plugin_path: &Path,
    timeout: Duration,
) -> Result<Vec<PluginInfo>, HostError> {
    let path_str = plugin_path.display().to_string();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| HostError::Scanner {
            path: path_str.clone(),
            reason: format!("启动独立扫描子进程失败：{error}"),
        })?;

    // 独立线程异步排空 stdout/stderr，避免插件大量输出导致 OS 管道写满进而与 `try_wait` 互锁。
    let stdout_reader = child.stdout.take().map(spawn_pipe_reader);
    let stderr_reader = child.stderr.take().map(spawn_pipe_reader);

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    join_pipe_reader(stdout_reader);
                    join_pipe_reader(stderr_reader);
                    return Err(HostError::ScannerTimeout {
                        path: path_str,
                        timeout_ms: timeout.as_millis() as u64,
                    });
                }
                thread::sleep(POLL_INTERVAL);
            },
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                join_pipe_reader(stdout_reader);
                join_pipe_reader(stderr_reader);
                return Err(HostError::Scanner {
                    path: path_str,
                    reason: format!("等待扫描子进程状态失败：{error}"),
                });
            },
        }
    };

    let stdout_bytes = join_pipe_reader(stdout_reader);
    let stderr_bytes = join_pipe_reader(stderr_reader);
    parse_scanner_output(
        &path_str,
        status.success(),
        status.code(),
        &stdout_bytes,
        &stderr_bytes,
    )
}

fn spawn_pipe_reader<R: Read + Send + 'static>(pipe: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = pipe
            .take(MAX_SUBPROCESS_OUTPUT_BYTES)
            .read_to_end(&mut buffer);
        buffer
    })
}

fn join_pipe_reader(handle: Option<thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    handle
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default()
}

fn parse_scanner_output(
    plugin_path: &str,
    success: bool,
    exit_code: Option<i32>,
    stdout_bytes: &[u8],
    stderr_bytes: &[u8],
) -> Result<Vec<PluginInfo>, HostError> {
    let stdout_text = String::from_utf8_lossy(stdout_bytes);
    if let Some(payload) = decode_scanner_payload(&stdout_text) {
        return match payload {
            ScannerPayload::Ok { plugins } => Ok(plugins),
            ScannerPayload::Err { reason } => Err(HostError::Scanner {
                path: plugin_path.to_string(),
                reason,
            }),
        };
    }

    let stderr_text = String::from_utf8_lossy(stderr_bytes);
    let stderr_excerpt = stderr_text.trim();
    if !success {
        let code_info = exit_code.map_or_else(
            || "被信号异常终止（疑似插件崩溃）".to_string(),
            |code| format!("退出码 {code}"),
        );
        let detail = if stderr_excerpt.is_empty() {
            code_info
        } else {
            format!("{code_info}：{stderr_excerpt}")
        };
        return Err(HostError::Scanner {
            path: plugin_path.to_string(),
            reason: format!("扫描子进程异常退出（{detail}）"),
        });
    }

    Err(HostError::Scanner {
        path: plugin_path.to_string(),
        reason: format!("扫描子进程输出不是合法 JSON：{}", stdout_text.trim()),
    })
}

fn decode_scanner_payload(stdout_text: &str) -> Option<ScannerPayload> {
    let trimmed = stdout_text.trim();
    if let Ok(payload) = serde_json::from_str::<ScannerPayload>(trimmed) {
        return Some(payload);
    }
    // 兼容个别第三方插件在 `init` 时直接向 stdout 打印调试日志的情况：回退解析最后一条 JSON 行。
    trimmed
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<ScannerPayload>(line.trim()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_payload_even_with_stray_plugin_stdout_lines() {
        let noisy = "plugin debug init\n{\"status\":\"ok\",\"plugins\":[]}\n";
        let result = parse_scanner_output("demo.clap", true, Some(0), noisy.as_bytes(), b"");
        assert!(matches!(result, Ok(plugins) if plugins.is_empty()));
    }

    #[test]
    fn detects_subprocess_crash_without_json() {
        let result = parse_scanner_output("crash.clap", false, None, b"", b"segfault");
        assert!(matches!(result, Err(HostError::Scanner { .. })));
    }

    #[test]
    fn enforces_timeout_and_kills_hung_subprocess() {
        let mut command = if cfg!(windows) {
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 10"]);
            cmd
        } else {
            let mut cmd = Command::new("sleep");
            cmd.arg("10");
            cmd
        };
        // 避免无关环境变量污染测试子进程。
        command.stdin(Stdio::null());

        let start = Instant::now();
        let err = run_scanner_command(command, Path::new("hung.clap"), Duration::from_millis(120));
        assert!(matches!(err, Err(HostError::ScannerTimeout { .. })));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("at-scan-{tag}-{}-{n}", std::process::id()));
            assert!(std::fs::create_dir_all(&dir).is_ok());
            Self(dir)
        }
        fn touch(&self, dir: &str, file: &str) -> PathBuf {
            let d = self.0.join(dir);
            assert!(std::fs::create_dir_all(&d).is_ok());
            let p = d.join(file);
            assert!(std::fs::write(&p, b"stub").is_ok());
            p
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resolves_explicit_env_sibling_and_sidecar_priority() {
        let root = TempDir::new("prio");
        let exe_dir = root.0.join("app");
        let explicit = root.touch("explicit", SCANNER_BIN_NAME);
        let env_bin = root.touch("env", SCANNER_BIN_NAME);
        let _noise = root.touch("app", "aurtrack-plugin-scanner-x86_64-pc-windows-msvc.pdb");
        let fb = root.touch(
            "app",
            &format!("{SCANNER_BIN_STEM}-riscv64{SCANNER_BIN_SUFFIX}"),
        );
        let run = |e: Option<&Path>, env: &[PathBuf]| {
            resolve_scanner_binary_from(e, env, Some(&exe_dir), &[]).ok()
        };

        let env = std::slice::from_ref(&env_bin);
        assert_eq!(run(Some(&explicit), env), Some(explicit));
        assert_eq!(run(Some(&root.0.join("nope")), env), None);
        assert_eq!(run(None, env), Some(env_bin.clone()));
        assert_eq!(run(None, &[]), Some(fb));
        if let Some(t) = current_target_triple() {
            let cur = root.touch(
                "app",
                &format!("{SCANNER_BIN_STEM}-{t}{SCANNER_BIN_SUFFIX}"),
            );
            assert_eq!(run(None, &[]), Some(cur));
        }
        let sibling = root.touch("app", SCANNER_BIN_NAME);
        assert_eq!(run(None, &[]), Some(sibling));
    }

    #[test]
    fn resolves_bundle_resource_dirs_dev_fallback_and_path() {
        for (tag, exe_rel, bin_dir) in [
            ("win", "install", "install/resources"),
            ("mac", "App/Contents/MacOS", "App/Contents/Resources"),
            ("deb-lib", "usr/bin", "usr/lib/aurtrack"),
            ("deb-share", "usr/bin", "usr/share/aurtrack"),
            ("dev-deps", "target/debug", "target/debug/deps"),
            ("dev-parent", "target/debug/deps", "target/debug"),
        ] {
            let root = TempDir::new(tag);
            let exe_dir = root.0.join(exe_rel);
            assert!(std::fs::create_dir_all(&exe_dir).is_ok());
            let expected = root.touch(bin_dir, SCANNER_BIN_NAME);
            let got = resolve_scanner_binary_from(None, &[], Some(&exe_dir), &[]).ok();
            assert_eq!(got, Some(expected));
        }
        let p = TempDir::new("path");
        let expected = p.touch("bin", SCANNER_BIN_NAME);
        let got = resolve_scanner_binary_from(None, &[], Some(&p.0.join("x")), &[p.0.join("bin")]);
        assert_eq!(got.ok(), Some(expected));
    }
}
