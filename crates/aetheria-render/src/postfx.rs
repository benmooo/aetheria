//! Tonemapping, Dual-Kawase bloom, and cinematic post-processing configuration.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// HDR-to-LDR tonemapping curve applied in `post_tonemap_pass`.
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
pub enum TonemapOperator {
    /// Modern AgX look-transform tonemapper (preserves highlights without hue skew).
    #[default]
    AgX,
    /// Narkowicz ACES Filmic approximation.
    AcesFilmic,
    /// Classic Reinhard operator (`x / (1 + x)`).
    Reinhard,
    /// Bypass curve (identity clamp) for crisp debug views.
    Linear,
}

impl TonemapOperator {
    /// Numeric discriminant passed into `post_agx.wgsl`.
    #[must_use]
    pub const fn id(self) -> u32 {
        match self {
            Self::AgX => 0,
            Self::AcesFilmic => 1,
            Self::Reinhard => 2,
            Self::Linear => 3,
        }
    }
}

/// Dual-Kawase HDR bloom pass parameters.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BloomConfig {
    /// Enables the bloom downsample/upsample passes in the render graph.
    pub enabled: bool,
    /// Luminance threshold above which pixels contribute to bloom.
    pub threshold: f32,
    /// Soft knee transition width around `threshold`.
    pub knee: f32,
    /// Additive bloom composite strength.
    pub intensity: f32,
    /// Number of Dual-Kawase downsample mip steps (`1..=3`).
    pub mip_levels: u32,
}

impl Default for BloomConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            threshold: 0.85,
            knee: 0.35,
            intensity: 0.32,
            mip_levels: 3,
        }
    }
}

/// Complete lighting & post-processing pipeline configuration.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PostFxConfig {
    /// Selected HDR->LDR tonemapping curve.
    pub tonemap: TonemapOperator,
    /// Exposure multiplier applied before tonemapping.
    pub exposure: f32,
    /// Dual-Kawase bloom settings.
    pub bloom: BloomConfig,
    /// Subtle radial edge vignette strength (`0.0..=1.0`).
    pub vignette_strength: f32,
    /// Chromatic aberration strength (modulated further by camera shake).
    pub chromatic_aberration: f32,
    /// CRT/retro scanline intensity (`0.0..=1.0`).
    pub scanline_intensity: f32,
    /// Deterministic pixel-hashed film grain amplitude (`0.0..=0.2`).
    pub film_grain: f32,
    /// Enables analytical 2D SDF soft-shadow lighting pass.
    pub enable_lighting: bool,
    /// Enables optional `Normal2D` (`Rgba8Unorm`) MRT G-buffer attachment and normal-mapped shading.
    #[serde(default)]
    pub enable_normal_maps: bool,
    /// Enables presentation-only `particle_pass` between tonemapping and debug overlays.
    #[serde(default)]
    pub enable_particles: bool,
}

impl Default for PostFxConfig {
    fn default() -> Self {
        Self::studio_default()
    }
}

impl PostFxConfig {
    /// Zero-distortion crisp debug preset matching Tier-1 semantic legibility.
    #[must_use]
    pub const fn crisp_debug() -> Self {
        Self {
            tonemap: TonemapOperator::Linear,
            exposure: 1.0,
            bloom: BloomConfig {
                enabled: false,
                threshold: 1.0,
                knee: 0.0,
                intensity: 0.0,
                mip_levels: 1,
            },
            vignette_strength: 0.0,
            chromatic_aberration: 0.0,
            scanline_intensity: 0.0,
            film_grain: 0.0,
            enable_lighting: false,
            enable_normal_maps: false,
            enable_particles: false,
        }
    }

    /// Balanced studio look with AgX tonemapping, gentle bloom, and dynamic lighting.
    #[must_use]
    pub const fn studio_default() -> Self {
        Self {
            tonemap: TonemapOperator::AgX,
            exposure: 1.05,
            bloom: BloomConfig {
                enabled: true,
                threshold: 0.85,
                knee: 0.35,
                intensity: 0.28,
                mip_levels: 3,
            },
            vignette_strength: 0.18,
            chromatic_aberration: 0.002,
            scanline_intensity: 0.0,
            film_grain: 0.012,
            enable_lighting: true,
            enable_normal_maps: true,
            enable_particles: true,
        }
    }

    /// High-contrast roguelike dungeon preset with dramatic soft shadows, bloom & AgX.
    #[must_use]
    pub const fn cinematic_dungeon() -> Self {
        Self {
            tonemap: TonemapOperator::AgX,
            exposure: 1.18,
            bloom: BloomConfig {
                enabled: true,
                threshold: 0.65,
                knee: 0.4,
                intensity: 0.45,
                mip_levels: 3,
            },
            vignette_strength: 0.34,
            chromatic_aberration: 0.004,
            scanline_intensity: 0.04,
            film_grain: 0.02,
            enable_lighting: true,
            enable_normal_maps: true,
            enable_particles: true,
        }
    }

    /// Resolves a preset by wire name (`"crisp_debug"`, `"studio_default"`, `"cinematic_dungeon"`).
    #[must_use]
    pub fn from_preset_name(name: &str) -> Option<Self> {
        match name {
            "crisp_debug" | "debug" => Some(Self::crisp_debug()),
            "studio_default" | "studio" => Some(Self::studio_default()),
            "cinematic_dungeon" | "cinematic" => Some(Self::cinematic_dungeon()),
            _ => None,
        }
    }
}
