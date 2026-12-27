//! TOML spec/prefab/table compiler, ASCII/RLE tilemap parser, and JSON Schema validator.
//!
//! All entrypoints accept in-memory `&str` / `BTreeMap<String, String>` file contents so
//! `aetheria-spec` stays pure, deterministic, and `wasm32-unknown-unknown` portable.

pub mod asset_pack;
pub mod asset_server;
pub mod assets;
pub mod autotile;
pub mod compiler;
pub mod diagnostic;
pub mod guardrails;
pub mod hot_reload;
pub mod importers;
pub mod ingest;
pub mod input_map;
pub mod invariants;
pub mod levels;
pub mod manifest;
pub mod material;
pub mod prefabs;
pub mod sprites;
pub mod tables;
pub mod wfc;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_guardrails;
#[cfg(test)]
mod tests_h4;
#[cfg(test)]
mod tests_importers;
#[cfg(test)]
mod tests_ingest;

pub use asset_pack::{
    ASSET_PACK_FLAGS, ASSET_PACK_FORMAT_VERSION, ASSET_PACK_MAGIC, AssetHandle, AssetPack,
    AssetPackEntry, AssetPackError, AssetSource, MAX_ASSET_KIND_LEN, MAX_ASSET_PATH_LEN,
    MAX_PACK_ENTRIES,
};
pub use asset_server::{AssetReloadReport, AssetServer, AssetServerStats, ResolvedAsset};
pub use assets::{
    AssetEntry, AssetManifest, PaletteDef, validate_asset_manifest, verify_asset_bytes,
};
pub use autotile::{
    AutoTileMode, BIT4_E, BIT4_N, BIT4_S, BIT4_W, BIT8_E, BIT8_N, BIT8_NE, BIT8_NW, BIT8_S,
    BIT8_SE, BIT8_SW, BIT8_W, BLOB_47_CANONICAL_MASKS, LevelAutotileMap, blob_8bit_to_tile_index,
    compile_level_with_autotiles, gate_blob_8bit_mask, is_default_autotile_tag,
    resolve_autotile_4bit, resolve_autotile_8bit_index, resolve_autotile_8bit_mask,
    resolve_level_autotiles, resolve_level_autotiles_with,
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
pub use hot_reload::{SpecDiffEntry, SpecDiffKind, SpecDiffReport, SpecHotReloader};
pub use importers::{
    ImportError, ImportOptions, ImportSourceFormat, ImportedEntitySpawn, ImportedLevelBundle,
    ImportedParallaxLayer, MAX_IMPORT_CELLS, MAX_IMPORT_GRID_DIM, MAX_TILED_GROUP_DEPTH,
    import_ldtk_level, import_ldtk_project, import_tiled_tmj,
};
pub use ingest::{
    AudioNormMode, AudioStats, DitherMode, FrameCollider, FrameSlice, IngestConfig, IngestError,
    IngestInputFile, IngestOutput, LabColor, NormalHeightMode, PaletteCheckStats, PaletteMode,
    ProcessedAsset, SpriteNormalLink, TrimmedSheet, WavData, alpha_trim_and_slice,
    check_or_quantize_palette, cie76_delta_e, cie76_delta_e_sq, decode_wav, encode_png_rgba,
    encode_wav_pcm16, extract_frame_colliders, ingest_assets, process_wav, rgb_to_lab,
    synthesize_normal_map,
};
#[cfg(not(target_arch = "wasm32"))]
pub use ingest::{canonicalize_under_root, commit_ingest_outputs_atomic, write_file_atomic};
pub use input_map::{
    InputActionDef, InputActionMapSpec, MAX_ACTION_BITS, SUPPORTED_INPUT_MAP_VERSION,
    parse_input_action_map, validate_input_action_map,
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
pub use material::{
    MATERIAL_HASH_DOMAIN, MAX_MATERIAL_ID_LEN, MAX_SHADER_REF_LEN, MaterialAsset,
    MaterialBlendMode, MaterialError, MaterialFile, MaterialRenderFlags,
    SHADER_UNIFORM_ALIGNMENT_BYTES, SHADER_UNIFORM_LANES, ShaderUniformBlock, ShaderUniformValue,
    parse_material_toml, parse_materials_toml,
};
pub use prefabs::{
    CompiledPrefab, MAX_PREFAB_INHERITANCE_DEPTH, PrefabDef, PrefabFile, PrefabInheritanceError,
    resolve_prefab_inheritance,
};
pub use sprites::{
    AnimationClipDef, SpriteDef, SpriteSheetSpec, canonicalize_sprite_sheet, parse_sprite_sheet,
    validate_sprite_sheet,
};
pub use tables::{
    EnemyDef, EnemyTableFile, LootEntry, LootTableDef, LootTableFile, WeaponDef, WeaponPattern,
    WeaponTableFile,
};
pub use wfc::{Wfc2D, Wfc2DConfig, Wfc2DOutput, WfcError, WfcTileRule};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-spec"
}
