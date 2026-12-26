//! Public report, configuration, and issue types for level reachability verification.

use crate::error::VerifyError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default hard ceiling on expanded `(region, key_mask, switch_mask)` BFS states.
pub const DEFAULT_MAX_EXPANDED_STATES: usize = 50_000;

/// Maximum distinct keys or switches supported by the 64-bit Horizon 1 bitmask.
pub const MAX_BITMASK_ITEMS: usize = 64;

/// Corridor width violation detected by Minkowski clearance checking.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClearanceIssue {
    /// Tile X coordinate of the narrow bottleneck.
    pub x: u32,
    /// Tile Y coordinate of the narrow bottleneck.
    pub y: u32,
    /// Measured corridor width in world units.
    pub measured_width: f32,
    /// Required minimum clearance width (`player_diameter * player_clearance_margin`).
    pub required_width: f32,
    /// Human-readable explanation.
    pub detail: String,
}

/// Structural reachability or progression softlock issue.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SoftlockIssue {
    /// Affected abstract region ID (`usize::MAX` if no region found).
    pub region_id: usize,
    /// Canonical issue kind (`"unreachable_exit"`, `"unreachable_target"`, `"self_locking_key"`, `"dead_end_softlock"`).
    pub kind: String,
    /// Human-readable explanation.
    pub detail: String,
}

/// Result produced by [`crate::reachability::solve_level_reachability`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReachabilityReport {
    /// `true` when the exit and all mandatory objectives are reachable with no softlocks.
    pub reachable: bool,
    /// Shortest region ID path from entry to exit (empty when unreachable).
    pub solution_path: Vec<usize>,
    /// Unreachable target labels (e.g., exit or objective IDs).
    pub unreached_targets: Vec<String>,
    /// Detected progression/softlock issues.
    pub softlocks: Vec<SoftlockIssue>,
    /// Detected corridor clearance violations.
    pub clearance_issues: Vec<ClearanceIssue>,
    /// Number of BFS states expanded.
    pub expanded_states: usize,
    /// Total number of compressed walkable regions.
    pub region_count: usize,
}

fn default_true() -> bool {
    true
}

fn default_player_height_tiles() -> u32 {
    1
}

fn default_wall_jump_height_tiles() -> f32 {
    2.5
}

fn default_wall_jump_distance_tiles() -> f32 {
    3.0
}

fn default_max_expanded_states() -> usize {
    DEFAULT_MAX_EXPANDED_STATES
}

/// Directed bridge edge representing a moving platform linking two standable tiles.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
pub struct MovingPlatformLink {
    /// Start stand tile `(col, row)` in Y-down grid coordinates.
    pub from: (u32, u32),
    /// Destination stand tile `(col, row)` in Y-down grid coordinates.
    pub to: (u32, u32),
    /// When `true` (default for oscillating platforms), travel is permitted in both directions.
    #[serde(default = "default_true")]
    pub bidirectional: bool,
}

impl MovingPlatformLink {
    /// Creates a bidirectional moving-platform link between two stand tiles.
    #[must_use]
    pub const fn bidirectional(from: (u32, u32), to: (u32, u32)) -> Self {
        Self {
            from,
            to,
            bidirectional: true,
        }
    }

    /// Creates a one-way moving-platform link from `from` to `to`.
    #[must_use]
    pub const fn one_way(from: (u32, u32), to: (u32, u32)) -> Self {
        Self {
            from,
            to,
            bidirectional: false,
        }
    }
}

/// Configuration for the static platformer jump-arc solver [`crate::reachability::solve_platformer_reachability`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerReachConfig {
    /// Maximum vertical jump apex in tiles (`> 0.0`, finite).
    pub max_jump_height_tiles: f32,
    /// Maximum flat-ground horizontal jump span in tiles (`> 0.0`, finite).
    pub max_jump_distance_tiles: f32,
    /// Maximum safe vertical fall distance in tiles (`None` allows falling any non-void distance).
    #[serde(default)]
    pub max_safe_drop_tiles: Option<u32>,
    /// Player vertical clearance in tiles required to occupy a stand or pass through air (default `1`).
    #[serde(default = "default_player_height_tiles")]
    pub player_height_tiles: u32,
    /// Allow dropping straight down through `one_way_platform` / `one_way:up` ledges.
    #[serde(default = "default_true")]
    pub allow_one_way_drop: bool,
    /// Allow wall-jump climb transitions bouncing off adjacent solid vertical walls.
    #[serde(default)]
    pub allow_wall_jump: bool,
    /// Maximum vertical climb height of a single wall-jump kick in tiles.
    #[serde(default = "default_wall_jump_height_tiles")]
    pub wall_jump_height_tiles: f32,
    /// Maximum horizontal reach of a single wall-jump kick in tiles.
    #[serde(default = "default_wall_jump_distance_tiles")]
    pub wall_jump_distance_tiles: f32,
    /// Explicit moving-platform bridge links connecting standable tiles.
    #[serde(default)]
    pub moving_platform_links: Vec<MovingPlatformLink>,
    /// Hard ceiling on expanded `(stand, key_mask, switch_mask)` BFS states.
    #[serde(default = "default_max_expanded_states")]
    pub max_expanded_states: usize,
    /// When `true`, all collectible shards/objectives must be reachable for `reachable == true`.
    #[serde(default = "default_true")]
    pub require_all_shards: bool,
}

