//! Entry point for the `aetheria` CLI, `aetheriad` daemon, and MCP `stdio` server.

#![deny(clippy::print_stdout)]

use std::process::ExitCode;

fn main() -> ExitCode {
    aetheria_cli::cli::run_main()
}
