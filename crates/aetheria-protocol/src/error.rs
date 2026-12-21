//! Complete 18-code `ERR_*` error taxonomy (`docs/specs/protocol-and-cli.md` §4).

use aetheria_spec::Diagnostic;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical machine-readable error codes shared across CLI, JSON-RPC daemon, and MCP.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// `-32603` / exit `1` — Unexpected engine error.
    ErrInternal,
    /// `-32602` / exit `1` — Malformed request payload or missing required argument.
    ErrInvalidParams,
    /// `-32001` / exit `1` — `world_id` not found or expired.
    ErrUnknownWorld,
    /// `-32002` / exit `1` — World writer lock held by another mutating command (retryable).
    ErrWorldBusy,
    /// `-32003` / exit `1` — Requested `rewind` tick older than oldest retained checkpoint.
    ErrCheckpointEvicted,
    /// `-32010` / exit `2` — TOML syntax, schema, reference, or budget error.
    ErrSpecValidation,
    /// `-32011` / exit `2` — Cyclic `extends` chain in prefabs.
    ErrPrefabCycle,
    /// `-32012` / exit `2` — `WorldSnapshot` `schema_hash` or component schema mismatch.
    ErrSchemaMismatch,
    /// `-32013` / exit `2` — `entity.patch_component` rejected invalid field/type/float.
    ErrInvalidPatch,
    /// `-32014` / exit `2` — Snapshot magic/version invalid or `BLAKE3` MAC failed.
    ErrSnapshotCorrupt,
    /// `-32020` / exit `3` — One or more `error`/`fatal` invariants failed.
    ErrInvariantFailed,
    /// `-32021` / exit `3` — Static reachability or key-lock solver failed.
    ErrUnreachableLevel,
    /// `-32022` / exit `3` — Solver exceeded `max_expanded_states` ceiling.
    ErrSolverLimit,
    /// `-32023` / exit `3` — Tier-2 Wasm guest trapped or exhausted fuel.
    ErrScriptTrap,
    /// `-32024` / exit `3` — Visual diff exceeded `max_diff_pct` threshold.
    ErrGoldenDiff,
    /// `-32030` / exit `4` — Replay/cross-platform `BLAKE3` state hash diverged.
    ErrHashMismatch,
    /// `-32040` / exit `5` — Path attempted `..` traversal or symlink escape outside root.
    ErrPathEscape,
    /// `-32041` / exit `5` — Client or Tier-2 script lacked required capability.
    ErrCapabilityDenied,
}

impl ErrorCode {
    /// All 18 canonical error codes in spec order.
    pub const ALL: &'static [Self] = &[
        Self::ErrInternal,
        Self::ErrInvalidParams,
        Self::ErrUnknownWorld,
        Self::ErrWorldBusy,
        Self::ErrCheckpointEvicted,
        Self::ErrSpecValidation,
        Self::ErrPrefabCycle,
        Self::ErrSchemaMismatch,
        Self::ErrInvalidPatch,
        Self::ErrSnapshotCorrupt,
        Self::ErrInvariantFailed,
        Self::ErrUnreachableLevel,
        Self::ErrSolverLimit,
        Self::ErrScriptTrap,
        Self::ErrGoldenDiff,
        Self::ErrHashMismatch,
        Self::ErrPathEscape,
        Self::ErrCapabilityDenied,
    ];

    /// Stable `ERR_*` string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ErrInternal => "ERR_INTERNAL",
            Self::ErrInvalidParams => "ERR_INVALID_PARAMS",
            Self::ErrUnknownWorld => "ERR_UNKNOWN_WORLD",
            Self::ErrWorldBusy => "ERR_WORLD_BUSY",
            Self::ErrCheckpointEvicted => "ERR_CHECKPOINT_EVICTED",
            Self::ErrSpecValidation => "ERR_SPEC_VALIDATION",
            Self::ErrPrefabCycle => "ERR_PREFAB_CYCLE",
            Self::ErrSchemaMismatch => "ERR_SCHEMA_MISMATCH",
            Self::ErrInvalidPatch => "ERR_INVALID_PATCH",
            Self::ErrSnapshotCorrupt => "ERR_SNAPSHOT_CORRUPT",
            Self::ErrInvariantFailed => "ERR_INVARIANT_FAILED",
            Self::ErrUnreachableLevel => "ERR_UNREACHABLE_LEVEL",
            Self::ErrSolverLimit => "ERR_SOLVER_LIMIT",
            Self::ErrScriptTrap => "ERR_SCRIPT_TRAP",
            Self::ErrGoldenDiff => "ERR_GOLDEN_DIFF",
            Self::ErrHashMismatch => "ERR_HASH_MISMATCH",
            Self::ErrPathEscape => "ERR_PATH_ESCAPE",
            Self::ErrCapabilityDenied => "ERR_CAPABILITY_DENIED",
        }
    }

    /// JSON-RPC 2.0 numeric error code (`protocol-and-cli.md` §4).
    #[must_use]
    pub const fn jsonrpc_code(self) -> i32 {
        match self {
            Self::ErrInternal => -32603,
            Self::ErrInvalidParams => -32602,
            Self::ErrUnknownWorld => -32001,
            Self::ErrWorldBusy => -32002,
            Self::ErrCheckpointEvicted => -32003,
            Self::ErrSpecValidation => -32010,
            Self::ErrPrefabCycle => -32011,
            Self::ErrSchemaMismatch => -32012,
            Self::ErrInvalidPatch => -32013,
            Self::ErrSnapshotCorrupt => -32014,
            Self::ErrInvariantFailed => -32020,
            Self::ErrUnreachableLevel => -32021,
            Self::ErrSolverLimit => -32022,
            Self::ErrScriptTrap => -32023,
            Self::ErrGoldenDiff => -32024,
            Self::ErrHashMismatch => -32030,
            Self::ErrPathEscape => -32040,
            Self::ErrCapabilityDenied => -32041,
        }
    }

    /// CLI process exit code (`1..=5`, `protocol-and-cli.md` §3).
    #[must_use]
    pub const fn cli_exit_code(self) -> i32 {
        match self {
            Self::ErrInternal
            | Self::ErrInvalidParams
            | Self::ErrUnknownWorld
            | Self::ErrWorldBusy
            | Self::ErrCheckpointEvicted => 1,
            Self::ErrSpecValidation
            | Self::ErrPrefabCycle
            | Self::ErrSchemaMismatch
            | Self::ErrInvalidPatch
            | Self::ErrSnapshotCorrupt => 2,
            Self::ErrInvariantFailed
            | Self::ErrUnreachableLevel
            | Self::ErrSolverLimit
            | Self::ErrScriptTrap
            | Self::ErrGoldenDiff => 3,
            Self::ErrHashMismatch => 4,
            Self::ErrPathEscape | Self::ErrCapabilityDenied => 5,
        }
    }

    /// Whether callers should retry the same request unchanged.
    #[must_use]
    pub const fn retryable(self) -> bool {
        matches!(self, Self::ErrWorldBusy)
    }

    /// Parses an `ERR_*` string into [`ErrorCode`].
    #[must_use]
    pub fn parse_str(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == s)
    }
}

