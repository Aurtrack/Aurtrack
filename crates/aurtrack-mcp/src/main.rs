#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    aurtrack_mcp::run_cli()
}
