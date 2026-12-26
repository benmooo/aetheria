//! Deterministic color grading and screen transition math mirroring
//! `viewer/src/engine/webgpuPresenter/grading.ts` for CPU/WebGPU parity.

use aetheria_math::{canonicalize_f32, hypot_f32, powf_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MIN_EXPOSURE_EV: f32 = -8.0;
const MAX_EXPOSURE_EV: f32 = 8.0;
const MIN_CONTRAST: f32 = 0.0;
const MAX_CONTRAST: f32 = 4.0;
const MIN_SATURATION: f32 = 0.0;
const MAX_SATURATION: f32 = 4.0;
const MIN_TINT: f32 = 0.0;
const MAX_TINT: f32 = 4.0;
const MAX_CHROMATIC_ABERRATION: f32 = 0.1;
const LUMA_R: f32 = 0.2126;
const LUMA_G: f32 = 0.7152;
const LUMA_B: f32 = 0.0722;
const TRANSITION_EDGE_SOFTNESS: f32 = 0.04;
const IRIS_MAX_RADIUS: f32 = core::f32::consts::FRAC_1_SQRT_2;

fn sanitize_clamped(value: f32, default: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value.clamp(min, max))
    } else {
        default
    }
}

fn sanitize_unit(value: f32, default: f32) -> f32 {
    sanitize_clamped(value, default, 0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() <= f32::EPSILON {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Deterministic post-tonemap color grading configuration.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColorGradingConfig {
    /// Exposure adjustment in EV stops (`-8.0..=8.0`).
    pub exposure_ev: f32,
    /// Contrast multiplier pivoted around mid-grey `0.5` (`0.0..=4.0`).
    pub contrast: f32,
    /// Saturation multiplier relative to Rec.709 luminance (`0.0..=4.0`).
    pub saturation: f32,
    /// Linear RGB tint multiplier (`0.0..=4.0` per channel).
    pub tint_rgb: [f32; 3],
    /// Radial vignette strength (`0.0..=1.0`).
    pub vignette_strength: f32,
    /// Chromatic aberration intensity (`0.0..=0.1`).
    pub chromatic_aberration: f32,
}

impl Default for ColorGradingConfig {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            tint_rgb: [1.0, 1.0, 1.0],
            vignette_strength: 0.0,
            chromatic_aberration: 0.0,
        }
    }
}

impl ColorGradingConfig {
    /// Returns a sanitized copy with non-finite fields replaced by defaults and
    /// finite fields clamped to safe bounds.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let def = Self::default();
        Self {
            exposure_ev: sanitize_clamped(
                self.exposure_ev,
                def.exposure_ev,
                MIN_EXPOSURE_EV,
                MAX_EXPOSURE_EV,
            ),
            contrast: sanitize_clamped(self.contrast, def.contrast, MIN_CONTRAST, MAX_CONTRAST),
            saturation: sanitize_clamped(
                self.saturation,
                def.saturation,
                MIN_SATURATION,
                MAX_SATURATION,
            ),
            tint_rgb: [
                sanitize_clamped(self.tint_rgb[0], def.tint_rgb[0], MIN_TINT, MAX_TINT),
                sanitize_clamped(self.tint_rgb[1], def.tint_rgb[1], MIN_TINT, MAX_TINT),
                sanitize_clamped(self.tint_rgb[2], def.tint_rgb[2], MIN_TINT, MAX_TINT),
            ],
            vignette_strength: sanitize_unit(self.vignette_strength, def.vignette_strength),
            chromatic_aberration: sanitize_clamped(
                self.chromatic_aberration,
                def.chromatic_aberration,
                0.0,
                MAX_CHROMATIC_ABERRATION,
            ),
        }
    }

    /// Applies exposure, tint, contrast, and saturation to a linear RGB triplet,
    /// returning values clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn apply_rgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        let cfg = self.sanitized();
        let exposure_scale = powf_f32(2.0, cfg.exposure_ev);

        let mut r = if rgb[0].is_finite() {
            rgb[0].max(0.0)
        } else {
            0.0
        };
        let mut g = if rgb[1].is_finite() {
            rgb[1].max(0.0)
        } else {
            0.0
        };
        let mut b = if rgb[2].is_finite() {
            rgb[2].max(0.0)
        } else {
            0.0
        };

        // Exposure and tint multiply.
        r = r * exposure_scale * cfg.tint_rgb[0];
        g = g * exposure_scale * cfg.tint_rgb[1];
        b = b * exposure_scale * cfg.tint_rgb[2];

        // Contrast around mid-grey pivot 0.5.
        r = (r - 0.5) * cfg.contrast + 0.5;
        g = (g - 0.5) * cfg.contrast + 0.5;
        b = (b - 0.5) * cfg.contrast + 0.5;

        // Saturation around Rec.709 luminance.
        let luma = LUMA_R * r + LUMA_G * g + LUMA_B * b;
        r = luma + (r - luma) * cfg.saturation;
        g = luma + (g - luma) * cfg.saturation;
        b = luma + (b - luma) * cfg.saturation;

        [
            canonicalize_f32(r.clamp(0.0, 1.0)),
            canonicalize_f32(g.clamp(0.0, 1.0)),
            canonicalize_f32(b.clamp(0.0, 1.0)),
        ]
    }
}