impl Default for PlatformerReachConfig {
    fn default() -> Self {
        Self {
            max_jump_height_tiles: 3.0,
            max_jump_distance_tiles: 5.0,
            max_safe_drop_tiles: None,
            player_height_tiles: default_player_height_tiles(),
            allow_one_way_drop: true,
            allow_wall_jump: false,
            wall_jump_height_tiles: default_wall_jump_height_tiles(),
            wall_jump_distance_tiles: default_wall_jump_distance_tiles(),
            moving_platform_links: Vec::new(),
            max_expanded_states: DEFAULT_MAX_EXPANDED_STATES,
            require_all_shards: true,
        }
    }
}

impl PlatformerReachConfig {
    /// Builds a config from world-space jump envelope metrics (e.g. `PlatformerConfig::max_jump_height`
    /// and `PlatformerConfig::max_jump_distance`) divided by `tile_size`.
    pub fn from_world_envelope(
        max_jump_height_world: f32,
        max_jump_distance_world: f32,
        tile_size: u32,
    ) -> Result<Self, VerifyError> {
        if tile_size == 0 {
            return Err(VerifyError::InvalidArgs(
                "tile_size must be > 0".to_string(),
            ));
        }
        let s = tile_size as f32;
        if !max_jump_height_world.is_finite() || max_jump_height_world <= 0.0 {
            return Err(VerifyError::InvalidArgs(format!(
                "max_jump_height_world must be finite and > 0, got {max_jump_height_world}"
            )));
        }
        if !max_jump_distance_world.is_finite() || max_jump_distance_world <= 0.0 {
            return Err(VerifyError::InvalidArgs(format!(
                "max_jump_distance_world must be finite and > 0, got {max_jump_distance_world}"
            )));
        }
        Ok(Self {
            max_jump_height_tiles: max_jump_height_world / s,
            max_jump_distance_tiles: max_jump_distance_world / s,
            ..Self::default()
        })
    }
}

/// Kind of directed transition edge in the platformer stand graph.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PlatformerEdgeKind {
    /// Horizontal step between adjacent stand tiles at the same elevation.
    Walk,
    /// Gravity fall onto a lower stand tile from an adjacent ledge.
    Fall,
    /// Intentional drop-through straight down through a one-way ledge.
    DropThrough,
    /// Parabolic jump arc within the configured height/distance envelope.
    Jump,
    /// Wall-jump climb edge bouncing off an adjacent solid vertical wall.
    WallJump,
    /// Explicit moving-platform bridge connecting two stand tiles.
    MovingPlatform,
}

/// Result produced by [`crate::reachability::solve_platformer_reachability`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerReachReport {
    /// `true` when the exit and all required shards/objectives are reachable with no softlocks.
    pub reachable: bool,
    /// Shortest stand tile path `[(col, row), ...]` from entry to exit (empty when unreachable).
    pub solution_path: Vec<(u32, u32)>,
    /// Edge kinds traversed along `solution_path` (`solution_path.len().saturating_sub(1)`).
    pub solution_edges: Vec<PlatformerEdgeKind>,
    /// Unreachable target labels (exit, shards, or objectives).
    pub unreached_targets: Vec<String>,
    /// Detected progression/softlock issues.
    pub softlocks: Vec<SoftlockIssue>,
    /// Total number of derived standable floor tiles.
    pub stand_count: usize,
    /// Total number of directed graph edges constructed.
    pub edge_count: usize,
    /// Number of BFS states expanded.
    pub expanded_states: usize,
}
