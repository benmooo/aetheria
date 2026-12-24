//! Deterministic LDtk (`.ldtk`) and Tiled JSON (`.tmj`) level importers.
//!
//! Parses standard JSON level structures via `serde_json` and compiles them into
//! Aetheria [`LevelFile`] + [`CompiledLevel`] bundles along with entity spawns,
//! collision masks, and parallax layer metadata. Enforces `ERR_PATH_ESCAPE` on all
//! referenced relative paths and strict grid/entity bounds validation.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, is_safe_relative_path};
use crate::levels::{CompiledLevel, LevelConnection, LevelEncoding, LevelFile, LevelHeader, compile_level};

/// Maximum imported level dimension along either axis (tiles).
pub const MAX_IMPORT_GRID_DIM: u32 = 4096;
/// Maximum total imported cell count (`width * height`).
pub const MAX_IMPORT_CELLS: u64 = 1_048_576;
/// Maximum nested Tiled group layer depth.
pub const MAX_TILED_GROUP_DEPTH: usize = 16;

/// Mask clearing Tiled's horizontal/vertical/diagonal flip bits from a raw GID.
const TILED_GID_FLAG_MASK: u32 = 0x1FFF_FFFF;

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

fn validate_import_path(path: &str, context: &str) -> Result<String, ImportError> {
    if path.contains('\0') || !is_safe_relative_path(path) {
        return Err(ImportError::PathEscape {
            path: path.to_string(),
            context: context.to_string(),
        });
    }
    Ok(path.replace('\\', "/"))
}

fn validate_grid_bounds(width: u32, height: u32, tile_size: u32) -> Result<(), ImportError> {
    if tile_size == 0 {
        return Err(ImportError::Bounds("tile_size must be > 0".to_string()));
    }
    if width == 0 || height == 0 {
        return Err(ImportError::Bounds(format!(
            "level dimensions {width}x{height} must both be > 0"
        )));
    }
    if width > MAX_IMPORT_GRID_DIM || height > MAX_IMPORT_GRID_DIM {
        return Err(ImportError::Bounds(format!(
            "level dimensions {width}x{height} exceed max {MAX_IMPORT_GRID_DIM}"
        )));
    }
    let cells = u64::from(width).saturating_mul(u64::from(height));
    if cells > MAX_IMPORT_CELLS {
        return Err(ImportError::Bounds(format!(
            "level cell count {cells} exceeds max {MAX_IMPORT_CELLS}"
        )));
    }
    Ok(())
}

fn sanitize_finite_f32(v: f64, label: &str) -> Result<f32, ImportError> {
    if !v.is_finite() {
        return Err(ImportError::Bounds(format!(
            "{label} must be finite, got {v}"
        )));
    }
    Ok(canonicalize_f32(v as f32))
}

fn normalize_entity_tag(raw_name: &str) -> String {
    let lower = raw_name.trim().to_ascii_lowercase();
    if lower.starts_with("spawn:") || lower.starts_with("door_") || lower.starts_with("shard:") {
        return lower;
    }
    match lower.as_str() {
        "player" | "player_spawn" | "spawn_player" | "spawnplayer" | "hero" | "start" => {
            "spawn:player".to_string()
        }
        "exit" | "door_exit" | "doorexit" | "goal" | "level_exit" => "door_exit".to_string(),
        _ => {
            let mut slug = String::with_capacity(lower.len());
            for ch in lower.chars() {
                if ch.is_ascii_alphanumeric() {
                    slug.push(ch);
                } else if !slug.ends_with('_') && !slug.is_empty() {
                    slug.push('_');
                }
            }
            let slug = slug.trim_matches('_');
            if slug.is_empty() {
                "spawn:entity".to_string()
            } else {
                format!("spawn:{slug}")
            }
        }
    }
}

fn is_solid_tag(tag: &str) -> bool {
    matches!(tag, "wall_solid" | "wall" | "solid" | "floor_solid")
}

fn property_value_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn preferred_glyph(tag: &str) -> Option<char> {
    match tag {
        "air" | "floor_stone" => Some('.'),
        "wall_solid" => Some('#'),
        "one_way_platform" => Some('='),
        "one_way:up" => Some('-'),
        "spawn:player" => Some('P'),
        "door_exit" => Some('X'),
        "spawn:slime_basic" => Some('E'),
        "spawn:crate_wood" => Some('C'),
        "spawn:key_azure" => Some('K'),
        "spawn:checkpoint_flag" => Some('F'),
        "spike_hazard" => Some('^'),
        "void" => Some('v'),
        _ => None,
    }
}