/// Supported full-screen transition shapes.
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
#[serde(rename_all = "snake_case")]
pub enum ScreenTransitionKind {
    /// Uniform full-screen alpha fade.
    #[default]
    Fade,
    /// Horizontal wipe advancing from left (`u = 0`) to right (`u = 1`).
    WipeLeft,
    /// Horizontal wipe advancing from right (`u = 1`) to left (`u = 0`).
    WipeRight,
    /// Circular iris closing toward viewport center `(0.5, 0.5)`.
    Iris,
}

/// Full-screen transition overlay state.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenTransition {
    /// Transition geometry.
    pub kind: ScreenTransitionKind,
    /// Normalized transition progress in `[0.0, 1.0]`.
    pub progress: f32,
    /// Overlay RGBA color; alpha channel modulates maximum opacity.
    pub color_rgba: [f32; 4],
}

impl Default for ScreenTransition {
    fn default() -> Self {
        Self {
            kind: ScreenTransitionKind::Fade,
            progress: 0.0,
            color_rgba: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

impl ScreenTransition {
    /// Constructs a new [`ScreenTransition`] with `progress` clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn new(kind: ScreenTransitionKind, progress: f32, color_rgba: [f32; 4]) -> Self {
        Self {
            kind,
            progress: sanitize_unit(progress, 0.0),
            color_rgba: [
                sanitize_unit(color_rgba[0], 0.0),
                sanitize_unit(color_rgba[1], 0.0),
                sanitize_unit(color_rgba[2], 0.0),
                sanitize_unit(color_rgba[3], 1.0),
            ],
        }
    }

    /// Evaluates overlay alpha coverage in `[0.0, 1.0]` at normalized viewport UV `(u, v)`.
    #[must_use]
    pub fn alpha_at(&self, u: f32, v: f32) -> f32 {
        let p = sanitize_unit(self.progress, 0.0);
        let base_alpha = sanitize_unit(self.color_rgba[3], 1.0);
        if p <= 0.0 || base_alpha <= 0.0 {
            return 0.0;
        }
        if p >= 1.0 {
            return base_alpha;
        }

        let cu = sanitize_unit(u, 0.0);
        let cv = sanitize_unit(v, 0.0);
        let coverage = match self.kind {
            ScreenTransitionKind::Fade => p,
            ScreenTransitionKind::WipeLeft => {
                let edge = p * (1.0 + TRANSITION_EDGE_SOFTNESS);
                1.0 - smoothstep(edge - TRANSITION_EDGE_SOFTNESS, edge, cu)
            }
            ScreenTransitionKind::WipeRight => {
                let edge = p * (1.0 + TRANSITION_EDGE_SOFTNESS);
                1.0 - smoothstep(edge - TRANSITION_EDGE_SOFTNESS, edge, 1.0 - cu)
            }
            ScreenTransitionKind::Iris => {
                let dist = hypot_f32(cu - 0.5, cv - 0.5);
                let radius = (1.0 - p) * IRIS_MAX_RADIUS;
                smoothstep(
                    radius - TRANSITION_EDGE_SOFTNESS,
                    radius + TRANSITION_EDGE_SOFTNESS,
                    dist,
                )
            }
        };

        canonicalize_f32((coverage * base_alpha).clamp(0.0, 1.0))
    }
}