/// Structured protocol error designed for autonomous agent recovery (`ADR-0004` §4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Error)]
#[error("{}: {message}", code.as_str())]
pub struct ProtocolError {
    /// Machine-readable error code.
    pub code: ErrorCode,
    /// JSON-RPC numeric code matching `code`.
    pub jsonrpc_code: i32,
    /// CLI exit code (`1..=5`) matching `code`.
    pub cli_exit_code: i32,
    /// Human/agent-readable summary message.
    pub message: String,
    /// Whether retrying unchanged may succeed.
    pub retryable: bool,
    /// Structured `file:line:column` diagnostics and `fix_hint` entries.
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
}

impl ProtocolError {
    /// Creates a new [`ProtocolError`] with derived `jsonrpc_code`, `cli_exit_code`, and `retryable`.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            jsonrpc_code: code.jsonrpc_code(),
            cli_exit_code: code.cli_exit_code(),
            message: message.into(),
            retryable: code.retryable(),
            diagnostics: Vec::new(),
        }
    }

    /// Attaches structured diagnostics (e.g., from `aetheria-spec`).
    #[must_use]
    pub fn with_diagnostics(mut self, diagnostics: Vec<Diagnostic>) -> Self {
        self.diagnostics = diagnostics;
        self
    }

    /// Shorthand for `ERR_INVALID_PARAMS`.
    #[must_use]
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ErrInvalidParams, message)
    }

    /// Shorthand for `ERR_UNKNOWN_WORLD`.
    #[must_use]
    pub fn unknown_world(world_id: &str) -> Self {
        Self::new(
            ErrorCode::ErrUnknownWorld,
            format!("Unknown or unloaded world_id: `{world_id}`"),
        )
    }

    /// Shorthand for `ERR_CAPABILITY_DENIED`.
    #[must_use]
    pub fn capability_denied(cap: &str, method: &str) -> Self {
        Self::new(
            ErrorCode::ErrCapabilityDenied,
            format!("Capability `{cap}` is required to invoke `{method}`"),
        )
    }

    /// Shorthand for `ERR_PATH_ESCAPE`.
    #[must_use]
    pub fn path_escape(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ErrPathEscape, message)
    }
}

impl From<aetheria_ecs::EcsError> for ProtocolError {
    fn from(err: aetheria_ecs::EcsError) -> Self {
        let code = ErrorCode::parse_str(err.code()).unwrap_or(ErrorCode::ErrInternal);
        Self::new(code, err.to_string())
    }
}

impl From<aetheria_sim::SimError> for ProtocolError {
    fn from(err: aetheria_sim::SimError) -> Self {
        let code = match err.code() {
            "ERR_CHECKPOINT_EVICTED" => ErrorCode::ErrCheckpointEvicted,
            "ERR_SNAPSHOT_CORRUPT" => ErrorCode::ErrSnapshotCorrupt,
            "ERR_HASH_MISMATCH" => ErrorCode::ErrHashMismatch,
            "ERR_INVALID_ARGS" | "ERR_INVALID_REPLAY" => ErrorCode::ErrInvalidParams,
            _ => ErrorCode::ErrInternal,
        };
        Self::new(code, err.to_string())
    }
}

impl From<aetheria_script::ScriptError> for ProtocolError {
    fn from(err: aetheria_script::ScriptError) -> Self {
        let code = match err.code() {
            "ERR_CAPABILITY_DENIED" => ErrorCode::ErrCapabilityDenied,
            "script_fuel_exhausted" | "script_trapped" => ErrorCode::ErrScriptTrap,
            "script_invalid_float" | "ERR_INVALID_SCRIPT" => ErrorCode::ErrSpecValidation,
            _ => ErrorCode::ErrInternal,
        };
        Self::new(code, err.to_string())
    }
}
