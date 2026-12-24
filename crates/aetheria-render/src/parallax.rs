//! Deterministic multi-layer parallax scrolling and tiled quad emission.

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::batch::{GpuPrimitiveInstance, PrimitiveKind};
use crate::camera::Camera2D;

/// Maximum tiles emitted per axis for a single wrapped [`ParallaxLayer`] (memory safety guard).
const MAX_WRAP_TILES_PER_AXIS: i32 = 64;

/// A single scrolling parallax background/foreground layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParallaxLayer {
    /// Stable identifier used as a deterministic tie-breaker when `z_depth` matches.
    pub name: String,
    /// Scroll factor relative to camera world center (`[0.0, 0.0]` = screen-locked, `[1.0, 1.0]` = world-locked).
    pub scroll_factor: [f32; 2],
    /// Seamlessly tile this layer horizontally across the visible viewport.
    pub wrap_x: bool,
    /// Seamlessly tile this layer vertically across the visible viewport.
    pub wrap_y: bool,
    /// Depth sort key (smaller values render further behind).
    pub z_depth: f32,
    /// Straight-alpha RGBA tint multiplier (`[0.0..=1.0]`).
    pub tint: [f32; 4],
    /// Dimensions `(width, height)` of one tile repeat in world units.
    pub tile_size: [f32; 2],
    /// Base world-space offset applied before parallax scrolling.
    pub offset: [f32; 2],
    /// Atlas UV rectangle `(u0, v0, u1, v1)`.
    pub uv_rect: [f32; 4],
    /// Logical render layer discriminant passed into `GpuPrimitiveInstance::meta[1]`.
    pub layer_id: u32,
}

impl ParallaxLayer {
    /// Creates a new parallax layer with default tint, full UV rect, and no wrapping.
    #[must_use]
    pub fn new(name: impl Into<String>, scroll_factor: [f32; 2], tile_size: [f32; 2]) -> Self {
        let sx = if scroll_factor[0].is_finite() {
            canonicalize_f32(scroll_factor[0])
        } else {
            1.0
        };
        let sy = if scroll_factor[1].is_finite() {
            canonicalize_f32(scroll_factor[1])
        } else {
            1.0
        };
        let tw = if tile_size[0].is_finite() {
            canonicalize_f32(tile_size[0].max(1.0))
        } else {
            128.0
        };
        let th = if tile_size[1].is_finite() {
            canonicalize_f32(tile_size[1].max(1.0))
        } else {
            128.0
        };
        Self {
            name: name.into(),
            scroll_factor: [sx, sy],
            wrap_x: false,
            wrap_y: false,
            z_depth: 0.0,
            tint: [1.0, 1.0, 1.0, 1.0],
            tile_size: [tw, th],
            offset: [0.0, 0.0],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            layer_id: 0,
        }
    }

    /// Configures horizontal and vertical seamless wrapping.
    #[must_use]
    pub const fn with_wrap(mut self, wrap_x: bool, wrap_y: bool) -> Self {
        self.wrap_x = wrap_x;
        self.wrap_y = wrap_y;
        self
    }

    /// Sets the depth sorting coordinate (lower draws first / further back).
    #[must_use]
    pub fn with_z_depth(mut self, z_depth: f32) -> Self {
        if z_depth.is_finite() {
            self.z_depth = canonicalize_f32(z_depth);
        }
        self
    }

    /// Sets the straight-alpha RGBA tint multiplier.
    #[must_use]
    pub fn with_tint(mut self, tint: [f32; 4]) -> Self {
        self.tint = tint.map(|c| {
            if c.is_finite() {
                canonicalize_f32(c.clamp(0.0, 1.0))
            } else {
                0.0
            }
        });
        self
    }

