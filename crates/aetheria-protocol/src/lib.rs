//! Single source of truth for typed commands, queries, responses, error codes,
//! capability scopes, and auto-generated JSON Schema 2020-12 descriptors.

pub mod capability;
pub mod commands;
pub mod error;
pub mod h6_h7;
pub mod sandbox;
pub mod session;
pub mod wire;

pub use capability::{Capability, CapabilitySet};
pub use commands::{
    COMMAND_CATALOG, CommandMeta, command_catalog, command_schemas, lookup_command,
};
pub use error::{ErrorCode, ProtocolError};
pub use sandbox::validate_scoped_path;
pub use session::{EMBEDDED_BLUEPRINT_URI, SessionManager};
pub use wire::{
    DEFAULT_PAGE_LIMIT, JsonRpcError, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse,
    MAX_PAGE_LIMIT, Page, PageParams, paginate,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-protocol"
}
