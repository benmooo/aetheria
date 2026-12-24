//! 16-byte aligned instanced Uber-SDF primitive batching.

use aetheria_perception::Rgba8;

use crate::types::{BlendMode, MaterialEffect};

/// Analytical SDF / atlas primitive discriminants consumed by `sdf_primitives.wgsl`.
#[repr(u32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum PrimitiveKind {
    /// Axis-aligned filled or stroked rectangle.
    Rect = 0,
    /// Rounded rectangle with per-instance `corner_radius`.
    RoundedRect = 1,
    /// Filled or stroked circle.
    Circle = 2,
    /// Anti-aliased line segment (capsule SDF).
    Line = 3,
    /// Directed arrow (line segment + analytical triangle arrowhead).
    Arrow = 4,
    /// Textured sprite quad sampling the bound atlas.
    TexturedQuad = 5,
    /// Crisp 5×7 bitmap font glyph mask sampling the deterministic font atlas.
    GlyphMask = 6,
    /// Multi-channel signed distance field (MSDF) glyph reconstructed via median-of-3.
    MsdfGlyph = 7,
}

/// 16-byte aligned GPU instance record for instanced Uber-SDF rendering (**112 bytes**).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct GpuPrimitiveInstance {
    /// Bounding center and half-extents in Y-down world space: `(cx, cy, hw, hh)`.
    pub center_half: [f32; 4],
    /// Primitive-specific geometry: `(x0, y0, x1, y1)` for `Line`/`Arrow`, `(cx, cy, radius, rot)` otherwise.
    pub geom: [f32; 4],
    /// Straight-alpha RGBA color normalized to `[0.0, 1.0]`.
    pub color: [f32; 4],
    /// Emissive RGB color + scalar intensity in `.w` (written to MRT `EmissiveMask`).
    pub emissive: [f32; 4],
    /// Atlas UV rectangle `(u0, v0, u1, v1)`.
    pub uv_rect: [f32; 4],
    /// `(stroke_width, corner_radius, is_stroked_flag, aa_softness)`.
    pub params: [f32; 4],
    /// `(primitive_kind, layer_id, flags, reserved)`.
    pub meta: [u32; 4],
}

impl GpuPrimitiveInstance {
    /// Exact byte size guaranteed to be a multiple of 16 bytes.
    pub const BYTE_SIZE: usize = 112;

    /// Builds an MSDF vector glyph instance sampling the bound MSDF atlas with `px_range`.
    #[must_use]
    pub fn msdf_glyph(
        center: [f32; 2],
        half_size: [f32; 2],
        uv_rect: [f32; 4],
        color: [f32; 4],
        px_range: f32,
        layer_id: u32,
    ) -> Self {
        let hw = half_size[0].max(0.25);
        let hh = half_size[1].max(0.25);
        Self {
            center_half: [center[0], center[1], hw, hh],
            geom: [center[0] - hw, center[1] - hh, 0.0, 0.0],
            color,
            emissive: [0.0; 4],
            uv_rect,
            params: [0.0, 0.0, 0.0, px_range.max(1.0)],
            meta: [PrimitiveKind::MsdfGlyph as u32, layer_id, 0, 0],
        }
    }

    /// Returns a copy with per-instance [`MaterialEffect`] flags and parameters packed into `meta[2..4]`.
    #[must_use]
    pub fn with_material_effect(mut self, effect: &MaterialEffect) -> Self {
        let (flags, packed_params) = effect.pack_meta();
        self.meta[2] = flags;
        self.meta[3] = packed_params;
        self
    }

    /// Mutates `meta[2..4]` to apply `effect`.
    pub fn apply_material_effect(&mut self, effect: &MaterialEffect) {
        let (flags, packed_params) = effect.pack_meta();
        self.meta[2] = flags;
        self.meta[3] = packed_params;
    }

    /// Unpacks the [`MaterialEffect`] stored in `meta[2..4]`.
    #[must_use]
    pub fn material_effect(&self) -> MaterialEffect {
        MaterialEffect::unpack_meta(self.meta[2], self.meta[3])
    }

    /// Returns the [`BlendMode`] encoded in `meta[2]`.
    #[inline]
    #[must_use]
    pub const fn blend_mode(&self) -> BlendMode {
        MaterialEffect::blend_mode_from_flags(self.meta[2])
    }
}

/// Converts straight-alpha [`Rgba8`] to linear-ish `[f32; 4]` in `[0.0, 1.0]`.
#[inline]
#[must_use]
pub fn rgba8_to_f32(c: Rgba8) -> [f32; 4] {
    [
        c.r as f32 / 255.0,
        c.g as f32 / 255.0,
        c.b as f32 / 255.0,
        c.a as f32 / 255.0,
    ]
}