    /// Sets the base world-space offset.
    #[must_use]
    pub fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset = [
            if x.is_finite() {
                canonicalize_f32(x)
            } else {
                0.0
            },
            if y.is_finite() {
                canonicalize_f32(y)
            } else {
                0.0
            },
        ];
        self
    }

    /// Sets the atlas UV rectangle `(u0, v0, u1, v1)`.
    #[must_use]
    pub fn with_uv_rect(mut self, uv_rect: [f32; 4]) -> Self {
        self.uv_rect = uv_rect.map(canonicalize_f32);
        self
    }

    /// Sets the render layer ID written to `meta[1]`.
    #[must_use]
    pub const fn with_layer_id(mut self, layer_id: u32) -> Self {
        self.layer_id = layer_id;
        self
    }

    /// Computes the scrolled world-space anchor origin for `camera`.
    ///
    /// When `wrap_x`/`wrap_y` is enabled, wraps the phase into `[0, tile_size)` using
    /// deterministic Euclidean remainder so tiles stay anchored seamlessly at all coordinates.
    #[must_use]
    pub fn sample_origin(&self, camera: &Camera2D) -> (f32, f32) {
        let (min_x, min_y, _, _) = camera.visible_bounds();
        let cam_cx = camera.center_x + camera.shake_offset_x;
        let cam_cy = camera.center_y + camera.shake_offset_y;
        let shift_x = cam_cx * (1.0 - self.scroll_factor[0]) + self.offset[0];
        let shift_y = cam_cy * (1.0 - self.scroll_factor[1]) + self.offset[1];

        let origin_x = if self.wrap_x {
            let phase = (min_x - shift_x).rem_euclid(self.tile_size[0]);
            min_x - phase
        } else {
            shift_x
        };
        let origin_y = if self.wrap_y {
            let phase = (min_y - shift_y).rem_euclid(self.tile_size[1]);
            min_y - phase
        } else {
            shift_y
        };
        (canonicalize_f32(origin_x), canonicalize_f32(origin_y))
    }

    /// Emits textured quad instances covering `camera`'s visible bounds.
    pub fn emit_instances(&self, camera: &Camera2D, out: &mut Vec<GpuPrimitiveInstance>) {
        let (_, _, max_x, max_y) = camera.visible_bounds();
        let tw = self.tile_size[0].max(1.0);
        let th = self.tile_size[1].max(1.0);
        let hw = tw * 0.5;
        let hh = th * 0.5;
        let (ox, oy) = self.sample_origin(camera);

        let cols = if self.wrap_x {
            (((max_x - ox) / tw).ceil() as i32).clamp(1, MAX_WRAP_TILES_PER_AXIS)
        } else {
            1
        };
        let rows = if self.wrap_y {
            (((max_y - oy) / th).ceil() as i32).clamp(1, MAX_WRAP_TILES_PER_AXIS)
        } else {
            1
        };

        for r in 0..rows {
            let top = oy + r as f32 * th;
            for c in 0..cols {
                let left = ox + c as f32 * tw;
                let cx = canonicalize_f32(left + hw);
                let cy = canonicalize_f32(top + hh);
                out.push(GpuPrimitiveInstance {
                    center_half: [cx, cy, hw, hh],
                    geom: [cx, cy, 0.0, 0.0],
                    color: self.tint,
                    emissive: [0.0; 4],
                    uv_rect: self.uv_rect,
                    params: [0.0, 0.0, 0.0, 1.0],
                    meta: [PrimitiveKind::TexturedQuad as u32, self.layer_id, 0, 0],
                });
            }
        }
    }
}

/// Ordered collection of [`ParallaxLayer`]s sorted deterministically back-to-front by `(z_depth, name)`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParallaxStack {
    layers: Vec<ParallaxLayer>,
}

impl ParallaxStack {
    /// Creates an empty parallax stack.
    #[must_use]
    pub const fn new() -> Self {
        Self { layers: Vec::new() }
    }

    /// Appends a layer to the stack.
    pub fn push(&mut self, layer: ParallaxLayer) {
        self.layers.push(layer);
    }

    /// Number of registered layers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    /// Returns `true` when the stack contains no layers.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Removes all layers from the stack.
    pub fn clear(&mut self) {
        self.layers.clear();
    }

    /// Returns layer references sorted back-to-front by `(z_depth, name)`.
    #[must_use]
    pub fn sorted_layers(&self) -> Vec<&ParallaxLayer> {
        let mut refs: Vec<&ParallaxLayer> = self.layers.iter().collect();
        refs.sort_by(|a, b| {
            a.z_depth
                .total_cmp(&b.z_depth)
                .then_with(|| a.name.cmp(&b.name))
        });
        refs
    }

    /// Emits all parallax layer quads in deterministic back-to-front order for `camera`.
    #[must_use]
    pub fn emit_instances(&self, camera: &Camera2D) -> Vec<GpuPrimitiveInstance> {
        let mut out = Vec::new();
        for layer in self.sorted_layers() {
            layer.emit_instances(camera, &mut out);
        }
        out
    }
}