const FALLBACK_GLYPHS: &str =
    "ABGHIJLMNOQRSTUVWYZa bcdefghijklmnopqrtuwxyz!@$%&*+?;:<>/~";

fn build_legend_and_layout(
    width: u32,
    height: u32,
    tiles: &[String],
) -> Result<(BTreeMap<String, String>, String), ImportError> {
    let mut unique_tags: BTreeSet<&str> = BTreeSet::new();
    for t in tiles {
        unique_tags.insert(t.as_str());
    }

    let mut tag_to_glyph: BTreeMap<String, char> = BTreeMap::new();
    let mut used_glyphs: BTreeSet<char> = BTreeSet::new();

    // First pass: assign preferred human-readable glyphs deterministically.
    for &tag in &unique_tags {
        if let Some(ch) = preferred_glyph(tag)
            && used_glyphs.insert(ch)
        {
            tag_to_glyph.insert(tag.to_string(), ch);
        }
    }

    // Second pass: assign remaining tags deterministically from ASCII palette (no digits/whitespace).
    let palette: Vec<char> = FALLBACK_GLYPHS
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_ascii_digit())
        .collect();
    let mut next_idx = 0usize;
    for &tag in &unique_tags {
        if tag_to_glyph.contains_key(tag) {
            continue;
        }
        let mut assigned = None;
        while next_idx < palette.len() {
            let candidate = palette[next_idx];
            next_idx += 1;
            if used_glyphs.insert(candidate) {
                assigned = Some(candidate);
                break;
            }
        }
        let Some(ch) = assigned else {
            return Err(ImportError::Validation(format!(
                "level uses too many distinct tile tags ({}) for single-char ASCII legend",
                unique_tags.len()
            )));
        };
        tag_to_glyph.insert(tag.to_string(), ch);
    }

    let legend: BTreeMap<String, String> = tag_to_glyph
        .iter()
        .map(|(tag, ch)| (ch.to_string(), tag.clone()))
        .collect();

    let mut layout = String::with_capacity(((width as usize) + 1) * (height as usize));
    for r in 0..(height as usize) {
        for c in 0..(width as usize) {
            let tag = &tiles[r * (width as usize) + c];
            let ch = tag_to_glyph[tag.as_str()];
            layout.push(ch);
        }
        layout.push('\n');
    }

    Ok((legend, layout))
}

