//! Host CLI binary (`aetheria`), persistent JSON-RPC 2.0 daemon (`aetheriad`),
//! and clean-`stdio` MCP server over the single `aetheria-protocol` command catalog.

#![deny(clippy::print_stdout)]

pub mod cli;
pub mod daemon;
pub mod mcp;
pub mod slice;
pub mod transport;
pub mod watcher;

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-cli"
}
