//! Aurtrack 命令行二进制入口：将系统参数与标准流薄封装委托给 `aurtrack_cli::run_cli_os`。

#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args_os().skip(1);
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    let code = aurtrack_cli::run_cli_os(args, &mut stdin, &mut stdout, &mut stderr);
    if code == aurtrack_cli::EXIT_OK {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
