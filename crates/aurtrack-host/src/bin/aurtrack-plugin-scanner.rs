//! 独立进程防崩 CLAP 插件扫描器。
//!
//! 用法：`aurtrack-plugin-scanner <插件路径.clap>`
//! 成功或受控失败时均向 stdout 输出 [`aurtrack_host::ScannerPayload`] JSON，
//! 若坏插件在加载阶段崩溃（SIGSEGV/ABORT），仅本子进程退出，宿主进程不受影响。

#![forbid(unsafe_code)]

use std::env;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use aurtrack_host::{ScannerPayload, scan_plugin_in_process};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(plugin_path) = args.next() else {
        write_payload(&ScannerPayload::Err {
            reason: "缺少待扫描的 CLAP 插件文件路径参数".to_string(),
        });
        return ExitCode::from(2);
    };

    if args.next().is_some() {
        write_payload(&ScannerPayload::Err {
            reason: "扫描器一次仅接收单个 CLAP 插件文件路径".to_string(),
        });
        return ExitCode::from(2);
    }

    match scan_plugin_in_process(Path::new(&plugin_path)) {
        Ok(plugins) => {
            write_payload(&ScannerPayload::Ok { plugins });
            ExitCode::SUCCESS
        },
        Err(error) => {
            write_payload(&ScannerPayload::Err {
                reason: error.to_string(),
            });
            ExitCode::from(1)
        },
    }
}

fn write_payload(payload: &ScannerPayload) {
    if let Ok(json) = serde_json::to_string(payload) {
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "{json}");
        let _ = stdout.flush();
    }
}
