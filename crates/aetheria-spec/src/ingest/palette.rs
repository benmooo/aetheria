//! Deterministic CIE76 Lab palette checking and ordered-dither quantization.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{canonicalize_f32, canonicalize_f64, powf_f64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::assets::PaletteDef;
use crate::diagnostic::{Diagnostic, DiagnosticSeverity};
use crate::guardrails::{Rgb8, RgbaImage};

use super::config::{DitherMode, PaletteMode};

/// Normalized 4×4 Bayer ordered dithering threshold matrix (`0..16`).
const BAYER_4X4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Perceptual CIE 1976 L*a*b* color (D65 reference white) computed with `libm`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LabColor {
    /// Lightness (`0.0..=100.0`).
    pub l: f64,
    /// Green–red opponent axis.
    pub a: f64,
    /// Blue–yellow opponent axis.
    pub b: f64,
}

#[inline]
fn srgb_to_linear(channel: u8) -> f64 {
    let s = (channel as f64) / 255.0;
    if s <= 0.04045 {
        canonicalize_f64(s / 12.92)
    } else {
        canonicalize_f64(powf_f64((s + 0.055) / 1.055, 2.4))
    }
}

#[inline]
fn lab_f(t: f64) -> f64 {
    const DELTA: f64 = 6.0 / 29.0;
    const DELTA_CUBED: f64 = DELTA * DELTA * DELTA;
    const INV_3_DELTA_SQ: f64 = 1.0 / (3.0 * DELTA * DELTA);
    if t > DELTA_CUBED {
        canonicalize_f64(powf_f64(t, 1.0 / 3.0))
    } else {
        canonicalize_f64(t * INV_3_DELTA_SQ + (4.0 / 29.0))
    }
}

/// Deterministically converts an sRGB [`Rgb8`] swatch into CIE L*a*b* (D65) using `libm`.
#[must_use]
pub fn rgb_to_lab(rgb: Rgb8) -> LabColor {
    let r = srgb_to_linear(rgb.r);
    let g = srgb_to_linear(rgb.g);
    let b = srgb_to_linear(rgb.b);

    // sRGB -> CIE XYZ (D65 illuminant, normalized to Y_n = 1.0).
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = 0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b;

    const XN: f64 = 0.950_47;
    const YN: f64 = 1.000_00;
    const ZN: f64 = 1.088_83;

    let fx = lab_f(x / XN);
    let fy = lab_f(y / YN);
    let fz = lab_f(z / ZN);

    LabColor {
        l: canonicalize_f64(116.0 * fy - 16.0),
        a: canonicalize_f64(500.0 * (fx - fy)),
        b: canonicalize_f64(200.0 * (fy - fz)),
    }
}

/// Computes squared CIE76 Lab distance `(ΔL)² + (Δa)² + (Δb)²`.
#[must_use]
pub fn cie76_delta_e_sq(c1: LabColor, c2: LabColor) -> f64 {
    let dl = c1.l - c2.l;
    let da = c1.a - c2.a;
    let db = c1.b - c2.b;
    canonicalize_f64(dl * dl + da * da + db * db)
}

/// Computes CIE76 Lab perceptual distance `ΔE*ab`.
#[must_use]
pub fn cie76_delta_e(c1: LabColor, c2: LabColor) -> f64 {
    canonicalize_f64(cie76_delta_e_sq(c1, c2).sqrt())
}

/// Summary statistics produced by CIE76 Lab palette checking/quantization.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaletteCheckStats {
    /// Distinct opaque colors observed before processing.
    pub distinct_colors_before: u32,
    /// Distinct opaque colors present after processing.
    pub distinct_colors_after: u32,
    /// Count of opaque pixels whose nearest swatch exceeded `max_palette_distance_sq`.
    pub outlier_pixels: u64,
    /// Maximum observed squared CIE76 Lab distance (`ΔE²`).
    pub max_delta_e_sq: f32,
    /// Number of pixels modified by quantization.
    pub quantized_pixels: u64,
}

fn nearest_palette_swatch(color: Rgb8, swatches: &[(Rgb8, LabColor)]) -> (Rgb8, f64) {
    let target = rgb_to_lab(color);
    let mut best_rgb = swatches[0].0;
    let mut best_d2 = cie76_delta_e_sq(target, swatches[0].1);
    for &(sw_rgb, sw_lab) in &swatches[1..] {
        let d2 = cie76_delta_e_sq(target, sw_lab);
        if d2 < best_d2 || (d2 == best_d2 && sw_rgb < best_rgb) {
            best_d2 = d2;
            best_rgb = sw_rgb;
        }
    }
    (best_rgb, best_d2)
}

