//! Parameter and result types for `spec.*`, `script.*`, `replay.*`, and `studio.*` commands.

use std::collections::BTreeMap;

use aetheria_math::Tick;
use aetheria_sim::InvariantViolation;
use aetheria_spec::Diagnostic;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::sim_params::{default_checkpoint_every, default_embedded_project};
use crate::wire::{Page, PageParams};

// ---------------------------------------------------------------------------
// spec.*
// ---------------------------------------------------------------------------

/// Params for `spec.validate`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecValidateParams {
    /// Project path or `"embedded://blueprint"`.
    #[serde(default = "default_embedded_project")]
    pub project_path: String,
    /// Optional in-memory TOML files to validate directly.
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
    /// Pagination over diagnostics.
    #[serde(default)]
    pub page: PageParams,
}

/// Result for `spec.validate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecValidateResult {
    /// `true` iff no error/fatal diagnostics occurred.
    pub ok: bool,
    /// Deterministic `spec_hash` hex.
    pub spec_hash: String,
    /// Paginated diagnostics sorted by `(file, line, column, rule_id)`.
    pub diagnostics: Page<Diagnostic>,
}

/// Params for `spec.reload`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecReloadParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional replacement in-memory TOML files (defaults to embedded project).
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
}

/// Result for `spec.reload`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecReloadResult {
    /// `true` when reload succeeded atomically.
    pub ok: bool,
    /// Active `spec_hash` hex after reload attempt.
    pub spec_hash: String,
    /// Diagnostics emitted during validation.
    pub diagnostics: Vec<Diagnostic>,
}

/// Params for `spec.schema`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecSchemaParams {
    /// Optional filter: `"commands"`, `"components"`, or `"all"` (default).
    #[serde(default)]
    pub kind: Option<String>,
}

/// Result for `spec.schema`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecSchemaResult {
    /// Command input schemas keyed by dotted method name.
    pub command_schemas: BTreeMap<String, Value>,
    /// Registered ECS component schemas keyed by canonical component name.
    pub component_schemas: BTreeMap<String, Value>,
}

/// Params for `spec.guardrails`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecGuardrailsParams {
    /// Optional loaded session identifier (defaults to embedded project when omitted).
    #[serde(default)]
    pub world_id: Option<String>,
    /// Optional map of relative asset path -> base64-encoded PNG bytes.
    #[serde(default)]
    pub asset_bytes_b64: BTreeMap<String, String>,
    /// Minimum alpha value treating a pixel as opaque (`16` default).
    #[serde(default = "default_alpha_threshold")]
    pub alpha_threshold: u8,
    /// Maximum allowed squared Euclidean RGB distance to nearest swatch (`0` default).
    #[serde(default)]
    pub max_palette_distance_sq: u32,
    /// Flag undeclared files in `asset_bytes_b64` as orphan warnings (`true` default).
    #[serde(default = "default_true")]
    pub check_orphans: bool,
}

const fn default_alpha_threshold() -> u8 {
    16
}

const fn default_true() -> bool {
    true
}

/// Result for `spec.guardrails`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecGuardrailsResult {
    /// `true` iff no error/fatal diagnostics occurred.
    pub passed: bool,
    /// Deterministically sorted guardrail diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Extracted deterministic auto-colliders keyed by asset ID.
    pub auto_colliders: Value,
    /// Total decoded asset byte count audited.
    pub total_asset_bytes: u64,
}

// ---------------------------------------------------------------------------
// script.*
// ---------------------------------------------------------------------------

/// Summary of one script module returned by `script.list` / `script.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptModuleSummary {
    /// Module identifier.
    pub module_id: String,
    /// Content `BLAKE3` hash hex.
    pub blake3_hash: String,
    /// Fuel budget per simulation tick.
    pub fuel_per_tick: u64,
    /// Granted script capabilities.
    pub capabilities: Vec<String>,
}

/// Result for `script.list`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptListResult {
    /// Registered modules sorted by `module_id`.
    pub modules: Vec<ScriptModuleSummary>,
}

