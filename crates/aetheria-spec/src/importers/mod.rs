//! Deterministic LDtk (`.ldtk`) and Tiled JSON (`.tmj`) level importers.
//!
//! Parses standard JSON level structures via `serde_json` and compiles them into
//! Aetheria [`LevelFile`] + [`CompiledLevel`] bundles along with entity spawns,
//! collision masks, and parallax layer metadata. Enforces `ERR_PATH_ESCAPE` on all
//! referenced relative paths and strict grid/entity bounds validation.

mod common;
mod ldtk;
mod tiled;
mod types;

pub use ldtk::{import_ldtk_level, import_ldtk_project};
pub use tiled::import_tiled_tmj;
pub use types::{
    ImportError, ImportOptions, ImportSourceFormat, ImportedEntitySpawn, ImportedLevelBundle,
    ImportedParallaxLayer, MAX_IMPORT_CELLS, MAX_IMPORT_GRID_DIM, MAX_TILED_GROUP_DEPTH,
};
