//! Aurtrack 桌面版可执行入口。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Err(err) = aurtrack_desktop::run() {
        eprintln!("Aurtrack 桌面端启动失败：{err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