fn format_level_toml(level_file: &LevelFile) -> String {
    let mut out = String::new();
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    out.push_str("[level]\n");
    out.push_str(&format!("id = \"{}\"\n", esc(&level_file.level.id)));
    out.push_str(&format!("tile_size = {}\n", level_file.level.tile_size));
    out.push_str(&format!("theme = \"{}\"\n", esc(&level_file.level.theme)));
    out.push_str("encoding = \"ascii\"\n");
    out.push_str(&format!("entry = \"{}\"\n", esc(&level_file.level.entry)));
    out.push_str(&format!("exit = \"{}\"\n", esc(&level_file.level.exit)));
    out.push_str(&format!(
        "player_clearance_margin = {}\n",
        level_file.level.player_clearance_margin
    ));
    out.push_str("\n[legend]\n");
    for (glyph, tag) in &level_file.legend {
        out.push_str(&format!("\"{}\" = \"{}\"\n", esc(glyph), esc(tag)));
    }
    out.push_str("\nlayout = \"\"\"\n");
    if let Some(layout) = &level_file.layout {
        out.push_str(layout);
    }
    out.push_str("\"\"\"\n");
    for conn in &level_file.connections {
        out.push_str("\n[[connections]]\n");
        out.push_str(&format!("door_id = \"{}\"\n", esc(&conn.door_id)));
        out.push_str(&format!("target_level = \"{}\"\n", esc(&conn.target_level)));
        out.push_str(&format!("target_entry = \"{}\"\n", esc(&conn.target_entry)));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn finalize_bundle(
    source_format: ImportSourceFormat,
    level_id: String,
    tile_size: u32,
    width: u32,
    height: u32,
    tiles: Vec<String>,
    collision_mask: Vec<bool>,
    mut spawns: Vec<ImportedEntitySpawn>,
    parallax_layers: Vec<ImportedParallaxLayer>,
    options: &ImportOptions,
) -> Result<ImportedLevelBundle, ImportError> {
    if !options.player_clearance_margin.is_finite() || options.player_clearance_margin <= 0.0 {
        return Err(ImportError::Bounds(format!(
            "player_clearance_margin ({}) must be finite and > 0",
            options.player_clearance_margin
        )));
    }
    spawns.sort_by(|a, b| (a.row, a.col, &a.kind, &a.id).cmp(&(b.row, b.col, &b.kind, &b.id)));

    let (legend, layout) = build_legend_and_layout(width, height, &tiles)?;
    let level_file = LevelFile {
        level: LevelHeader {
            id: level_id.clone(),
            tile_size,
            theme: options.theme.clone(),
            encoding: LevelEncoding::Ascii,
            entry: options.entry_name.clone(),
            exit: options.exit_name.clone(),
            player_clearance_margin: canonicalize_f32(options.player_clearance_margin),
        },
        legend,
        layout: Some(layout),
        connections: options.connections.clone(),
    };
    let level_toml = format_level_toml(&level_file);

    let mut diags: Vec<Diagnostic> = Vec::new();
    let virtual_path = format!("levels/{level_id}.toml");
    let Some(compiled) = compile_level(&virtual_path, &level_toml, &level_file, &mut diags) else {
        let msgs: Vec<String> = diags
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .map(|d| format!("[{}] {}", d.rule_id, d.message))
            .collect();
        return Err(ImportError::Validation(msgs.join("; ")));
    };

    Ok(ImportedLevelBundle {
        source_format,
        level_file,
        compiled,
        spawns,
        collision_mask,
        parallax_layers,
        level_toml,
    })
}

/// Imports a single named level (or the first level when `level_identifier` is `None`)
/// from an LDtk JSON project document.
pub fn import_ldtk_level(
    json_src: &str,
    level_identifier: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedLevelBundle, ImportError> {
    let root: Value =
        serde_json::from_str(json_src).map_err(|e| ImportError::Parse(e.to_string()))?;

    // Validate global tileset paths up front so path traversal fails closed.
    if let Some(tilesets) = root
        .get("defs")
        .and_then(|d| d.get("tilesets"))
        .and_then(Value::as_array)
    {
        for ts in tilesets {
            if let Some(rel) = ts.get("relPath").and_then(Value::as_str) {
                validate_import_path(rel, "ldtk.defs.tilesets[].relPath")?;
            }
        }
    }

    let levels = root
        .get("levels")
        .and_then(Value::as_array)
        .ok_or_else(|| ImportError::Parse("LDtk root missing `levels` array".to_string()))?;
    if levels.is_empty() {
        return Err(ImportError::Parse("LDtk `levels` array is empty".to_string()));
    }

    let level = match level_identifier {
        Some(target) => levels
            .iter()
            .find(|lv| lv.get("identifier").and_then(Value::as_str) == Some(target))
            .ok_or_else(|| ImportError::MissingLevel(target.to_string()))?,
        None => &levels[0],
    };

    let default_grid_size = root
        .get("defaultGridSize")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(16);

    parse_single_ldtk_level(level, default_grid_size, options)
}

/// Imports every embedded level in an LDtk JSON project document in deterministic order.
pub fn import_ldtk_project(
    json_src: &str,
    options: &ImportOptions,
) -> Result<Vec<ImportedLevelBundle>, ImportError> {
    let root: Value =
        serde_json::from_str(json_src).map_err(|e| ImportError::Parse(e.to_string()))?;
    if let Some(tilesets) = root
        .get("defs")
        .and_then(|d| d.get("tilesets"))
        .and_then(Value::as_array)
    {
        for ts in tilesets {
            if let Some(rel) = ts.get("relPath").and_then(Value::as_str) {
                validate_import_path(rel, "ldtk.defs.tilesets[].relPath")?;
            }
        }
    }
    let levels = root
        .get("levels")
        .and_then(Value::as_array)
        .ok_or_else(|| ImportError::Parse("LDtk root missing `levels` array".to_string()))?;
    let default_grid_size = root
        .get("defaultGridSize")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(16);

    let mut bundles = Vec::with_capacity(levels.len());
    for lv in levels {
        bundles.push(parse_single_ldtk_level(lv, default_grid_size, options)?);
    }
    bundles.sort_by(|a, b| a.compiled.id.cmp(&b.compiled.id));
    Ok(bundles)
}

fn parse_single_ldtk_level(
    level: &Value,
    default_grid_size: u32,
    options: &ImportOptions,
) -> Result<ImportedLevelBundle, ImportError> {
    let level_id = level
        .get("identifier")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ImportError::Parse("LDtk level missing `identifier`".to_string()))?
        .to_string();

    if let Some(ext_rel) = level.get("externalRelPath").and_then(Value::as_str) {
        validate_import_path(ext_rel, "ldtk.level.externalRelPath")?;
        return Err(ImportError::Parse(format!(
            "LDtk level `{level_id}` references external file `{ext_rel}` (inline layerInstances required)"
        )));
    }

    let mut parallax_layers = Vec::new();
    if let Some(bg_rel) = level.get("bgRelPath").and_then(Value::as_str) {
        let safe_bg = validate_import_path(bg_rel, "ldtk.level.bgRelPath")?;
        parallax_layers.push(ImportedParallaxLayer {
            name: format!("{level_id}_bg"),
            parallax_x: 0.0,
            parallax_y: 0.0,
            offset_x: 0.0,
            offset_y: 0.0,
            opacity: 1.0,
            image_path: Some(safe_bg),
            repeat_x: false,
            repeat_y: false,
        });
    }

    let px_wid = level
        .get("pxWid")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse(format!("LDtk level `{level_id}` missing `pxWid`")))?;
    let px_hei = level
        .get("pxHei")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse(format!("LDtk level `{level_id}` missing `pxHei`")))?;

    let layers = level
        .get("layerInstances")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ImportError::Parse(format!("LDtk level `{level_id}` missing `layerInstances`"))
        })?;

    // Determine primary grid size from the first valid IntGrid/Tiles/AutoLayer, else project default.
    let tile_size = layers
        .iter()
        .find_map(|l| {
            let ty = l.get("__type").and_then(Value::as_str)?;
            if matches!(ty, "IntGrid" | "Tiles" | "AutoLayer") {
                l.get("__gridSize")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
            } else {
                None
            }
        })
        .unwrap_or(default_grid_size);

    if tile_size == 0 {
        return Err(ImportError::Bounds("LDtk __gridSize must be > 0".to_string()));
    }
    if px_wid % tile_size != 0 || px_hei % tile_size != 0 {
        return Err(ImportError::Bounds(format!(
            "LDtk level `{level_id}` pixel size {px_wid}x{px_hei} is not divisible by tile_size {tile_size}"
        )));
    }
    let width = px_wid / tile_size;
    let height = px_hei / tile_size;
    validate_grid_bounds(width, height, tile_size)?;

    let cell_count = (width as usize) * (height as usize);
    let mut tiles = vec![options.default_empty_tag.clone(); cell_count];
    let mut collision_mask = vec![false; cell_count];
    let mut spawns = Vec::new();

    // LDtk stores layerInstances top-to-bottom visually; iterate reversed for back-to-front order.
    for layer in layers.iter().rev() {
        let layer_name = layer
            .get("__identifier")
            .and_then(Value::as_str)
            .unwrap_or("layer")
            .to_string();
        let layer_type = layer
            .get("__type")
            .and_then(Value::as_str)
            .unwrap_or("");
        let layer_opacity =
            sanitize_finite_f32(layer.get("__opacity").and_then(Value::as_f64).unwrap_or(1.0), "__opacity")?
                .clamp(0.0, 1.0);
        let px_off_x = sanitize_finite_f32(
            layer.get("__pxTotalOffsetX").and_then(Value::as_f64).unwrap_or(0.0),
            "__pxTotalOffsetX",
        )?;
        let px_off_y = sanitize_finite_f32(
            layer.get("__pxTotalOffsetY").and_then(Value::as_f64).unwrap_or(0.0),
            "__pxTotalOffsetY",
        )?;
        let parallax_x = sanitize_finite_f32(
            layer.get("parallaxFactorX").and_then(Value::as_f64).unwrap_or(1.0),
            "parallaxFactorX",
        )?;
        let parallax_y = sanitize_finite_f32(
            layer.get("parallaxFactorY").and_then(Value::as_f64).unwrap_or(1.0),
            "parallaxFactorY",
        )?;

        let image_path = match layer.get("__tilesetRelPath").and_then(Value::as_str) {
            Some(rel) => Some(validate_import_path(rel, "ldtk.layer.__tilesetRelPath")?),
            None => None,
        };

        if parallax_x != 1.0 || parallax_y != 1.0 || image_path.is_some() {
            parallax_layers.push(ImportedParallaxLayer {
                name: layer_name.clone(),
                parallax_x,
                parallax_y,
                offset_x: px_off_x,
                offset_y: px_off_y,
                opacity: layer_opacity,
                image_path,
                repeat_x: false,
                repeat_y: false,
            });
        }

        match layer_type {
            "IntGrid" => {
                let lw = layer
                    .get("__cWid")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(width);
                let lh = layer
                    .get("__cHei")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(height);
                if lw != width || lh != height {
                    return Err(ImportError::Bounds(format!(
                        "LDtk IntGrid layer `{layer_name}` dimensions {lw}x{lh} do not match level {width}x{height}"
                    )));
                }
                if let Some(csv) = layer.get("intGridCsv").and_then(Value::as_array) {
                    if csv.len() != cell_count {
                        return Err(ImportError::Bounds(format!(
                            "LDtk IntGrid layer `{layer_name}` has {} cells, expected {cell_count}",
                            csv.len()
                        )));
                    }
                    for (idx, val) in csv.iter().enumerate() {
                        let code = val.as_i64().ok_or_else(|| {
                            ImportError::Parse(format!(
                                "LDtk IntGrid `{layer_name}` cell {idx} is not an integer"
                            ))
                        })?;
                        if code == 0 {
                            continue;
                        }
                        let tag = options
                            .intgrid_tag_map
                            .get(&code)
                            .cloned()
                            .unwrap_or_else(|| options.default_solid_tag.clone());
                        if is_solid_tag(&tag) || code == 1 {
                            collision_mask[idx] = true;
                        }
                        tiles[idx] = tag;
                    }
                }
            }
            "Tiles" | "AutoLayer" => {
                let is_collision_layer = matches!(
                    layer_name.to_ascii_lowercase().as_str(),
                    "collision" | "solid" | "walls" | "solids"
                );
                let tile_arr = layer
                    .get("gridTiles")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty())
                    .or_else(|| layer.get("autoLayerTiles").and_then(Value::as_array));
                if let Some(entries) = tile_arr {
                    for entry in entries {
                        let Some(px) = entry.get("px").and_then(Value::as_array) else {
                            continue;
                        };
                        if px.len() != 2 {
                            continue;
                        }
                        let x = px[0].as_i64().ok_or_else(|| {
                            ImportError::Parse("LDtk tile px[0] must be integer".to_string())
                        })?;
                        let y = px[1].as_i64().ok_or_else(|| {
                            ImportError::Parse("LDtk tile px[1] must be integer".to_string())
                        })?;
                        if x < 0 || y < 0 || x >= i64::from(px_wid) || y >= i64::from(px_hei) {
                            return Err(ImportError::Bounds(format!(
                                "LDtk tile in `{layer_name}` at ({x},{y}) is outside {px_wid}x{px_hei}"
                            )));
                        }
                        let col = (x as u32) / tile_size;
                        let row = (y as u32) / tile_size;
                        let idx = (row as usize) * (width as usize) + (col as usize);
                        if is_collision_layer {
                            collision_mask[idx] = true;
                            tiles[idx] = options.default_solid_tag.clone();
                        }
                    }
                }
            }
            "Entities" => {
                let Some(entities) = layer.get("entityInstances").and_then(Value::as_array) else {
                    continue;
                };
                for ent in entities {
                    let ent_id = ent
                        .get("__identifier")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            ImportError::Parse(format!(
                                "LDtk entity in `{layer_name}` missing `__identifier`"
                            ))
                        })?;
                    let iid = ent
                        .get("iid")
                        .and_then(Value::as_str)
                        .unwrap_or(ent_id)
                        .to_string();

                    let (col, row, wx, wy) = if let Some(grid) =
                        ent.get("__grid").and_then(Value::as_array)
                        && grid.len() == 2
                    {
                        let gx = grid[0].as_i64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` __grid[0] invalid"))
                        })?;
                        let gy = grid[1].as_i64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` __grid[1] invalid"))
                        })?;
                        if gx < 0 || gy < 0 || gx >= i64::from(width) || gy >= i64::from(height) {
                            return Err(ImportError::Bounds(format!(
                                "LDtk entity `{ent_id}` grid ({gx},{gy}) is outside {width}x{height}"
                            )));
                        }
                        let px = ent.get("px").and_then(Value::as_array);
                        let wx = px
                            .and_then(|a| a.first().and_then(Value::as_f64))
                            .unwrap_or((gx as f64) * f64::from(tile_size));
                        let wy = px
                            .and_then(|a| a.get(1).and_then(Value::as_f64))
                            .unwrap_or((gy as f64) * f64::from(tile_size));
                        (
                            gx as u32,
                            gy as u32,
                            sanitize_finite_f32(wx, "entity.px[0]")?,
                            sanitize_finite_f32(wy, "entity.px[1]")?,
                        )
                    } else if let Some(px) = ent.get("px").and_then(Value::as_array)
                        && px.len() == 2
                    {
                        let raw_x = px[0].as_f64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` px[0] invalid"))
                        })?;
                        let raw_y = px[1].as_f64().ok_or_else(|| {
                            ImportError::Parse(format!("LDtk entity `{ent_id}` px[1] invalid"))
                        })?;
                        let wx = sanitize_finite_f32(raw_x, "entity.px[0]")?;
                        let wy = sanitize_finite_f32(raw_y, "entity.px[1]")?;
                        if wx < 0.0 || wy < 0.0 || wx >= px_wid as f32 || wy >= px_hei as f32 {
                            return Err(ImportError::Bounds(format!(
                                "LDtk entity `{ent_id}` px ({wx},{wy}) is outside {px_wid}x{px_hei}"
                            )));
                        }
                        let col = (wx / (tile_size as f32)).floor() as u32;
                        let row = (wy / (tile_size as f32)).floor() as u32;
                        (col, row, wx, wy)
                    } else {
                        return Err(ImportError::Parse(format!(
                            "LDtk entity `{ent_id}` missing `__grid` and `px`"
                        )));
                    };

                    let mut props = BTreeMap::new();
                    if let Some(fields) = ent.get("fieldInstances").and_then(Value::as_array) {
                        for f in fields {
                            if let Some(k) = f.get("__identifier").and_then(Value::as_str) {
                                let v = f.get("__value").unwrap_or(&Value::Null);
                                props.insert(k.to_string(), property_value_to_string(v));
                            }
                        }
                    }

                    let kind = normalize_entity_tag(ent_id);
                    let idx = (row as usize) * (width as usize) + (col as usize);
                    tiles[idx] = kind.clone();
                    spawns.push(ImportedEntitySpawn {
                        id: iid,
                        kind,
                        col,
                        row,
                        world_x: wx,
                        world_y: wy,
                        properties: props,
                    });
                }
            }
            _ => {}
        }
    }

    finalize_bundle(
        ImportSourceFormat::Ldtk,
        level_id,
        tile_size,
        width,
        height,
        tiles,
        collision_mask,
        spawns,
        parallax_layers,
        options,
    )
}

/// Imports a Tiled JSON map (`.tmj`) into an Aetheria [`ImportedLevelBundle`].
pub fn import_tiled_tmj(
    json_src: &str,
    level_id: &str,
    options: &ImportOptions,
) -> Result<ImportedLevelBundle, ImportError> {
    if level_id.trim().is_empty() {
        return Err(ImportError::Validation("level_id must not be empty".to_string()));
    }
    let root: Value =
        serde_json::from_str(json_src).map_err(|e| ImportError::Parse(e.to_string()))?;

    let width = root
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse("Tiled map missing integer `width`".to_string()))?;
    let height = root
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse("Tiled map missing integer `height`".to_string()))?;
    let tile_w = root
        .get("tilewidth")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ImportError::Parse("Tiled map missing integer `tilewidth`".to_string()))?;
    let tile_h = root
        .get("tileheight")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(tile_w);

    if tile_w != tile_h {
        return Err(ImportError::Bounds(format!(
            "Tiled non-square tiles ({tile_w}x{tile_h}) are not supported"
        )));
    }
    validate_grid_bounds(width, height, tile_w)?;

    // Validate all tileset paths against ERR_PATH_ESCAPE.
    if let Some(tilesets) = root.get("tilesets").and_then(Value::as_array) {
        for ts in tilesets {
            if let Some(src) = ts.get("source").and_then(Value::as_str) {
                validate_import_path(src, "tiled.tilesets[].source")?;
            }
            if let Some(img) = ts.get("image").and_then(Value::as_str) {
                validate_import_path(img, "tiled.tilesets[].image")?;
            }
        }
    }

    let layers = root
        .get("layers")
        .and_then(Value::as_array)
        .ok_or_else(|| ImportError::Parse("Tiled map missing `layers` array".to_string()))?;

    let cell_count = (width as usize) * (height as usize);
    let mut tiles = vec![options.default_empty_tag.clone(); cell_count];
    let mut collision_mask = vec![false; cell_count];
    let mut spawns = Vec::new();
    let mut parallax_layers = Vec::new();

    process_tiled_layers(
        layers,
        width,
        height,
        tile_w,
        options,
        (1.0, 1.0, 0.0, 0.0, 1.0),
        0,
        &mut tiles,
        &mut collision_mask,
        &mut spawns,
        &mut parallax_layers,
    )?;

    finalize_bundle(
        ImportSourceFormat::Tiled,
        level_id.to_string(),
        tile_w,
        width,
        height,
        tiles,
        collision_mask,
        spawns,
        parallax_layers,
        options,
    )
}

fn read_tiled_properties(node: &Value) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(props) = node.get("properties").and_then(Value::as_array) {
        for p in props {
            if let Some(name) = p.get("name").and_then(Value::as_str) {
                let val = p.get("value").unwrap_or(&Value::Null);
                map.insert(name.to_string(), property_value_to_string(val));
            }
        }
    }
    map
}

#[allow(clippy::too_many_arguments)]
fn process_tiled_layers(
    layers: &[Value],
    width: u32,
    height: u32,
    tile_size: u32,
    options: &ImportOptions,
    parent_xform: (f32, f32, f32, f32, f32),
    depth: usize,
    tiles: &mut [String],
    collision_mask: &mut [bool],
    spawns: &mut Vec<ImportedEntitySpawn>,
    parallax_layers: &mut Vec<ImportedParallaxLayer>,
) -> Result<(), ImportError> {
    if depth > MAX_TILED_GROUP_DEPTH {
        return Err(ImportError::Bounds(format!(
            "Tiled group layer nesting exceeds max depth {MAX_TILED_GROUP_DEPTH}"
        )));
    }
    let cell_count = (width as usize) * (height as usize);
    let px_wid = (width as f32) * (tile_size as f32);
    let px_hei = (height as f32) * (tile_size as f32);

    for layer in layers {
        let visible = layer.get("visible").and_then(Value::as_bool).unwrap_or(true);
        let name = layer
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("layer")
            .to_string();
        let ltype = layer.get("type").and_then(Value::as_str).unwrap_or("");
        let px = sanitize_finite_f32(
            layer.get("parallaxx").and_then(Value::as_f64).unwrap_or(1.0),
            "tiled.layer.parallaxx",
        )?;
        let py = sanitize_finite_f32(
            layer.get("parallaxy").and_then(Value::as_f64).unwrap_or(1.0),
            "tiled.layer.parallaxy",
        )?;
        let ox = sanitize_finite_f32(
            layer.get("offsetx").and_then(Value::as_f64).unwrap_or(0.0),
            "tiled.layer.offsetx",
        )?;
        let oy = sanitize_finite_f32(
            layer.get("offsety").and_then(Value::as_f64).unwrap_or(0.0),
            "tiled.layer.offsety",
        )?;
        let opacity =
            sanitize_finite_f32(layer.get("opacity").and_then(Value::as_f64).unwrap_or(1.0), "tiled.layer.opacity")?
                .clamp(0.0, 1.0);

        let cur_px = canonicalize_f32(parent_xform.0 * px);
        let cur_py = canonicalize_f32(parent_xform.1 * py);
        let cur_ox = canonicalize_f32(parent_xform.2 + ox);
        let cur_oy = canonicalize_f32(parent_xform.3 + oy);
        let cur_op = canonicalize_f32(parent_xform.4 * opacity);

        if ltype == "group" {
            if let Some(sub) = layer.get("layers").and_then(Value::as_array) {
                process_tiled_layers(
                    sub,
                    width,
                    height,
                    tile_size,
                    options,
                    (cur_px, cur_py, cur_ox, cur_oy, cur_op),
                    depth + 1,
                    tiles,
                    collision_mask,
                    spawns,
                    parallax_layers,
                )?;
            }
            continue;
        }

        if ltype == "imagelayer" {
            let image_path = match layer.get("image").and_then(Value::as_str) {
                Some(img) => Some(validate_import_path(img, "tiled.imagelayer.image")?),
                None => None,
            };
            if visible {
                parallax_layers.push(ImportedParallaxLayer {
                    name,
                    parallax_x: cur_px,
                    parallax_y: cur_py,
                    offset_x: cur_ox,
                    offset_y: cur_oy,
                    opacity: cur_op,
                    image_path,
                    repeat_x: layer.get("repeatx").and_then(Value::as_bool).unwrap_or(false),
                    repeat_y: layer.get("repeaty").and_then(Value::as_bool).unwrap_or(false),
                });
            }
            continue;
        }

        if !visible {
            continue;
        }

        match ltype {
            "tilelayer" => {
                let props = read_tiled_properties(layer);
                let lower_name = name.to_ascii_lowercase();
                let lower_class = layer
                    .get("class")
                    .or_else(|| layer.get("type_class"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let is_collision = matches!(
                    lower_name.as_str(),
                    "collision" | "solid" | "solids" | "walls" | "terrain"
                ) || matches!(lower_class.as_str(), "collision" | "solid")
                    || props.get("collision").map(String::as_str) == Some("true")
                    || props.get("solid").map(String::as_str) == Some("true");

                let lw = layer
                    .get("width")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(width);
                let lh = layer
                    .get("height")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(height);
                if lw != width || lh != height {
                    return Err(ImportError::Bounds(format!(
                        "Tiled tilelayer `{name}` dimensions {lw}x{lh} do not match map {width}x{height}"
                    )));
                }

                if cur_px != 1.0 || cur_py != 1.0 {
                    parallax_layers.push(ImportedParallaxLayer {
                        name: name.clone(),
                        parallax_x: cur_px,
                        parallax_y: cur_py,
                        offset_x: cur_ox,
                        offset_y: cur_oy,
                        opacity: cur_op,
                        image_path: None,
                        repeat_x: false,
                        repeat_y: false,
                    });
                }

                let data = layer
                    .get("data")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        ImportError::Parse(format!(
                            "Tiled tilelayer `{name}` must contain JSON array `data`"
                        ))
                    })?;
                if data.len() != cell_count {
                    return Err(ImportError::Bounds(format!(
                        "Tiled tilelayer `{name}` has {} cells, expected {cell_count}",
                        data.len()
                    )));
                }
                for (idx, val) in data.iter().enumerate() {
                    let raw_gid = val.as_u64().ok_or_else(|| {
                        ImportError::Parse(format!(
                            "Tiled tilelayer `{name}` cell {idx} must be non-negative integer"
                        ))
                    })?;
                    let gid = (raw_gid as u32) & TILED_GID_FLAG_MASK;
                    if gid == 0 {
                        continue;
                    }
                    if let Some(mapped) = options.tiled_gid_tag_map.get(&gid) {
                        if is_solid_tag(mapped) || is_collision {
                            collision_mask[idx] = true;
                        }
                        tiles[idx] = mapped.clone();
                    } else if is_collision {
                        collision_mask[idx] = true;
                        tiles[idx] = options.default_solid_tag.clone();
                    }
                }
            }
            "objectgroup" => {
                let Some(objects) = layer.get("objects").and_then(Value::as_array) else {
                    continue;
                };
                for obj in objects {
                    let obj_id = obj
                        .get("id")
                        .map(property_value_to_string)
                        .unwrap_or_else(|| "0".to_string());
                    let raw_kind = obj
                        .get("class")
                        .or_else(|| obj.get("type"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            obj.get("name")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                        })
                        .ok_or_else(|| {
                            ImportError::Parse(format!(
                                "Tiled object `{obj_id}` in `{name}` missing `class`/`type`/`name`"
                            ))
                        })?;

                    let wx = sanitize_finite_f32(
                        obj.get("x").and_then(Value::as_f64).ok_or_else(|| {
                            ImportError::Parse(format!("Tiled object `{obj_id}` missing `x`"))
                        })?,
                        "tiled.object.x",
                    )?;
                    let wy = sanitize_finite_f32(
                        obj.get("y").and_then(Value::as_f64).ok_or_else(|| {
                            ImportError::Parse(format!("Tiled object `{obj_id}` missing `y`"))
                        })?,
                        "tiled.object.y",
                    )?;
                    if wx < 0.0 || wy < 0.0 || wx >= px_wid || wy >= px_hei {
                        return Err(ImportError::Bounds(format!(
                            "Tiled object `{raw_kind}` (id={obj_id}) at ({wx},{wy}) is outside {px_wid}x{px_hei}"
                        )));
                    }
                    let col = (wx / (tile_size as f32)).floor() as u32;
                    let row = (wy / (tile_size as f32)).floor() as u32;
                    let kind = normalize_entity_tag(raw_kind);
                    let idx = (row as usize) * (width as usize) + (col as usize);
                    tiles[idx] = kind.clone();
                    spawns.push(ImportedEntitySpawn {
                        id: obj_id,
                        kind,
                        col,
                        row,
                        world_x: wx,
                        world_y: wy,
                        properties: read_tiled_properties(obj),
                    });
                }
            }
            _ => {}
        }
    }

    Ok(())
}
