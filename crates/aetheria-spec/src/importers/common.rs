use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::canonicalize_f32;
use serde_json::Value;

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, is_safe_relative_path};
use crate::levels::{LevelEncoding, LevelFile, LevelHeader, compile_level};

use super::types::{
    ImportError, ImportOptions, ImportSourceFormat, ImportedEntitySpawn, ImportedLevelBundle,
    ImportedParallaxLayer, MAX_IMPORT_CELLS, MAX_IMPORT_GRID_DIM,
};

pub(super) fn validate_import_path(path: &str, context: &str) -> Result<String, ImportError> {
    if path.contains('\0') || !is_safe_relative_path(path) {
        return Err(ImportError::PathEscape {
            path: path.to_string(),
            context: context.to_string(),
        });
    }
    Ok(path.replace('\\', "/"))
}

pub(super) fn validate_grid_bounds(
    width: u32,
    height: u32,
    tile_size: u32,
) -> Result<(), ImportError> {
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

pub(super) fn sanitize_finite_f32(v: f64, label: &str) -> Result<f32, ImportError> {
    if !v.is_finite() {
        return Err(ImportError::Bounds(format!(
            "{label} must be finite, got {v}"
        )));
    }
    Ok(canonicalize_f32(v as f32))
}

pub(super) fn normalize_entity_tag(raw_name: &str) -> String {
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

pub(super) fn is_solid_tag(tag: &str) -> bool {
    matches!(tag, "wall_solid" | "wall" | "solid" | "floor_solid")
}

pub(super) fn property_value_to_string(v: &Value) -> String {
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

const FALLBACK_GLYPHS: &str = "ABGHIJLMNOQRSTUVWYZa bcdefghijklmnopqrtuwxyz!@$%&*+?;:<>/~";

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
pub(super) fn finalize_bundle(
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
