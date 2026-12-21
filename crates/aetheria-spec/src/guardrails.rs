//! Declarative content pipeline guardrails (`AKA-186`):
//! pure in-memory PNG decoding, palette coherence validation, deterministic
//! auto-collider AABB + convex-hull extraction, and cross-reference auditing.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{StateHash, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::assets::{AssetManifest, PaletteDef};
use crate::compiler::CompiledProject;
use crate::diagnostic::{Diagnostic, DiagnosticSeverity};

/// PNG file signature bytes.
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Configuration controlling content pipeline guardrail checks.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GuardrailConfig {
    /// Minimum alpha value (`0..=255`) treating a pixel as opaque (default `16`).
    pub alpha_threshold: u8,
    /// Maximum allowed squared Euclidean RGB distance (`dr^2 + dg^2 + db^2`) to the
    /// nearest palette swatch (`0` enforces exact palette match).
    pub max_palette_distance_sq: u32,
    /// Emit warnings for files present in `asset_bytes` but undeclared in `assets/manifest.toml`.
    pub check_orphans: bool,
}

impl Default for GuardrailConfig {
    fn default() -> Self {
        Self {
            alpha_threshold: 16,
            max_palette_distance_sq: 0,
            check_orphans: true,
        }
    }
}

/// 24-bit opaque RGB color used for exact integer palette distance checks.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
pub struct Rgb8 {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
}

impl Rgb8 {
    /// Constructs an [`Rgb8`] swatch.
    #[inline]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parses `#RRGGBB` or `#RRGGBBAA` (ignoring alpha) into an [`Rgb8`].
    pub fn parse_hex(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 && hex.len() != 8 {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }

    /// Formats as lowercase `#rrggbb`.
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Exact integer squared Euclidean distance `dr^2 + dg^2 + db^2` in RGB space.
    #[inline]
    pub const fn distance_sq(self, other: Self) -> u32 {
        let dr = self.r as i32 - other.r as i32;
        let dg = self.g as i32 - other.g as i32;
        let db = self.b as i32 - other.b as i32;
        (dr * dr + dg * dg + db * db) as u32
    }
}

/// Decoded canonical 8-bit straight-alpha RGBA image.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RgbaImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major Y-down straight-alpha RGBA8 pixels (`width * height * 4`).
    pub rgba: Vec<u8>,
}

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

/// Integer 2D vertex coordinate in Y-down pixel space.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
pub struct IntPoint {
    /// Pixel X coordinate.
    pub x: i32,
    /// Pixel Y coordinate (Y-down).
    pub y: i32,
}

impl IntPoint {
    /// Creates a new integer point.
    #[inline]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Tight axis-aligned bounding box derived from opaque pixels, relative to frame center.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoAabb {
    /// Horizontal offset from frame center to AABB center (Y-down units).
    pub offset_x: f32,
    /// Vertical offset from frame center to AABB center (Y-down units).
    pub offset_y: f32,
    /// Half-width of the tight bounding box.
    pub half_width: f32,
    /// Half-height of the tight bounding box.
    pub half_height: f32,
}

/// Deterministic auto-extracted collider metadata (`postcard`-safe).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoCollider {
    /// Tight axis-aligned bounding box over opaque pixels of frame 0.
    pub aabb: AutoAabb,
    /// Deterministic convex hull vertices in pixel space (`<= max_collider_vertices`).
    pub convex_hull: Vec<IntPoint>,
    /// Number of vertices in `convex_hull`.
    pub vertex_count: usize,
    /// `true` when hull simplification pruned vertices to respect `max_collider_vertices`.
    pub simplified: bool,
}

/// Signed 2D cross product `(a - o) x (b - o)` in exact `i64` arithmetic.
#[inline]
const fn cross_i64(o: IntPoint, a: IntPoint, b: IntPoint) -> i64 {
    (a.x as i64 - o.x as i64) * (b.y as i64 - o.y as i64)
        - (a.y as i64 - o.y as i64) * (b.x as i64 - o.x as i64)
}

/// Squared Euclidean distance between two integer points in `u128`.
#[inline]
const fn dist_sq_u128(a: IntPoint, b: IntPoint) -> u128 {
    let dx = (b.x as i64 - a.x as i64) as i128;
    let dy = (b.y as i64 - a.y as i64) as i128;
    (dx * dx + dy * dy) as u128
}

