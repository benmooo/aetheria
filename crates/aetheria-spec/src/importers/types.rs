use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::levels::{CompiledLevel, LevelConnection, LevelFile};

/// Maximum imported level dimension along either axis (tiles).
pub const MAX_IMPORT_GRID_DIM: u32 = 4096;
/// Maximum total imported cell count (`width * height`).
pub const MAX_IMPORT_CELLS: u64 = 1_048_576;
/// Maximum nested Tiled group layer depth.
pub const MAX_TILED_GROUP_DEPTH: usize = 16;

/// Source format of an imported level bundle.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceFormat {
    /// LDtk JSON project / level (`.ldtk`).
    Ldtk,
    /// Tiled JSON map (`.tmj`).
    Tiled,
}

/// Errors emitted by the LDtk and Tiled level importers.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ImportError {
    /// A referenced external/image/tileset path attempted path traversal or used an absolute path.
    #[error("ERR_PATH_ESCAPE: unsafe path `{path}` in {context}")]
    PathEscape {
        /// Offending path string.
        path: String,
        /// Location/field where the path appeared.
        context: String,
    },
    /// Invalid JSON syntax or missing required schema fields.
    #[error("ERR_IMPORT_PARSE: {0}")]
    Parse(String),
    /// Requested level identifier was not found in the imported project.
    #[error("ERR_IMPORT_MISSING_LEVEL: level `{0}` not found")]
    MissingLevel(String),
    /// Grid dimensions, tile sizes, or entity coordinates violated safety bounds.
    #[error("ERR_IMPORT_BOUNDS: {0}")]
    Bounds(String),
    /// Imported level failed Aetheria `compile_level` validation.
    #[error("ERR_IMPORT_VALIDATION: {0}")]
    Validation(String),
}

impl ImportError {
    /// Returns the canonical `ERR_*` protocol code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::PathEscape { .. } => "ERR_PATH_ESCAPE",
            Self::Parse(_) => "ERR_IMPORT_PARSE",
            Self::MissingLevel(_) => "ERR_IMPORT_MISSING_LEVEL",
            Self::Bounds(_) => "ERR_IMPORT_BOUNDS",
            Self::Validation(_) => "ERR_IMPORT_VALIDATION",
        }
    }
}

/// Options controlling how LDtk/Tiled layers and tags compile into Aetheria levels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImportOptions {
    /// Visual theme name written to `[level].theme`.
    pub theme: String,
    /// Named entry spawn marker written to `[level].entry`.
    pub entry_name: String,
    /// Named exit marker written to `[level].exit`.
    pub exit_name: String,
    /// Minimum player clearance margin written to `[level].player_clearance_margin`.
    pub player_clearance_margin: f32,
    /// Semantic tag used for empty/air cells.
    pub default_empty_tag: String,
    /// Semantic tag used for solid collision cells.
    pub default_solid_tag: String,
    /// Optional explicit LDtk IntGrid value -> semantic tile tag overrides.
    pub intgrid_tag_map: BTreeMap<i64, String>,
    /// Optional explicit Tiled GID (1-based, flags stripped) -> semantic tile tag overrides.
    pub tiled_gid_tag_map: BTreeMap<u32, String>,
    /// Optional cross-level door connections attached to the compiled level.
    pub connections: Vec<LevelConnection>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        let mut intgrid_tag_map = BTreeMap::new();
        intgrid_tag_map.insert(1, "wall_solid".to_string());
        intgrid_tag_map.insert(2, "one_way_platform".to_string());
        intgrid_tag_map.insert(3, "spike_hazard".to_string());
        Self {
            theme: "imported".to_string(),
            entry_name: "spawn_main".to_string(),
            exit_name: "door_exit".to_string(),
            player_clearance_margin: 1.0,
            default_empty_tag: "air".to_string(),
            default_solid_tag: "wall_solid".to_string(),
            intgrid_tag_map,
            tiled_gid_tag_map: BTreeMap::new(),
            connections: Vec::new(),
        }
    }
}

/// Entity spawn record extracted from LDtk `Entities` or Tiled `objectgroup` layers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImportedEntitySpawn {
    /// Source entity/object identifier.
    pub id: String,
    /// Normalized semantic spawn tag (e.g., `"spawn:player"`, `"spawn:slime_basic"`).
    pub kind: String,
    /// Tile column (Y-down, `0..width`).
    pub col: u32,
    /// Tile row (Y-down, `0..height`).
    pub row: u32,
    /// Original world-space X coordinate (canonicalized finite `f32`).
    pub world_x: f32,
    /// Original world-space Y coordinate (canonicalized finite `f32`).
    pub world_y: f32,
    /// Deterministic sorted custom property key/value pairs.
    pub properties: BTreeMap<String, String>,
}

/// Parallax / backdrop layer metadata preserved during import.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImportedParallaxLayer {
    /// Source layer name.
    pub name: String,
    /// Horizontal camera scroll factor (`0.0` = fixed screen, `1.0` = world-locked).
    pub parallax_x: f32,
    /// Vertical camera scroll factor (`0.0` = fixed screen, `1.0` = world-locked).
    pub parallax_y: f32,
    /// Horizontal offset in pixels/world units.
    pub offset_x: f32,
    /// Vertical offset in pixels/world units.
    pub offset_y: f32,
    /// Layer opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Safe relative image/tileset path, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    /// Repeat horizontally across viewport.
    pub repeat_x: bool,
    /// Repeat vertically across viewport.
    pub repeat_y: bool,
}

/// Complete output of importing an LDtk or Tiled level.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedLevelBundle {
    /// Source format (`ldtk` or `tiled`).
    pub source_format: ImportSourceFormat,
    /// Synthesized Aetheria [`LevelFile`] with canonical ASCII legend and layout.
    pub level_file: LevelFile,
    /// Validated compiled Y-down rectangular level grid.
    pub compiled: CompiledLevel,
    /// Extracted entity spawns sorted by `(row, col, kind, id)`.
    pub spawns: Vec<ImportedEntitySpawn>,
    /// Row-major solid collision mask (`width * height`).
    pub collision_mask: Vec<bool>,
    /// Preserved parallax layer metadata in back-to-front draw order.
    pub parallax_layers: Vec<ImportedParallaxLayer>,
    /// Deterministic TOML source representing `level_file`.
    pub level_toml: String,
}
