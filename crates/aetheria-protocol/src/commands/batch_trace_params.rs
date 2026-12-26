//! Parameter and result types for `world.trace` and `world.batch`.

use aetheria_math::Tick;
use aetheria_sim::TickTraceReport;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Params for `world.trace`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldTraceParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional start tick of the traced window (defaults to `prev_snapshot` or `to_tick - 1`).
    #[serde(default)]
    pub from_tick: Option<Tick>,
    /// Optional end tick of the traced window (defaults to current simulation tick).
    #[serde(default)]
    pub to_tick: Option<Tick>,
    /// Maximum ECS diff entries retained when diffing snapshots (default `256`).
    #[serde(default = "default_trace_max_entries")]
    pub max_entries: usize,
    /// Whether to include read-only physics events from the backend for `to_tick` (default `true`).
    #[serde(default = "default_true")]
    pub include_physics_events: bool,
}

/// Result for `world.trace`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldTraceResult {
    /// Target session identifier.
    pub world_id: String,
    /// Causal tick trace report correlating ECS deltas, events, physics, and invariants.
    pub report: TickTraceReport,
}

/// Single command entry inside a `world.batch` request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BatchCommandItem {
    /// Dotted JSON-RPC method name (e.g., `"world.step"`).
    pub method: String,
    /// JSON parameters object for the command (defaults to `{}`).
    #[serde(default = "default_empty_obj")]
    pub params: Value,
}

/// Params for `world.batch`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldBatchParams {
    /// Optional default `world_id` injected into session-bound command params when omitted.
    #[serde(default)]
    pub world_id: Option<String>,
    /// Ordered sequence of protocol commands to execute.
    pub commands: Vec<BatchCommandItem>,
    /// When `true`, roll back all world session mutations after executing (default `false`).
    #[serde(default)]
    pub dry_run: bool,
    /// When `true`, stop at the first item failure and roll back prior mutations (default `true`).
    #[serde(default = "default_true")]
    pub atomic: bool,
}

/// Per-item execution outcome returned inside [`BatchCommandResult`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BatchItemOutcome {
    /// Zero-based index of the command in `WorldBatchParams::commands`.
    pub index: usize,
    /// Dotted method name executed.
    pub method: String,
    /// `true` when the item succeeded without error.
    pub ok: bool,
    /// Serialized command result payload when `ok == true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Serialized `ProtocolError` payload when `ok == false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

/// Result for `world.batch`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BatchCommandResult {
    /// `true` iff every executed command succeeded.
    pub ok: bool,
    /// Echoes `WorldBatchParams::dry_run`.
    pub dry_run: bool,
    /// Echoes `WorldBatchParams::atomic`.
    pub atomic: bool,
    /// `true` when mutations were retained after the batch finished.
    pub committed: bool,
    /// `true` when world session state was rolled back (on atomic failure or `dry_run`).
    pub rolled_back: bool,
    /// Number of commands actually executed before completion or atomic abort.
    pub executed_count: usize,
    /// Ordered per-command outcomes.
    pub outcomes: Vec<BatchItemOutcome>,
}

const fn default_trace_max_entries() -> usize {
    256
}

const fn default_true() -> bool {
    true
}

fn default_empty_obj() -> Value {
    Value::Object(Map::new())
}
