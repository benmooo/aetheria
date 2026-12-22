//! Camera projection modes and Y-down 2D camera math (`ADR-0005` §2).

use aetheria_math::canonicalize_f32;
use aetheria_perception::RectF32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Camera projection mode (keeps a clean 3D-extensible seam on the renderer).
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
pub enum ProjectionMode {
    /// Pixel-exact Y-down 2D orthographic projection (`+X` East, `+Y` South).
    #[default]
    Ortho2D,
    /// Future 3D perspective projection seam (Horizon 3+).
    Perspective3D,
}

/// Y-down 2D orthographic camera matching `ADR-0005` §2 world coordinates.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Camera2D {
    /// Projection mode (`Ortho2D` by default).
    pub projection: ProjectionMode,
    /// World-space viewport center X.
    pub center_x: f32,
    /// World-space viewport center Y.
    pub center_y: f32,
    /// Visible world width before zoom.
    pub view_width: f32,
    /// Visible world height before zoom.
    pub view_height: f32,
    /// Zoom multiplier (`1.0` = unzoomed; `> 1.0` zooms in).
    pub zoom: f32,
    /// Purely cosmetic screen-shake X offset in world units.
    pub shake_offset_x: f32,
    /// Purely cosmetic screen-shake Y offset in world units.
    pub shake_offset_y: f32,
}

impl Default for Camera2D {
    fn default() -> Self {
        Self::from_viewport(RectF32::new(0.0, 0.0, 320.0, 240.0))
    }
}

impl Camera2D {
    /// Creates a Y-down 2D camera framing `viewport` exactly.
    #[must_use]
    pub fn from_viewport(viewport: RectF32) -> Self {
        let (cx, cy) = viewport.center();
        Self {
            projection: ProjectionMode::Ortho2D,
            center_x: canonicalize_f32(cx),
            center_y: canonicalize_f32(cy),
            view_width: canonicalize_f32(viewport.w.max(1.0)),
            view_height: canonicalize_f32(viewport.h.max(1.0)),
            zoom: 1.0,
            shake_offset_x: 0.0,
            shake_offset_y: 0.0,
        }
    }

    /// Returns a copy with a purely visual camera shake offset applied.
    #[must_use]
    pub fn with_shake(mut self, offset_x: f32, offset_y: f32) -> Self {
        self.shake_offset_x = if offset_x.is_finite() {
            canonicalize_f32(offset_x)
        } else {
            0.0
        };
        self.shake_offset_y = if offset_y.is_finite() {
            canonicalize_f32(offset_y)
        } else {
            0.0
        };
        self
    }

    /// Returns the effective visible world-space Y-down bounds `(min_x, min_y, max_x, max_y)`.
    #[must_use]
    pub fn visible_bounds(&self) -> (f32, f32, f32, f32) {
        let z = self.zoom.max(0.001);
        let hw = self.view_width / (2.0 * z);
        let hh = self.view_height / (2.0 * z);
        let cx = self.center_x + self.shake_offset_x;
        let cy = self.center_y + self.shake_offset_y;
        (
            canonicalize_f32(cx - hw),
            canonicalize_f32(cy - hh),
            canonicalize_f32(cx + hw),
            canonicalize_f32(cy + hh),
        )
    }

    /// Converts a world-space Y-down point `(x, y)` into `wgpu` NDC `[-1, 1]` (`+Y` up in NDC).
    #[must_use]
    pub fn world_to_ndc(&self, x: f32, y: f32) -> (f32, f32) {
        let (min_x, min_y, max_x, max_y) = self.visible_bounds();
        let w = (max_x - min_x).max(1e-5);
        let h = (max_y - min_y).max(1e-5);
        let nx = ((x - min_x) / w) * 2.0 - 1.0;
        // Y-down world maps top (`min_y`) -> NDC `+1`, bottom (`max_y`) -> NDC `-1`.
        let ny = 1.0 - ((y - min_y) / h) * 2.0;
        (canonicalize_f32(nx), canonicalize_f32(ny))
    }

    /// Converts normalized screen pixels `(px, py)` in `[0..width, 0..height]` to Y-down world coords.
    #[must_use]
    pub fn screen_to_world(&self, px: f32, py: f32, target_w: f32, target_h: f32) -> (f32, f32) {
        let (min_x, min_y, max_x, max_y) = self.visible_bounds();
        let tw = target_w.max(1.0);
        let th = target_h.max(1.0);
        let wx = min_x + (px / tw) * (max_x - min_x);
        let wy = min_y + (py / th) * (max_y - min_y);
        (canonicalize_f32(wx), canonicalize_f32(wy))
    }

    /// Returns a 16-byte aligned GPU camera uniform buffer payload.
    #[must_use]
    pub fn to_uniform(
        &self,
        target_width: u32,
        target_height: u32,
        frame_index: u32,
    ) -> GpuCameraUniform {
        let (min_x, min_y, max_x, max_y) = self.visible_bounds();
        let tw = target_width.max(1) as f32;
        let th = target_height.max(1) as f32;
        GpuCameraUniform {
            bounds: [min_x, min_y, max_x, max_y],
            viewport_px: [tw, th, 1.0 / tw, 1.0 / th],
            shake_zoom_time: [
                self.shake_offset_x,
                self.shake_offset_y,
                canonicalize_f32(self.zoom.max(0.001)),
                frame_index as f32,
            ],
        }
    }
}

/// 16-byte aligned uniform block uploaded to WGSL camera bindings (48 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct GpuCameraUniform {
    /// Visible Y-down world bounds: `(min_x, min_y, max_x, max_y)`.
    pub bounds: [f32; 4],
    /// Render target size and reciprocals: `(width, height, 1/width, 1/height)`.
    pub viewport_px: [f32; 4],
    /// `(shake_x, shake_y, zoom, frame_index_f32)`.
    pub shake_zoom_time: [f32; 4],
}
