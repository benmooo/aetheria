//! Multi-target camera framing and screen/world coordinate transforms on [`CameraRig`].

use aetheria_math::canonicalize_f32;

use super::CameraRig;

/// Minimum allowed zoom during automatic target framing.
pub const MIN_FRAME_ZOOM: f32 = 0.05;
/// Maximum allowed zoom during automatic target framing.
pub const MAX_FRAME_ZOOM: f32 = 16.0;

impl CameraRig {
    /// Frames all finite `targets` inside `viewport` `[width, height]` with world-space `padding`
    /// on every side, clamping to `rail_bounds` when present.
    pub fn frame_targets(&mut self, targets: &[[f32; 2]], padding: f32, viewport: [f32; 2]) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut count = 0usize;

        for &[x, y] in targets {
            if x.is_finite() && y.is_finite() {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                count += 1;
            }
        }
        if count == 0 {
            return;
        }

        let vp_w = if viewport[0].is_finite() {
            canonicalize_f32(viewport[0].max(1.0))
        } else {
            self.camera.view_width.max(1.0)
        };
        let vp_h = if viewport[1].is_finite() {
            canonicalize_f32(viewport[1].max(1.0))
        } else {
            self.camera.view_height.max(1.0)
        };
        self.camera.view_width = vp_w;
        self.camera.view_height = vp_h;

        let pad = if padding.is_finite() {
            padding.max(0.0)
        } else {
            0.0
        };
        let box_w = (max_x - min_x) + pad * 2.0;
        let box_h = (max_y - min_y) + pad * 2.0;

        if box_w > 1e-4 || box_h > 1e-4 {
            let zx = if box_w > 1e-4 {
                vp_w / box_w
            } else {
                MAX_FRAME_ZOOM
            };
            let zy = if box_h > 1e-4 {
                vp_h / box_h
            } else {
                MAX_FRAME_ZOOM
            };
            self.camera.zoom = canonicalize_f32(zx.min(zy).clamp(MIN_FRAME_ZOOM, MAX_FRAME_ZOOM));
        }

        let raw_cx = canonicalize_f32((min_x + max_x) * 0.5);
        let raw_cy = canonicalize_f32((min_y + max_y) * 0.5);
        let (cx, cy) = self.clamp_to_rails(raw_cx, raw_cy);
        self.anchor_x = cx;
        self.anchor_y = cy;
        self.camera.center_x = cx;
        self.camera.center_y = cy;
        self.vel_x = 0.0;
        self.vel_y = 0.0;
    }

    /// Converts screen coordinates `[x, y]` in `[0..viewport[0], 0..viewport[1]]` to world space.
    #[must_use]
    pub fn screen_to_world(&self, screen: [f32; 2], viewport: [f32; 2]) -> [f32; 2] {
        let (wx, wy) = self
            .camera
            .screen_to_world(screen[0], screen[1], viewport[0], viewport[1]);
        [wx, wy]
    }

    /// Converts world coordinates `[x, y]` to screen pixel coordinates in `[0..viewport[0], 0..viewport[1]]`.
    #[must_use]
    pub fn world_to_screen(&self, world: [f32; 2], viewport: [f32; 2]) -> [f32; 2] {
        let (sx, sy) = self
            .camera
            .world_to_screen(world[0], world[1], viewport[0], viewport[1]);
        [sx, sy]
    }
}