/// Params for `script.reload`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptReloadParams {
    /// Target session identifier.
    pub world_id: String,
    /// Module identifier to validate and stage.
    pub module_id: String,
    /// Optional module source path (validated within project root if supplied).
    #[serde(default)]
    pub path: Option<String>,
}

/// Result for `script.reload`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptReloadResult {
    /// Module identifier.
    pub module_id: String,
    /// Previous hash hex (if module was loaded).
    pub old_hash: Option<String>,
    /// New hash hex (if swapped).
    pub new_hash: Option<String>,
    /// Diagnostics explaining any failure.
    pub diagnostics: Vec<Diagnostic>,
}

/// Params for `script.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptInspectParams {
    /// Target session identifier.
    pub world_id: String,
    /// Module identifier.
    pub module_id: String,
}

/// Result for `script.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptInspectResult {
    /// Module metadata summary.
    pub module: ScriptModuleSummary,
    /// Last recorded fuel consumption (if any).
    pub last_fuel_used: u64,
    /// Last recorded trap reason (if any).
    pub last_trap: Option<String>,
}

// ---------------------------------------------------------------------------
// replay.*
// ---------------------------------------------------------------------------

/// Params for `replay.record`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayRecordParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional checkpoint stride override.
    #[serde(default = "default_checkpoint_every")]
    pub checkpoint_every: u64,
}

/// Result for `replay.record`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayRecordResult {
    /// Canonical JSON string representing the recorded `.replay.json`.
    pub replay_json: String,
    /// Total ticks captured.
    pub total_ticks: u64,
    /// Final state hash hex.
    pub final_hash: String,
}

/// Params for `replay.verify`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayVerifyParams {
    /// Canonical JSON string of the `.replay.json` to verify.
    pub replay_json: String,
    /// When `true`, also fail on `spec_hash` or `script_hashes` mismatch.
    #[serde(default)]
    pub strict: bool,
}

/// Result for `replay.verify`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayVerifyResult {
    /// `true` iff replay verification succeeded.
    pub passed: bool,
    /// Earliest mismatch tick (if any).
    pub first_mismatch_tick: Option<Tick>,
    /// Expected hex hash at mismatch tick.
    pub expected_hash: Option<String>,
    /// Actual hex hash at mismatch tick.
    pub actual_hash: Option<String>,
    /// True when `spec_hash` differed from loaded project.
    pub spec_hash_mismatch: bool,
    /// True when `script_hashes` differed from active scripts.
    pub script_hash_mismatch: bool,
    /// Violations observed during replay.
    pub violations: Vec<InvariantViolation>,
}

/// Params for `replay.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayInspectParams {
    /// Canonical JSON string of the `.replay.json` to inspect.
    pub replay_json: String,
}

/// Result for `replay.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayInspectResult {
    /// Replay format version.
    pub format_version: u16,
    /// Blueprint identifier.
    pub blueprint: String,
    /// Level ID referenced by replay.
    pub level_id: String,
    /// RNG seed.
    pub seed: u64,
    /// Fixed tick rate.
    pub tick_hz: u32,
    /// Total duration in ticks.
    pub total_ticks: u64,
    /// Recorded `spec_hash`.
    pub spec_hash: String,
    /// Number of sparse input entries.
    pub input_count: usize,
    /// Number of expected checkpoints.
    pub checkpoint_count: usize,
}

// ---------------------------------------------------------------------------
// studio.*
// ---------------------------------------------------------------------------

/// Params for `studio.audit_worktree`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StudioAuditWorktreeParams {
    /// Agent role: `"systems"`, `"level_design"`, `"balance"`, or `"qa"`.
    pub role: String,
    /// Relative paths of files changed in the worktree.
    pub changed_files: Vec<String>,
}

/// Result for `studio.audit_worktree`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StudioAuditWorktreeResult {
    /// Serialized `aetheria_verify::WorktreeAuditReport` JSON.
    pub report: Value,
}
