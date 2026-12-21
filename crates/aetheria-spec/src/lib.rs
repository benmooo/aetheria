//! TOML spec/prefab/table compiler, ASCII/RLE tilemap parser, and JSON Schema validator.
//!
//! All entrypoints accept in-memory `&str` / `BTreeMap<String, String>` file contents so
//! `aetheria-spec` stays pure, deterministic, and `wasm32-unknown-unknown` portable.

pub mod assets;
pub mod compiler;
pub mod diagnostic;
pub mod guardrails;
pub mod invariants;
pub mod levels;
pub mod manifest;
pub mod prefabs;
pub mod tables;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_guardrails;

pub use assets::{
    AssetEntry, AssetManifest, PaletteDef, validate_asset_manifest, verify_asset_bytes,
};
pub use compiler::{CompiledProject, SPEC_HASH_DOMAIN, compile_project, compute_spec_hash};
pub use diagnostic::{
    Diagnostic, DiagnosticSeverity, SpecError, ValidationReport, find_line_col,
    is_safe_relative_path, offset_to_line_col, toml_error_to_diagnostic,
};
pub use guardrails::{
    AutoAabb, AutoCollider, GuardrailConfig, GuardrailReport, IntPoint, Rgb8, RgbaImage,
    check_palette_coherence, decode_png_rgba, generate_auto_collider, run_content_guardrails,
};
pub use invariants::{InvariantDef, InvariantFile, KNOWN_INVARIANT_KINDS};
pub use levels::{
    CompiledLevel, LevelConnection, LevelEncoding, LevelFile, LevelHeader, compile_level,
    decode_rle_row,
};
pub use manifest::{
    ALLOWED_SCRIPT_CAPABILITIES, GameManifest, ProjectBudgets, ProjectInfo, ProjectPaths,
    SUPPORTED_FORMAT_VERSION, ScriptEntry, SimulationConfig, validate_manifest,
};
pub use prefabs::{CompiledPrefab, MAX_PREFAB_INHERITANCE_DEPTH, PrefabDef, PrefabFile};
pub use tables::{
    EnemyDef, EnemyTableFile, LootEntry, LootTableDef, LootTableFile, WeaponDef, WeaponPattern,
    WeaponTableFile,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-spec"
}