/// Checks or quantizes an [`RgbaImage`] against `[palette].allowed_hex` using deterministic
/// `libm` CIE76 Lab distance.
#[allow(clippy::too_many_arguments)]
pub fn check_or_quantize_palette(
    file: &str,
    asset_id: &str,
    image: &mut RgbaImage,
    palette: &PaletteDef,
    alpha_threshold: u8,
    max_palette_distance_sq: f32,
    mode: PaletteMode,
    dither: DitherMode,
    dither_strength: f32,
    out_diagnostics: &mut Vec<Diagnostic>,
) -> PaletteCheckStats {
    let mut stats = PaletteCheckStats::default();
    let mut swatches: Vec<(Rgb8, LabColor)> = palette
        .allowed_hex
        .iter()
        .filter_map(|hex| Rgb8::parse_hex(hex).map(|rgb| (rgb, rgb_to_lab(rgb))))
        .collect();
    // Deduplicate canonically so tie-breaking is deterministic regardless of manifest order.
    swatches.sort_by_key(|(rgb, _)| *rgb);
    swatches.dedup_by_key(|(rgb, _)| *rgb);

    let mut distinct_before: BTreeSet<Rgb8> = BTreeSet::new();
    for px in image.rgba.as_chunks::<4>().0 {
        if px[3] >= alpha_threshold {
            distinct_before.insert(Rgb8::new(px[0], px[1], px[2]));
        }
    }
    stats.distinct_colors_before = distinct_before.len() as u32;

    if swatches.is_empty() {
        stats.distinct_colors_after = stats.distinct_colors_before;
        return stats;
    }

    let max_d2 = canonicalize_f64((max_palette_distance_sq.max(0.0)) as f64);
    let spread = if dither_strength.is_finite() {
        dither_strength.clamp(0.0, 64.0) as f64
    } else {
        0.0
    };

    // Report mode checks unique opaque colors without mutating pixels.
    let mut reported_outliers: BTreeMap<Rgb8, (Rgb8, f64)> = BTreeMap::new();
    let mut max_d2_seen: f64 = 0.0;
    let w = image.width as usize;

    for y in 0..image.height as usize {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let a = image.rgba[idx + 3];
            if a < alpha_threshold {
                continue;
            }
            let orig = Rgb8::new(image.rgba[idx], image.rgba[idx + 1], image.rgba[idx + 2]);
            let (_, orig_d2) = nearest_palette_swatch(orig, &swatches);
            if orig_d2 > max_d2_seen {
                max_d2_seen = orig_d2;
            }
            if orig_d2 > max_d2 {
                stats.outlier_pixels = stats.outlier_pixels.saturating_add(1);
                if matches!(mode, PaletteMode::Report) {
                    reported_outliers
                        .entry(orig)
                        .or_insert_with(|| nearest_palette_swatch(orig, &swatches));
                }
            }

            if matches!(mode, PaletteMode::Quantize) {
                let query = match dither {
                    DitherMode::None => orig,
                    DitherMode::Bayer4x4 => {
                        let threshold = (BAYER_4X4[y & 3][x & 3] as f64 + 0.5) / 16.0 - 0.5;
                        let delta = threshold * spread;
                        let adj =
                            |c: u8| -> u8 { ((c as f64) + delta).round().clamp(0.0, 255.0) as u8 };
                        Rgb8::new(adj(orig.r), adj(orig.g), adj(orig.b))
                    }
                };
                let (snapped, _) = nearest_palette_swatch(query, &swatches);
                if snapped != orig {
                    image.rgba[idx] = snapped.r;
                    image.rgba[idx + 1] = snapped.g;
                    image.rgba[idx + 2] = snapped.b;
                    stats.quantized_pixels = stats.quantized_pixels.saturating_add(1);
                }
            }
        }
    }

    stats.max_delta_e_sq = canonicalize_f32(max_d2_seen as f32);

    let mut distinct_after: BTreeSet<Rgb8> = BTreeSet::new();
    for px in image.rgba.as_chunks::<4>().0 {
        if px[3] >= alpha_threshold {
            distinct_after.insert(Rgb8::new(px[0], px[1], px[2]));
        }
    }
    stats.distinct_colors_after = distinct_after.len() as u32;

    if stats.distinct_colors_after > palette.max_colors {
        out_diagnostics.push(Diagnostic::new(
            file,
            1,
            1,
            "palette_color_cap_exceeded",
            DiagnosticSeverity::Error,
            format!(
                "Asset `{asset_id}` uses {} distinct opaque colors, exceeding palette max_colors = {}.",
                stats.distinct_colors_after, palette.max_colors
            ),
            "Enable --quantize or raise [palette].max_colors in assets/manifest.toml.",
        ));
    }

    for (color, (nearest, d2)) in reported_outliers {
        out_diagnostics.push(Diagnostic::new(
            file,
            1,
            1,
            "palette_lab_outlier",
            DiagnosticSeverity::Warn,
            format!(
                "Asset `{asset_id}` color {} exceeds CIE76 Lab budget (ΔE² = {:.2} > {:.2}, ΔE = {:.2}).",
                color.to_hex(),
                d2,
                max_d2,
                d2.sqrt()
            ),
            format!(
                "Run with --quantize to snap {} to nearest allowed swatch {} or update [palette].allowed_hex.",
                color.to_hex(),
                nearest.to_hex()
            ),
        ));
    }

    stats
}
