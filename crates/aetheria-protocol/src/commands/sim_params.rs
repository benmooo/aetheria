//! Parameter and result types for `world.*` and `entity.*` commands.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use aetheria_math::Tick;
use aetheria_sim::{InputFrame, InputScript, InvariantViolation, RunReport, SimEvent};
use aetheria_spec::Diagnostic;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::wire::{Page, PageParams};

// ---------------------------------------------------------------------------
// Common / world.*
// ---------------------------------------------------------------------------

/// Params targeting a single loaded world session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldIdParams {
    /// Target session identifier.
    pub world_id: String,
}

/// Params for `world.load`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldLoadParams {
    /// Project path or `"embedded://blueprint"` for the built-in default game.
    #[serde(default = "default_embedded_project")]
    pub project_path: String,
    /// Optional explicit in-memory TOML files (overrides disk reading when provided).
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
    /// Level ID to instantiate (defaults to `"floor_01_benchmark"`).
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Deterministic RNG seed.
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// Checkpoint stride in ticks.
    #[serde(default = "default_checkpoint_every")]
    pub checkpoint_every: u64,
    /// Maximum checkpoints retained in ring buffer.
    #[serde(default = "default_max_retained")]
    pub max_retained: usize,
}

pub(super) fn default_embedded_project() -> String {
    "embedded://blueprint".to_string()
}

pub(super) fn default_level_id() -> String {
    "floor_01_benchmark".to_string()
}

pub(super) const fn default_seed() -> u64 {
    0xAE74_E21A_0000_0001
}

pub(super) const fn default_checkpoint_every() -> u64 {
    60
}

const fn default_max_retained() -> usize {
    600
}

/// Result for `world.load`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldLoadResult {
    /// Opaque session identifier.
    pub world_id: String,
    /// Loaded level ID.
    pub level_id: String,
    /// Initial tick (`0`).
    pub tick: Tick,
    /// Initial `BLAKE3` state hash hex.
    pub hash: String,
    /// Compiled `spec_hash` hex.
    pub spec_hash: String,
    /// Alive entity count at tick `0`.
    pub entity_count: u32,
    /// Validation diagnostics/warnings.
    pub warnings: Vec<Diagnostic>,
}

/// Result for `world.unload`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldUnloadResult {
    /// Session identifier unloaded.
    pub world_id: String,
    /// `true` when the session existed and was removed.
    pub unloaded: bool,
}

/// Result for `world.status`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldStatusResult {
    /// Session identifier.
    pub world_id: String,
    /// Active level identifier.
    pub level_id: String,
    /// Current tick.
    pub tick: Tick,
    /// Current `BLAKE3` state hash hex.
    pub hash: String,
    /// Compiled `spec_hash` hex.
    pub spec_hash: String,
    /// Alive entity count.
    pub entity_count: u32,
    /// Oldest retained checkpoint tick (if any).
    pub oldest_checkpoint: Option<Tick>,
    /// Number of retained checkpoints.
    pub checkpoint_count: usize,
}

/// Params for `world.step`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldStepParams {
    /// Target session identifier.
    pub world_id: String,
    /// Number of ticks to advance (default `1`).
    #[serde(default = "default_one_tick")]
    pub ticks: u64,
    /// Quantized input frames applied on every stepped tick.
    #[serde(default)]
    pub inputs: Vec<InputFrame>,
}

const fn default_one_tick() -> u64 {
    1
}

/// Result for `world.step`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldStepResult {
    /// Final tick after stepping.
    pub tick: Tick,
    /// Final `BLAKE3` state hash hex.
    pub hash: String,
    /// Authoritative events emitted across stepped ticks.
    pub events: Vec<SimEvent>,
    /// Violations emitted across stepped ticks.
    pub violations: Vec<InvariantViolation>,
    /// Alive entity count.
    pub entity_count: u32,
}

/// Params for `world.run`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRunParams {
    /// Target session identifier.
    pub world_id: String,
    /// Deterministic RNG seed override.
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// Number of ticks to run.
    pub ticks: u64,
    /// Sparse input script driving the run.
    #[serde(default)]
    pub inputs: InputScript,
    /// Optional checkpoint stride override.
    #[serde(default)]
    pub checkpoint_every: Option<u64>,
}

/// Result for `world.run`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRunResult {
    /// Full simulation run report.
    pub report: RunReport,
}

/// Params for `world.rewind`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRewindParams {
    /// Target session identifier.
    pub world_id: String,
    /// Target tick (`<= current_tick`).
    pub target_tick: Tick,
}

/// Result for `world.rewind`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRewindResult {
    /// Resulting tick (equals `target_tick`).
    pub tick: Tick,
    /// Restored `BLAKE3` state hash hex.
    pub hash: String,
    /// Checkpoint tick restored prior to deterministic forward replay.
    pub restored_from_checkpoint: Tick,
    /// Number of ticks replayed forward from the checkpoint.
    pub replayed_ticks: u64,
}