/// Computes Andrew's monotone chain convex hull over sorted unique integer points.
fn monotone_chain_hull(mut points: Vec<IntPoint>) -> Vec<IntPoint> {
    points.sort_unstable();
    points.dedup();
    if points.len() <= 2 {
        return points;
    }

    let mut lower: Vec<IntPoint> = Vec::with_capacity(points.len());
    for &p in &points {
        while lower.len() >= 2 && cross_i64(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0
        {
            lower.pop();
        }
        lower.push(p);
    }

    let mut upper: Vec<IntPoint> = Vec::with_capacity(points.len());
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross_i64(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0
        {
            upper.pop();
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Simplifies a convex hull deterministically by repeatedly dropping the vertex with
/// the smallest exact perpendicular distance to its neighboring chord
/// (`area^2 / chord_len^2` compared via integer cross-multiplication, zero floats).
fn simplify_hull_to_limit(hull: &mut Vec<IntPoint>, max_vertices: usize) -> bool {
    let limit = max_vertices.max(3);
    if hull.len() <= limit {
        return false;
    }
    while hull.len() > limit {
        let n = hull.len();
        let mut drop_idx = 0usize;
        let mut best_num: u128 = 0;
        let mut best_den: u128 = 1;
        let mut initialized = false;

        for i in 0..n {
            let prev = hull[(i + n - 1) % n];
            let curr = hull[i];
            let next = hull[(i + 1) % n];
            let area = cross_i64(prev, curr, next).unsigned_abs() as u128;
            let num = area * area;
            let den = dist_sq_u128(prev, next).max(1);

            let is_better = if !initialized {
                true
            } else {
                // Compare num/den < best_num/best_den strictly via u128 cross-multiplication.
                num.saturating_mul(best_den) < best_num.saturating_mul(den)
            };
            if is_better {
                initialized = true;
                drop_idx = i;
                best_num = num;
                best_den = den;
            }
        }
        hull.remove(drop_idx);
    }
    true
}

/// Extracts a deterministic tight AABB and simplified convex hull from opaque pixels
/// (`alpha >= alpha_threshold`) of frame `0` in Y-down pixel coordinates.
///
/// Returns `None` if frame `0` contains no opaque pixels.
pub fn generate_auto_collider(
    image: &RgbaImage,
    frame_count: u32,
    alpha_threshold: u8,
    max_vertices: usize,
) -> Option<AutoCollider> {
    let frames = frame_count.max(1);
    let frame_w = image.width / frames;
    let frame_h = image.height;
    if frame_w == 0 || frame_h == 0 {
        return None;
    }

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    let mut extreme_points: Vec<IntPoint> = Vec::new();

    for y in 0..frame_h {
        let mut row_min_x: Option<i32> = None;
        let mut row_max_x: Option<i32> = None;
        for x in 0..frame_w {
            let idx = ((y * image.width + x) * 4) as usize;
            let alpha = image.rgba.get(idx + 3).copied().unwrap_or(0);
            if alpha >= alpha_threshold {
                let xi = x as i32;
                let yi = y as i32;
                min_x = min_x.min(xi);
                max_x = max_x.max(xi);
                min_y = min_y.min(yi);
                max_y = max_y.max(yi);
                if row_min_x.is_none() {
                    row_min_x = Some(xi);
                }
                row_max_x = Some(xi);
            }
        }
        if let (Some(lx), Some(rx)) = (row_min_x, row_max_x) {
            extreme_points.push(IntPoint::new(lx, y as i32));
            if rx != lx {
                extreme_points.push(IntPoint::new(rx, y as i32));
            }
        }
    }

    if extreme_points.is_empty() {
        return None;
    }

    let w = (max_x - min_x + 1) as f32;
    let h = (max_y - min_y + 1) as f32;
    let aabb = AutoAabb {
        offset_x: canonicalize_f32(
            (min_x as f32 + max_x as f32 + 1.0) * 0.5 - frame_w as f32 * 0.5,
        ),
        offset_y: canonicalize_f32(
            (min_y as f32 + max_y as f32 + 1.0) * 0.5 - frame_h as f32 * 0.5,
        ),
        half_width: canonicalize_f32(w * 0.5),
        half_height: canonicalize_f32(h * 0.5),
    };

    let mut convex_hull = monotone_chain_hull(extreme_points);
    let simplified = simplify_hull_to_limit(&mut convex_hull, max_vertices);
    let vertex_count = convex_hull.len();

    Some(AutoCollider {
        aabb,
        convex_hull,
        vertex_count,
        simplified,
    })
}

/// Complete output of [`run_content_guardrails`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GuardrailReport {
    /// `true` when zero blocking (`error`/`fatal`) diagnostics occurred.
    pub passed: bool,
    /// Canonically sorted diagnostics ordered by `(file, line, column, rule_id)`.
    pub diagnostics: Vec<Diagnostic>,
    /// Extracted deterministic auto-colliders keyed by asset ID.
    pub auto_colliders: BTreeMap<String, AutoCollider>,
    /// Sum of raw byte sizes across all provided asset payloads.
    pub total_asset_bytes: u64,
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
