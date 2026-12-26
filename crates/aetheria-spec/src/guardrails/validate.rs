use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::StateHash;
use serde_json::Value;

use super::rules::{
    AutoCollider, GuardrailConfig, GuardrailReport, Rgb8, RgbaImage, generate_auto_collider,
};
use crate::assets::{AssetManifest, PaletteDef};
use crate::compiler::CompiledProject;
use crate::diagnostic::{Diagnostic, DiagnosticSeverity};

/// PNG file signature bytes.
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Decodes raw PNG bytes into a canonical 8-bit straight-alpha [`RgbaImage`].
pub fn decode_png_rgba(bytes: &[u8]) -> Result<RgbaImage, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("failed to read PNG header: {e}"))?;
    let info = reader.info();
    let width = info.width;
    let height = info.height;
    let expected_pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "PNG dimensions overflow".to_string())?;
    let buf_size = reader.output_buffer_size();
    let mut raw = vec![0u8; buf_size];
    let frame_info = reader
        .next_frame(&mut raw)
        .map_err(|e| format!("failed to decode PNG frame: {e}"))?;
    let src = &raw[..frame_info.buffer_size()];

    let mut rgba = Vec::with_capacity(expected_pixels * 4);
    match frame_info.color_type {
        png::ColorType::Rgba => {
            if src.len() != expected_pixels * 4 {
                return Err(format!(
                    "unexpected RGBA buffer size {} (expected {})",
                    src.len(),
                    expected_pixels * 4
                ));
            }
            rgba.extend_from_slice(src);
        }
        png::ColorType::Rgb => {
            for px in src.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in src.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in src {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::Indexed => {
            return Err("indexed PNG was not expanded to RGB/RGBA".to_string());
        }
    }

    Ok(RgbaImage {
        width,
        height,
        rgba,
    })
}

/// Validates opaque sprite pixels against a declared [`PaletteDef`].
///
/// Checks both distinct opaque color count (`<= palette.max_colors`) and exact
/// integer squared Euclidean RGB distance (`<= max_palette_distance_sq`) to the
/// nearest allowed swatch, emitting actionable `fix_hint`s naming the nearest swatch.
pub fn check_palette_coherence(
    file: &str,
    asset_id: &str,
    image: &RgbaImage,
    palette: &PaletteDef,
    alpha_threshold: u8,
    max_palette_distance_sq: u32,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let allowed: Vec<Rgb8> = palette
        .allowed_hex
        .iter()
        .filter_map(|s| Rgb8::parse_hex(s))
        .collect();

    let mut distinct: BTreeSet<Rgb8> = BTreeSet::new();
    for px in image.rgba.as_chunks::<4>().0 {
        if px[3] >= alpha_threshold {
            distinct.insert(Rgb8::new(px[0], px[1], px[2]));
        }
    }

    if (distinct.len() as u32) > palette.max_colors {
        diagnostics.push(Diagnostic::new(
            file,
            1,
            1,
            "palette_color_cap_exceeded",
            DiagnosticSeverity::Error,
            format!(
                "Asset `{asset_id}` uses {} distinct opaque colors, exceeding palette max_colors = {}.",
                distinct.len(),
                palette.max_colors
            ),
            "Quantize the sprite to fewer colors or raise [palette].max_colors in assets/manifest.toml.",
        ));
    }

    if allowed.is_empty() {
        return diagnostics;
    }

    for color in distinct {
        let mut best_swatch = allowed[0];
        let mut best_dist_sq = color.distance_sq(best_swatch);
        for &swatch in &allowed[1..] {
            let d2 = color.distance_sq(swatch);
            if d2 < best_dist_sq || (d2 == best_dist_sq && swatch < best_swatch) {
                best_dist_sq = d2;
                best_swatch = swatch;
            }
        }
        if best_dist_sq > max_palette_distance_sq {
            diagnostics.push(Diagnostic::new(
                file,
                1,
                1,
                "palette_color_violation",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{asset_id}` contains off-palette color {} (distance^2 = {best_dist_sq} > {max_palette_distance_sq}).",
                    color.to_hex()
                ),
                format!(
                    "Remap {} to nearest allowed palette swatch {} or add it to [palette].allowed_hex.",
                    color.to_hex(),
                    best_swatch.to_hex()
                ),
            ));
        }
    }

    diagnostics
}

fn collect_prefab_asset_refs(value: &Value, refs: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if (k == "asset_id" || k == "sprite_id" || k == "texture_id")
                    && let Some(s) = v.as_str()
                    && !s.is_empty()
                {
                    refs.insert(s.to_string());
                } else {
                    collect_prefab_asset_refs(v, refs);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_prefab_asset_refs(item, refs);
            }
        }
        _ => {}
    }
}

fn is_image_asset(kind: &str, bytes: &[u8]) -> bool {
    matches!(kind, "spritesheet" | "sprite" | "texture" | "image") || bytes.starts_with(PNG_MAGIC)
}

/// Audits all declared assets, budgets, palette coherence, auto-colliders, and
/// prefab cross-references strictly in-memory (`wasm32`-clean).
pub fn run_content_guardrails(
    project: &CompiledProject,
    asset_bytes: &BTreeMap<String, Vec<u8>>,
    config: &GuardrailConfig,
) -> GuardrailReport {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut auto_colliders: BTreeMap<String, AutoCollider> = BTreeMap::new();
    let mut declared_paths: BTreeSet<String> = BTreeSet::new();
    let mut declared_ids: BTreeSet<String> = BTreeSet::new();
    let mut total_asset_bytes: u64 = 0;

    let default_manifest = AssetManifest::default();
    let manifest = project.assets.as_ref().unwrap_or(&default_manifest);
    let budgets = &project.manifest.budgets;

    for entry in &manifest.asset {
        declared_paths.insert(entry.path.clone());
        declared_ids.insert(entry.id.clone());

        let Some(bytes) = asset_bytes.get(&entry.path) else {
            diagnostics.push(Diagnostic::new(
                "assets/manifest.toml",
                1,
                1,
                "missing_asset_file",
                DiagnosticSeverity::Error,
                format!(
                    "Declared asset `{}` is missing payload bytes at `{}`.",
                    entry.id, entry.path
                ),
                format!(
                    "Provide `{}` in asset bytes or remove the [[asset]] entry.",
                    entry.path
                ),
            ));
            continue;
        };

        total_asset_bytes = total_asset_bytes.saturating_add(bytes.len() as u64);

        let actual_hash = StateHash::from(blake3::hash(bytes)).to_hex();
        if actual_hash != entry.blake3.to_ascii_lowercase() {
            diagnostics.push(Diagnostic::new(
                "assets/manifest.toml",
                1,
                1,
                "asset_blake3_mismatch",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{}` BLAKE3 mismatch: expected {}, got {actual_hash}.",
                    entry.id, entry.blake3
                ),
                "Update blake3 in assets/manifest.toml or restore the expected file.",
            ));
        }

        if (bytes.len() as u64) != entry.bytes {
            diagnostics.push(Diagnostic::new(
                "assets/manifest.toml",
                1,
                1,
                "asset_bytes_mismatch",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{}` byte size mismatch: expected {}, got {}.",
                    entry.id,
                    entry.bytes,
                    bytes.len()
                ),
                "Update bytes in assets/manifest.toml to match the asset payload size.",
            ));
        }

        if is_image_asset(&entry.kind, bytes) {
            let img = match decode_png_rgba(bytes) {
                Ok(img) => img,
                Err(msg) => {
                    diagnostics.push(Diagnostic::new(
                        entry.path.clone(),
                        1,
                        1,
                        "invalid_png_asset",
                        DiagnosticSeverity::Error,
                        format!("Asset `{}` PNG decode failed: {msg}.", entry.id),
                        "Re-export the asset as a valid 8-bit PNG.",
                    ));
                    continue;
                }
            };

            if img.width != entry.width_px || img.height != entry.height_px {
                diagnostics.push(Diagnostic::new(
                    "assets/manifest.toml",
                    1,
                    1,
                    "asset_dimension_mismatch",
                    DiagnosticSeverity::Error,
                    format!(
                        "Asset `{}` actual dimensions {}x{} do not match manifest {}x{}.",
                        entry.id, img.width, img.height, entry.width_px, entry.height_px
                    ),
                    "Update width_px/height_px in assets/manifest.toml or resize the image.",
                ));
            }

            if img.width > budgets.max_texture_px || img.height > budgets.max_texture_px {
                diagnostics.push(Diagnostic::new(
                    entry.path.clone(),
                    1,
                    1,
                    "asset_dimension_budget_exceeded",
                    DiagnosticSeverity::Error,
                    format!(
                        "Asset `{}` dimensions {}x{} exceed max_texture_px = {}.",
                        entry.id, img.width, img.height, budgets.max_texture_px
                    ),
                    "Resize the image or raise [budgets].max_texture_px in game.toml.",
                ));
            }

            let frames = entry.frame_count;
            if frames == 0 || !img.width.is_multiple_of(frames) {
                diagnostics.push(Diagnostic::new(
                    entry.path.clone(),
                    1,
                    1,
                    "invalid_spritesheet_alignment",
                    DiagnosticSeverity::Error,
                    format!(
                        "Asset `{}` width {} is not evenly divisible by frame_count = {frames}.",
                        entry.id, img.width
                    ),
                    "Adjust sprite width or frame_count so every frame shares identical integer width.",
                ));
            } else {
                if let Some(palette) = &manifest.palette {
                    diagnostics.extend(check_palette_coherence(
                        &entry.path,
                        &entry.id,
                        &img,
                        palette,
                        config.alpha_threshold,
                        config.max_palette_distance_sq,
                    ));
                }
                if let Some(collider) = generate_auto_collider(
                    &img,
                    frames,
                    config.alpha_threshold,
                    budgets.max_collider_vertices as usize,
                ) {
                    auto_colliders.insert(entry.id.clone(), collider);
                }
            }
        }
    }

    if total_asset_bytes > budgets.max_asset_memory_bytes {
        diagnostics.push(Diagnostic::new(
            "assets/manifest.toml",
            1,
            1,
            "asset_memory_budget_exceeded",
            DiagnosticSeverity::Error,
            format!(
                "Total asset payload size {total_asset_bytes} bytes exceeds max_asset_memory_bytes = {}.",
                budgets.max_asset_memory_bytes
            ),
            "Optimize asset sizes or raise [budgets].max_asset_memory_bytes in game.toml.",
        ));
    }

    if config.check_orphans {
        for path in asset_bytes.keys() {
            if !declared_paths.contains(path) {
                diagnostics.push(Diagnostic::new(
                    path.clone(),
                    1,
                    1,
                    "orphan_asset_file",
                    DiagnosticSeverity::Warn,
                    format!("Asset file `{path}` is not declared in assets/manifest.toml."),
                    "Register it as an [[asset]] entry or remove the unused file.",
                ));
            }
        }
    }

    // Check explicit asset_id / sprite_id / texture_id references in compiled prefabs.
    for (prefab_id, prefab) in &project.prefabs {
        let mut refs = BTreeSet::new();
        for json_str in prefab.components.values() {
            if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                collect_prefab_asset_refs(&val, &mut refs);
            }
        }
        for asset_ref in refs {
            if !declared_ids.contains(&asset_ref) {
                diagnostics.push(Diagnostic::new(
                    "prefabs",
                    1,
                    1,
                    "missing_asset_ref",
                    DiagnosticSeverity::Error,
                    format!(
                        "Prefab `{prefab_id}` references undeclared asset `{asset_ref}`."
                    ),
                    format!(
                        "Add [[asset]] with id = \"{asset_ref}\" to assets/manifest.toml or fix the prefab."
                    ),
                ));
            }
        }
    }

    diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    let passed = !diagnostics.iter().any(|d| d.severity.is_blocking());

    GuardrailReport {
        passed,
        diagnostics,
        auto_colliders,
        total_asset_bytes,
    }
}
