//! Parameter and result types for `perceive.graph` and `verify.auto_repair`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// perceive.graph
// ---------------------------------------------------------------------------

/// Params for `perceive.graph`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveGraphParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional token budget override (defaults to `SemanticWorldGraphConfig::default`).
    #[serde(default)]
    pub max_tokens: Option<usize>,
    /// Optional proximity edge radius override in world units.
    #[serde(default)]
    pub proximity_radius: Option<f32>,
    /// Optional line-of-sight edge radius override in world units.
    #[serde(default)]
    pub los_radius: Option<f32>,
    /// Optional proximity neighbor cap override per node.
    #[serde(default)]
    pub max_proximity_neighbors: Option<usize>,
    /// Optional global edge cap override.
    #[serde(default)]
    pub max_edges: Option<usize>,
    /// Optional reachability grid cell size override in world units.
    #[serde(default)]
    pub reachability_cell_size: Option<f32>,
    /// Optional reachability grid cell cap override.
    #[serde(default)]
    pub max_reachability_cells: Option<usize>,
}

/// Result for `perceive.graph`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveGraphResult {
    /// Serialized `aetheria_perception::SemanticWorldGraph` JSON.
    pub graph: Value,
}

// ---------------------------------------------------------------------------
// verify.auto_repair
// ---------------------------------------------------------------------------

/// Params for `verify.auto_repair`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyAutoRepairParams {
    /// Target session identifier.
    pub world_id: String,
    /// When `true`, commit the selected passing repair to the session world.
    #[serde(default)]
    pub apply: bool,
    /// Include static level reachability in proposal generation and preflight.
    #[serde(default = "default_include_reachability")]
    pub include_reachability: bool,
    /// Player collider diameter in world units (`12.0` default).
    #[serde(default = "default_player_diameter")]
    pub player_diameter: f32,
    /// Optional max proposals per distinct violation issue override.
    #[serde(default)]
    pub max_proposals_per_issue: Option<usize>,
    /// Optional max total proposals override.
    #[serde(default)]
    pub max_total_proposals: Option<usize>,
}

const fn default_include_reachability() -> bool {
    true
}

const fn default_player_diameter() -> f32 {
    12.0
}

/// Result for `verify.auto_repair`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyAutoRepairResult {
    /// Serialized `aetheria_verify::AutoRepairReport` JSON.
    pub report: Value,
    /// `true` iff a selected repair was committed to the session world.
    pub applied: bool,
    /// Canonical state hash before repair.
    pub hash_before: String,
    /// Canonical state hash after the command (unchanged for dry-run).
    pub hash_after: String,
}
