use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use aetheria_perception::{FONT_HEIGHT, FONT_WIDTH, glyph_rows};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Width in pixels of the embedded deterministic 5×7 ASCII bitmap font atlas (`16 × 6`).
pub const FONT_ATLAS_WIDTH: u32 = 16 * 6;
/// Height in pixels of the embedded deterministic 5×7 ASCII bitmap font atlas (`6 × 8`).
pub const FONT_ATLAS_HEIGHT: u32 = 6 * 8;

/// Dynamic 2D point or spot light evaluated in `lighting_2d.wgsl`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneLight2D {
    /// World X position (Y-down).
    pub x: f32,
    /// World Y position (Y-down).
    pub y: f32,
    /// Maximum attenuation radius in world units.
    pub radius: f32,
    /// Distance falloff exponent (`>= 1.0`).
    pub falloff: f32,
    /// Linear RGB color (`[0.0..=1.0]`).
    pub color: [f32; 3],
    /// HDR intensity multiplier.
    pub intensity: f32,
    /// Normalized spot direction `(dx, dy)` (ignored when `cos_half_angle <= -1.0`).
    pub dir: [f32; 2],
    /// Cosine of spot half-angle (`-1.0` = omnidirectional point light).
    pub cos_half_angle: f32,
    /// Enables analytical 2D SDF soft-shadow raymarching against wall occluders.
    pub casts_shadows: bool,
}

impl SceneLight2D {
    /// Creates an omnidirectional point light.
    #[must_use]
    pub const fn point(
        x: f32,
        y: f32,
        radius: f32,
        color: [f32; 3],
        intensity: f32,
        casts_shadows: bool,
    ) -> Self {
        Self {
            x,
            y,
            radius,
            falloff: 1.8,
            color,
            intensity,
            dir: [1.0, 0.0],
            cos_half_angle: -1.0,
            casts_shadows,
        }
    }

    /// Converts to GPU storage buffer layout (48 bytes, 16-byte aligned).
    #[must_use]
    pub fn to_gpu(&self) -> GpuLight2D {
        GpuLight2D {
            pos_radius: [
                canonicalize_f32(self.x),
                canonicalize_f32(self.y),
                canonicalize_f32(self.radius.max(1.0)),
                canonicalize_f32(self.falloff.max(1.0)),
            ],
            color_int: [
                canonicalize_f32(self.color[0]),
                canonicalize_f32(self.color[1]),
                canonicalize_f32(self.color[2]),
                canonicalize_f32(self.intensity.max(0.0)),
            ],
            dir_cone: [
                canonicalize_f32(self.dir[0]),
                canonicalize_f32(self.dir[1]),
                canonicalize_f32(self.cos_half_angle),
                if self.casts_shadows { 1.0 } else { 0.0 },
            ],
        }
    }
}

/// 16-byte aligned GPU light record (48 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct GpuLight2D {
    /// `(x, y, radius, falloff)`.
    pub pos_radius: [f32; 4],
    /// `(r, g, b, intensity)`.
    pub color_int: [f32; 4],
    /// `(dir_x, dir_y, cos_half_angle, casts_shadows)`.
    pub dir_cone: [f32; 4],
}

/// Axis-aligned shadow-casting occluder box in Y-down world space.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShadowOccluder2D {
    /// Left bound.
    pub min_x: f32,
    /// Top bound.
    pub min_y: f32,
    /// Right bound.
    pub max_x: f32,
    /// Bottom bound.
    pub max_y: f32,
}

impl ShadowOccluder2D {
    /// Converts to 16-byte aligned GPU storage layout (16 bytes).
    #[must_use]
    pub fn to_gpu(&self) -> GpuOccluder2D {
        GpuOccluder2D {
            aabb: [
                canonicalize_f32(self.min_x),
                canonicalize_f32(self.min_y),
                canonicalize_f32(self.max_x),
                canonicalize_f32(self.max_y),
            ],
        }
    }
}

/// 16-byte aligned GPU occluder record (16 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct GpuOccluder2D {
    /// `(min_x, min_y, max_x, max_y)`.
    pub aabb: [f32; 4],
}

