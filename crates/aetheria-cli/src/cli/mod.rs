//! `clap`-based CLI frontend driving [`aetheria_protocol::SessionManager`],
//! the `aetheriad` Unix domain socket daemon, and the clean-`stdio` MCP server.

mod args;
mod dispatch_core;
mod dispatch_ext;
mod pcg_dispatch;
mod ui_dispatch;

pub use args::{
    AssetCommand, AudioCommand, BenchCommand, Cli, DEFAULT_IDLE_TTL_SECS, DEFAULT_SOCKET_PATH,
    NetCommand, ParamsArg, PcgCommand, QaCommand, SliceCommand, StudioCommand, TopCommand,
    UiCommand,
};
pub use dispatch_core::{parse_capabilities, run_cli, run_main};
