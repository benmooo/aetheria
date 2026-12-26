use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::Diagnostic;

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

/// Complete output of [`super::run_content_guardrails`].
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