/// Ambient and SDF soft-shadow lighting parameters.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LightingConfig {
    /// Ambient light RGB color.
    pub ambient_color: [f32; 3],
    /// Ambient light intensity scalar.
    pub ambient_intensity: f32,
    /// Penumbra softness factor `k` passed to analytical SDF raymarching.
    pub shadow_softness: f32,
    /// Subtle indirect bounce illumination lifting deep shadows.
    pub gi_bounce: f32,
    /// Maximum raymarch steps per light/pixel.
    pub shadow_steps: u32,
}

impl Default for LightingConfig {
    fn default() -> Self {
        Self {
            ambient_color: [0.32, 0.38, 0.56],
            ambient_intensity: 0.42,
            shadow_softness: 8.0,
            gi_bounce: 0.35,
            shadow_steps: 24,
        }
    }
}

/// UV sub-rectangle inside a [`SpriteAtlas`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AtlasRegion {
    /// Normalized left UV.
    pub u0: f32,
    /// Normalized top UV.
    pub v0: f32,
    /// Normalized right UV.
    pub u1: f32,
    /// Normalized bottom UV.
    pub v1: f32,
    /// Source width in pixels.
    pub width_px: u32,
    /// Source height in pixels.
    pub height_px: u32,
}

/// Deterministic CPU/GPU texture atlas storing RGBA8 pixel data and named regions.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteAtlas {
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA8 pixels (`width * height * 4`).
    pub rgba: Vec<u8>,
    /// Named UV regions keyed canonically by ASCII/string ID.
    pub regions: BTreeMap<String, AtlasRegion>,
}

impl SpriteAtlas {
    /// Builds the deterministic `96×48` 5×7 printable-ASCII bitmap font atlas
    /// directly from [`aetheria_perception::glyph_rows`] (zero host OS fonts).
    #[must_use]
    pub fn build_font_atlas() -> Self {
        let w = FONT_ATLAS_WIDTH;
        let h = FONT_ATLAS_HEIGHT;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let mut regions = BTreeMap::new();

        for code in 0x20u8..=0x7Eu8 {
            let idx = (code - 0x20) as u32;
            let col = idx % 16;
            let row = idx / 16;
            let cell_x = col * 6;
            let cell_y = row * 8;
            let ch = code as char;
            let rows = glyph_rows(ch);

            for (gy, bits) in rows.iter().enumerate() {
                for gx in 0..FONT_WIDTH {
                    let on = ((bits >> (FONT_WIDTH - 1 - gx)) & 1) != 0;
                    if on {
                        let px = cell_x + gx;
                        let py = cell_y + gy as u32;
                        let offset = ((py * w + px) * 4) as usize;
                        rgba[offset] = 255;
                        rgba[offset + 1] = 255;
                        rgba[offset + 2] = 255;
                        rgba[offset + 3] = 255;
                    }
                }
            }

            regions.insert(
                ch.to_string(),
                AtlasRegion {
                    u0: cell_x as f32 / w as f32,
                    v0: cell_y as f32 / h as f32,
                    u1: (cell_x + FONT_WIDTH) as f32 / w as f32,
                    v1: (cell_y + FONT_HEIGHT) as f32 / h as f32,
                    width_px: FONT_WIDTH,
                    height_px: FONT_HEIGHT,
                },
            );
        }

        Self {
            width: w,
            height: h,
            rgba,
            regions,
        }
    }

    /// Returns the UV rect `(u0, v0, u1, v1)` for ASCII character `ch` (fallback `?`).
    #[must_use]
    pub fn glyph_uv(&self, ch: char) -> [f32; 4] {
        let code = if (' '..='~').contains(&ch) {
            ch as u8
        } else {
            b'?'
        };
        let idx = (code - 0x20) as u32;
        let col = idx % 16;
        let row = idx / 16;
        let cell_x = col * 6;
        let cell_y = row * 8;
        [
            cell_x as f32 / self.width as f32,
            cell_y as f32 / self.height as f32,
            (cell_x + FONT_WIDTH) as f32 / self.width as f32,
            (cell_y + FONT_HEIGHT) as f32 / self.height as f32,
        ]
    }
}