/// Wire enum selecting `world.diff` formatting mode (`display` or `strict`).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DiffModeWire {
    /// Rounded 3-decimal display formatting for compact LLM reading.
    Display,
    /// Exact float formatting with IEEE-754 hex bit patterns.
    Strict,
}

/// Params for `world.diff`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldDiffParams {
    /// Target session identifier.
    pub world_id: String,
    /// Earlier tick.
    pub tick_a: Tick,
    /// Later tick.
    pub tick_b: Tick,
    /// Display (3-decimal rounded) vs strict (exact + IEEE-754 hex bits).
    #[serde(default = "default_diff_mode")]
    pub mode: DiffModeWire,
    /// Maximum modified entries emitted before truncating.
    #[serde(default = "default_diff_max_entries")]
    pub max_entries: usize,
}

const fn default_diff_mode() -> DiffModeWire {
    DiffModeWire::Display
}

const fn default_diff_max_entries() -> usize {
    128
}

/// Result for `world.diff`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldDiffResult {
    /// Structural ECS diff payload.
    pub diff: Value,
}

/// Params for `world.snapshot`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldSnapshotParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional artifact path (validated inside project root when provided).
    #[serde(default)]
    pub artifact_path: Option<String>,
}

/// Result for `world.snapshot`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldSnapshotResult {
    /// Snapshot tick.
    pub tick: Tick,
    /// Canonical `BLAKE3` state hash hex.
    pub hash: String,
    /// ECS `schema_hash` hex.
    pub schema_hash: String,
    /// Serialized snapshot byte count.
    pub bytes: usize,
    /// Artifact path if written.
    pub artifact_path: Option<String>,
}

// ---------------------------------------------------------------------------
// entity.*
// ---------------------------------------------------------------------------

/// Params for `entity.spawn`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySpawnParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional prefab reference tag to attach.
    #[serde(default)]
    pub prefab: Option<String>,
    /// Map of canonical component name -> JSON value override.
    #[serde(default)]
    pub components: BTreeMap<String, Value>,
}

/// Result for `entity.spawn`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySpawnResult {
    /// Newly allocated entity ID.
    pub entity_id: EntityId,
    /// Updated world `BLAKE3` hash hex.
    pub hash: String,
}

/// Params for `entity.despawn`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityDespawnParams {
    /// Target session identifier.
    pub world_id: String,
    /// Entity to despawn.
    pub entity_id: EntityId,
}

/// Result for `entity.despawn`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityDespawnResult {
    /// Despawned entity ID.
    pub entity_id: EntityId,
    /// Updated world `BLAKE3` hash hex.
    pub hash: String,
}

/// Params for `entity.query`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityQueryParams {
    /// Target session identifier.
    pub world_id: String,
    /// Required canonical component names.
    #[serde(default)]
    pub components: Vec<String>,
    /// Required tag strings (`core.tags`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Pagination parameters.
    #[serde(default)]
    pub page: PageParams,
}

/// Summary row returned inside `entity.query`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySummary {
    /// Entity identifier.
    pub entity_id: EntityId,
    /// Optional prefab reference ID.
    pub prefab: Option<String>,
    /// Sorted component names present on the entity.
    pub component_names: Vec<String>,
}

/// Result for `entity.query`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityQueryResult {
    /// Paginated, ID-sorted entity summaries.
    pub page: Page<EntitySummary>,
}

/// Params for `entity.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityInspectParams {
    /// Target session identifier.
    pub world_id: String,
    /// Entity identifier to inspect.
    pub entity_id: EntityId,
}

/// Result for `entity.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityInspectResult {
    /// Entity identifier.
    pub entity_id: EntityId,
    /// Optional prefab ID.
    pub prefab: Option<String>,
    /// Canonical JSON representation of each component present on the entity.
    pub components: BTreeMap<String, Value>,
}

/// Params for `entity.patch_component`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityPatchComponentParams {
    /// Target session identifier.
    pub world_id: String,
    /// Target entity identifier.
    pub entity_id: EntityId,
    /// Canonical component name (e.g., `"combat.health"`).
    pub component: String,
    /// JSON merge patch validated against the component's JSON Schema 2020-12.
    pub patch: Value,
}

/// Result for `entity.patch_component`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityPatchComponentResult {
    /// Target entity identifier.
    pub entity_id: EntityId,
    /// Canonical component name.
    pub component: String,
    /// Previous component JSON value.
    pub previous: Value,
    /// New canonicalized component JSON value.
    pub current: Value,
    /// Updated world `BLAKE3` hash hex.
    pub hash: String,
}
