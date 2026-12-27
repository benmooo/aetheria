//! Parameter and result types for `pcg.generate`.

use aetheria_gameplay::bsp_dungeon::{BspCorridor, BspRoom};
use aetheria_spec::wfc::WfcTileRule;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const fn default_pcg_width() -> u32 {
    32
}

const fn default_pcg_height() -> u32 {
    24
}

const fn default_verify_reachability() -> bool {
    true
}

/// Params for `pcg.generate`.
///
/// Supports deterministic 2D Wave Function Collapse (`"wfc_2d"`/`"wfc"`) and
/// binary space partitioning dungeons (`"bsp_dungeon"`/`"bsp"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PcgGenerateParams {
    /// Generator algorithm (`"wfc_2d"`/`"wfc"` or `"bsp_dungeon"`/`"bsp"`).
    pub algorithm: String,
    /// Deterministic PRNG seed (default `0`).
    #[serde(default)]
    pub seed: u64,
    /// Grid width in cells/tiles (default `32`).
    #[serde(default = "default_pcg_width")]
    pub width: u32,
    /// Grid height in cells/tiles (default `24`).
    #[serde(default = "default_pcg_height")]
    pub height: u32,
    /// Optional WFC boundary tile name forced on every border cell.
    #[serde(default)]
    pub boundary: Option<String>,
    /// Optional WFC maximum backtrack budget (defaults to generator default `256`).
    #[serde(default)]
    pub max_backtracks: Option<u32>,
    /// Required non-empty WFC tile rules.
    #[serde(default)]
    pub rules: Option<Vec<WfcTileRule>>,
    /// Optional BSP minimum leaf edge length.
    #[serde(default)]
    pub min_leaf_size: Option<u32>,
    /// Optional BSP maximum recursion depth.
    #[serde(default)]
    pub max_depth: Option<u32>,
    /// Optional BSP room margin around leaf borders.
    #[serde(default)]
    pub room_margin: Option<u32>,
    /// Optional BSP minimum room width and height.
    #[serde(default)]
    pub min_room_size: Option<u32>,
    /// Run 4-neighbor BFS reachability verification over walkable cells (default `true`).
    #[serde(default = "default_verify_reachability")]
    pub verify_reachability: bool,
}

/// 4-neighbor walkability reachability summary for a generated grid.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PcgReachability {
    /// `true` when BFS reachability analysis was executed.
    pub checked: bool,
    /// `true` when all walkable tiles are connected and entry can reach exit.
    pub reachable: bool,
    /// Total number of walkable tiles in the grid.
    pub walkable_tiles: u32,
    /// Number of walkable tiles reachable from `entry`.
    pub reachable_tiles: u32,
    /// `true` when `entry` can reach `exit`.
    pub entry_reachable_exit: bool,
    /// Number of walkable tiles outside the entry-connected component.
    pub isolated_walkable_tiles: u32,
}

/// Generator metadata echoed in [`PcgGenerateResult`].
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PcgGenerationMetadata {
    /// WFC backtracks performed (`0` for BSP).
    pub backtracks: u32,
    /// WFC assignment iterations performed (`0` for BSP).
    pub iterations: u32,
    /// Number of BSP rooms (`0` for WFC).
    pub room_count: usize,
    /// Number of BSP corridors (`0` for WFC).
    pub corridor_count: usize,
}

/// Result for `pcg.generate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PcgGenerateResult {
    /// Canonical algorithm identifier that executed (`"wfc_2d"` or `"bsp_dungeon"`).
    pub algorithm: String,
    /// Deterministic seed used.
    pub seed: u64,
    /// Grid width in cells/tiles.
    pub width: u32,
    /// Grid height in cells/tiles.
    pub height: u32,
    /// Row-major tile grid (WFC tile names or `"wall"`/`"floor"`/`"corridor"`/`"door"`).
    pub tiles: Vec<String>,
    /// Row-major walkability mask matching `tiles`.
    pub walkable: Vec<bool>,
    /// Whether generation completed successfully.
    pub solved: bool,
    /// BSP rooms sorted canonically (empty for WFC).
    pub rooms: Vec<BspRoom>,
    /// BSP corridors connecting sibling subtrees (empty for WFC).
    pub corridors: Vec<BspCorridor>,
    /// Optional entry cell `[x, y]`.
    pub entry: Option<[u32; 2]>,
    /// Optional exit cell `[x, y]`.
    pub exit: Option<[u32; 2]>,
    /// BFS reachability verification summary.
    pub reachability: PcgReachability,
    /// Deterministic generator content hash.
    pub hash: String,
    /// Generator statistics.
    pub metadata: PcgGenerationMetadata,
}
