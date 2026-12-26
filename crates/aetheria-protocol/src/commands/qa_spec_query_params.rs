//! Parameter and result types for `qa.audit`, `spec.diff`, and `world.query_filtered`.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default line-of-code threshold for `qa.audit`.
pub const DEFAULT_QA_MAX_LOC: usize = 600;

/// Default result cap for `world.query_filtered`.
pub const DEFAULT_WORLD_QUERY_LIMIT: usize = 64;

/// Hard maximum result cap for `world.query_filtered`.
pub const MAX_WORLD_QUERY_LIMIT: usize = 256;

// ---------------------------------------------------------------------------
// qa.audit
// ---------------------------------------------------------------------------

/// Params for `qa.audit`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QaAuditParams {
    /// Repository root directory to audit (defaults to `"."`).
    #[serde(default)]
    pub root_path: Option<String>,
    /// Maximum allowed lines of code per production source file (defaults to `600`).
    #[serde(default)]
    pub max_loc: Option<usize>,
}

/// Production source file exceeding the configured line-count limit.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QaFileViolation {
    /// Normalized repository-relative source path.
    pub path: String,
    /// Owning crate name (or `"viewer"`).
    pub crate_name: String,
    /// Actual line count.
    pub loc: usize,
    /// Configured maximum line count.
    pub limit: usize,
}

/// Crate dependency boundary violation inside a deterministic simulation crate.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QaBoundaryViolation {
    /// Simulation crate name violating the boundary rule.
    pub crate_name: String,
    /// Forbidden dependency declared in its `Cargo.toml`.
    pub forbidden_dep: String,
}

/// Result for `qa.audit`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QaAuditResult {
    /// `true` iff zero LOC violations, zero boundary violations, and zero unused workspace deps.
    pub ok: bool,
    /// Total production source files audited across `crates/*/src` and `viewer/src`.
    pub total_prod_files: usize,
    /// Production files strictly exceeding `max_loc`, sorted by `(-loc, path)`.
    pub files_over_limit: Vec<QaFileViolation>,
    /// Forbidden simulation crate dependencies, sorted by `(crate_name, forbidden_dep)`.
    pub boundary_violations: Vec<QaBoundaryViolation>,
    /// Workspace dependencies not referenced by any member crate, sorted ascending.
    pub unused_workspace_deps: Vec<String>,
}

// ---------------------------------------------------------------------------
// spec.diff
// ---------------------------------------------------------------------------

/// Params for `spec.diff`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecDiffParams {
    /// Baseline TOML file map (`path -> content`).
    #[serde(default)]
    pub before: BTreeMap<String, String>,
    /// Candidate TOML file map (`path -> content`).
    #[serde(default)]
    pub after: BTreeMap<String, String>,
    /// Optional directory path loaded as the baseline TOML file map.
    #[serde(default)]
    pub before_dir: Option<String>,
    /// Optional directory path loaded as the candidate TOML file map.
    #[serde(default)]
    pub after_dir: Option<String>,
}

// ---------------------------------------------------------------------------
// world.query_filtered
// ---------------------------------------------------------------------------

/// Composable read-only filter DSL for `world.query_filtered`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldQueryFilter {
    /// Canonical component names that must ALL be present on matched entities.
    #[serde(default)]
    pub required_components: Vec<String>,
    /// Canonical component names that must ALL be absent from matched entities.
    #[serde(default)]
    pub excluded_components: Vec<String>,
    /// Optional single semantic tag (`core.tags`) required on matched entities.
    #[serde(default)]
    pub tag: Option<String>,
    /// Optional 2D spatial filter center `[x, y]` (must be paired with `radius`).
    #[serde(default)]
    pub center: Option<[f32; 2]>,
    /// Optional inclusive 2D spatial filter radius (must be paired with `center`).
    #[serde(default)]
    pub radius: Option<f32>,
    /// Optional inclusive minimum `combat.health.hp_bp`.
    #[serde(default)]
    pub min_hp: Option<i64>,
    /// Optional inclusive maximum `combat.health.hp_bp`.
    #[serde(default)]
    pub max_hp: Option<i64>,
    /// Maximum returned entity views (default `64`, hard cap `256`).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Params for `world.query_filtered`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldQueryFilteredParams {
    /// Target loaded session identifier.
    pub world_id: String,
    /// Composable entity filter predicate.
    #[serde(default)]
    pub filter: WorldQueryFilter,
}

/// Compact filtered entity record returned by `world.query_filtered`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FilteredEntityView {
    /// Authoritative entity identifier.
    pub entity_id: EntityId,
    /// Source prefab ID (`core.prefab_ref`), if present.
    pub prefab: Option<String>,
    /// World position `[x, y]` (`core.transform2d`), if present.
    pub position: Option<[f32; 2]>,
    /// Current HP in basis points (`combat.health`), if present.
    pub hp_bp: Option<i64>,
    /// Maximum HP in basis points (`combat.health`), if present.
    pub max_hp_bp: Option<i64>,
    /// Sorted semantic tags (`core.tags`).
    pub tags: Vec<String>,
    /// Sorted canonical component names present on this entity.
    pub components: Vec<String>,
}

/// Result for `world.query_filtered`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldQueryFilteredResult {
    /// Current simulation tick.
    pub tick: u64,
    /// Total number of alive entities matching `filter` before `limit` truncation.
    pub total_matched: usize,
    /// `true` when `total_matched > entities.len()`.
    pub truncated: bool,
    /// Matched entity views sorted strictly ascending by `EntityId`.
    pub entities: Vec<FilteredEntityView>,
}
