//! Camera projection modes and Y-down 2D camera math (`ADR-0005` §2).

mod framing;

use aetheria_math::{canonicalize_f32, cos_f32, exp_f32, sin_f32};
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
        let tw = if target_w.is_finite() {
            target_w.max(1.0)
        } else {
            1.0
        };
        let th = if target_h.is_finite() {
            target_h.max(1.0)
        } else {
            1.0
        };
        let sx = if px.is_finite() { px } else { 0.0 };
        let sy = if py.is_finite() { py } else { 0.0 };
        let wx = min_x + (sx / tw) * (max_x - min_x);
        let wy = min_y + (sy / th) * (max_y - min_y);
        (canonicalize_f32(wx), canonicalize_f32(wy))
    }

    /// Converts Y-down world coordinates `(wx, wy)` to screen pixels in `[0..width, 0..height]`.
    #[must_use]
    pub fn world_to_screen(&self, wx: f32, wy: f32, target_w: f32, target_h: f32) -> (f32, f32) {
        let (min_x, min_y, max_x, max_y) = self.visible_bounds();
        let tw = if target_w.is_finite() {
            target_w.max(1.0)
        } else {
            1.0
        };
        let th = if target_h.is_finite() {
            target_h.max(1.0)
        } else {
            1.0
        };
        let w = (max_x - min_x).max(1e-5);
        let h = (max_y - min_y).max(1e-5);
        let px = if wx.is_finite() { wx } else { min_x };
        let py = if wy.is_finite() { wy } else { min_y };
        let sx = ((px - min_x) / w) * tw;
        let sy = ((py - min_y) / h) * th;
        (canonicalize_f32(sx), canonicalize_f32(sy))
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

/// World-space rectangular rail bounds clamping the visible camera viewport.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraRailBounds {
    /// Minimum allowed world X visible edge.
    pub min_x: f32,
    /// Minimum allowed world Y visible edge.
    pub min_y: f32,
    /// Maximum allowed world X visible edge.
    pub max_x: f32,
    /// Maximum allowed world Y visible edge.
    pub max_y: f32,
}

impl CameraRailBounds {
    /// Creates normalized rail bounds (ensuring `min <= max`).
    #[must_use]
    pub fn new(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> Self {
        let (x0, x1) = if min_x <= max_x {
            (min_x, max_x)
        } else {
            (max_x, min_x)
        };
        let (y0, y1) = if min_y <= max_y {
            (min_y, max_y)
        } else {
            (max_y, min_y)
        };
        Self {
            min_x: canonicalize_f32(x0),
            min_y: canonicalize_f32(y0),
            max_x: canonicalize_f32(x1),
            max_y: canonicalize_f32(y1),
        }
    }

    /// Clamps a camera center `(cx, cy)` so a viewport of `(half_w, half_h)` stays inside the rail.
    ///
    /// If the rail is narrower/shorter than the visible viewport, centers on the rail midpoint.
    #[must_use]
    pub fn clamp_center(&self, cx: f32, cy: f32, half_w: f32, half_h: f32) -> (f32, f32) {
        let span_x = self.max_x - self.min_x;
        let out_x = if half_w * 2.0 >= span_x {
            (self.min_x + self.max_x) * 0.5
        } else {
            cx.clamp(self.min_x + half_w, self.max_x - half_w)
        };
        let span_y = self.max_y - self.min_y;
        let out_y = if half_h * 2.0 >= span_y {
            (self.min_y + self.max_y) * 0.5
        } else {
            cy.clamp(self.min_y + half_h, self.max_y - half_h)
        };
        (canonicalize_f32(out_x), canonicalize_f32(out_y))
    }
}

/// Smooth, 100% deterministic 2D camera rig with analytical spring-damped follow,
/// deadzone, velocity look-ahead, rail-bounds clamping, and trauma-squared screen shake.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraRig {
    /// Underlying orthographic 2D camera updated every [`Self::step`].
    pub camera: Camera2D,
    /// Current spring velocity X (world units/sec).
    pub vel_x: f32,
    /// Current spring velocity Y (world units/sec).
    pub vel_y: f32,
    /// Natural angular frequency squared (`k` stiffness, `> 0.0`).
    pub spring_stiffness: f32,
    /// Damping ratio (`1.0` = critically damped, `< 1.0` = bouncy, `> 1.0` = overdamped).
    pub damping_ratio: f32,
    /// Half-extents `(half_w, half_h)` of the stationary deadzone around the follow anchor.
    pub deadzone_half: [f32; 2],
    /// Seconds of target velocity projected ahead of the follow anchor.
    pub look_ahead_time: f32,
    /// Maximum look-ahead offset `(max_x, max_y)` in world units.
    pub look_ahead_max: [f32; 2],
    /// Optional clamped world-space rail bounds.
    pub rail_bounds: Option<CameraRailBounds>,
    /// Current trauma scalar in `[0.0, 1.0]`. Shake amplitude scales with `trauma * trauma`.
    pub trauma: f32,
    /// Linear trauma decay per second.
    pub trauma_decay: f32,
    /// Maximum shake offset in world units when `trauma == 1.0`.
    pub shake_max_offset: f32,
    /// Deterministic phase accumulator used for shake oscillation.
    pub shake_time: f32,
    /// Internal deadzone anchor X.
    pub(super) anchor_x: f32,
    /// Internal deadzone anchor Y.
    pub(super) anchor_y: f32,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self::new(Camera2D::default())
    }
}

impl CameraRig {
    /// Creates a camera rig initialized around `camera`'s current center.
    #[must_use]
    pub fn new(camera: Camera2D) -> Self {
        Self {
            anchor_x: camera.center_x,
            anchor_y: camera.center_y,
            camera,
            vel_x: 0.0,
            vel_y: 0.0,
            spring_stiffness: 100.0,
            damping_ratio: 1.0,
            deadzone_half: [0.0, 0.0],
            look_ahead_time: 0.0,
            look_ahead_max: [64.0, 48.0],
            rail_bounds: None,
            trauma: 0.0,
            trauma_decay: 1.8,
            shake_max_offset: 8.0,
            shake_time: 0.0,
        }
    }

    /// Configures spring stiffness (`> 0.0`) and damping ratio (`>= 0.05`).
    #[must_use]
    pub fn with_spring(mut self, stiffness: f32, damping_ratio: f32) -> Self {
        if stiffness.is_finite() {
            self.spring_stiffness = canonicalize_f32(stiffness.max(1.0));
        }
        if damping_ratio.is_finite() {
            self.damping_ratio = canonicalize_f32(damping_ratio.max(0.05));
        }
        self
    }

    /// Configures the rectangular deadzone half-extents `(half_w, half_h)`.
    #[must_use]
    pub fn with_deadzone(mut self, half_w: f32, half_h: f32) -> Self {
        let hw = if half_w.is_finite() {
            half_w.max(0.0)
        } else {
            0.0
        };
        let hh = if half_h.is_finite() {
            half_h.max(0.0)
        } else {
            0.0
        };
        self.deadzone_half = [canonicalize_f32(hw), canonicalize_f32(hh)];
        self
    }

    /// Configures velocity-based look-ahead projection time and maximum offset clamps.
    #[must_use]
    pub fn with_look_ahead(mut self, time_secs: f32, max_x: f32, max_y: f32) -> Self {
        self.look_ahead_time = if time_secs.is_finite() {
            canonicalize_f32(time_secs.max(0.0))
        } else {
            0.0
        };
        self.look_ahead_max = [
            if max_x.is_finite() {
                canonicalize_f32(max_x.max(0.0))
            } else {
                0.0
            },
            if max_y.is_finite() {
                canonicalize_f32(max_y.max(0.0))
            } else {
                0.0
            },
        ];
        self
    }

    /// Sets world-space rail bounds clamping the camera viewport.
    #[must_use]
    pub const fn with_rail_bounds(mut self, bounds: CameraRailBounds) -> Self {
        self.rail_bounds = Some(bounds);
        self
    }

    /// Configures trauma-squared shake amplitude and linear decay rate per second.
    #[must_use]
    pub fn with_shake_config(mut self, max_offset: f32, decay_per_sec: f32) -> Self {
        self.shake_max_offset = if max_offset.is_finite() {
            canonicalize_f32(max_offset.max(0.0))
        } else {
            0.0
        };
        self.trauma_decay = if decay_per_sec.is_finite() {
            canonicalize_f32(decay_per_sec.max(0.0))
        } else {
            0.0
        };
        self
    }

    /// Adds trauma in `[0.0, 1.0]` (clamped; ignores non-finite or non-positive values).
    pub fn add_trauma(&mut self, amount: f32) {
        if amount.is_finite() && amount > 0.0 {
            self.trauma = canonicalize_f32((self.trauma + amount).clamp(0.0, 1.0));
        }
    }

    /// Returns the effective squared shake intensity (`trauma * trauma`).
    #[inline]
    #[must_use]
    pub fn shake_intensity(&self) -> f32 {
        canonicalize_f32(self.trauma * self.trauma)
    }

    /// Immediately snaps the camera and deadzone anchor to `(target_x, target_y)`, zeroing velocity.
    pub fn snap_to(&mut self, target_x: f32, target_y: f32) {
        if !target_x.is_finite() || !target_y.is_finite() {
            return;
        }
        self.anchor_x = canonicalize_f32(target_x);
        self.anchor_y = canonicalize_f32(target_y);
        let (cx, cy) = self.clamp_to_rails(self.anchor_x, self.anchor_y);
        self.camera.center_x = cx;
        self.camera.center_y = cy;
        self.vel_x = 0.0;
        self.vel_y = 0.0;
    }

    pub(super) fn clamp_to_rails(&self, cx: f32, cy: f32) -> (f32, f32) {
        if let Some(ref rails) = self.rail_bounds {
            let z = self.camera.zoom.max(0.001);
            let hw = self.camera.view_width / (2.0 * z);
            let hh = self.camera.view_height / (2.0 * z);
            rails.clamp_center(cx, cy, hw, hh)
        } else {
            (canonicalize_f32(cx), canonicalize_f32(cy))
        }
    }

    /// Advances the camera rig deterministically by `dt_secs` toward `(target_x, target_y)`
    /// with optional target velocity `(target_vx, target_vy)` for look-ahead.
    pub fn step(
        &mut self,
        target_x: f32,
        target_y: f32,
        target_vx: f32,
        target_vy: f32,
        dt_secs: f32,
    ) -> Camera2D {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return self.camera;
        }
        let dt = dt_secs.min(0.1);

        // 1. Update deadzone anchor only when target escapes the deadzone box.
        if target_x.is_finite() {
            let dx = target_x - self.anchor_x;
            let hw = self.deadzone_half[0];
            if dx > hw {
                self.anchor_x = canonicalize_f32(target_x - hw);
            } else if dx < -hw {
                self.anchor_x = canonicalize_f32(target_x + hw);
            }
        }
        if target_y.is_finite() {
            let dy = target_y - self.anchor_y;
            let hh = self.deadzone_half[1];
            if dy > hh {
                self.anchor_y = canonicalize_f32(target_y - hh);
            } else if dy < -hh {
                self.anchor_y = canonicalize_f32(target_y + hh);
            }
        }

        // 2. Compute velocity look-ahead offset and clamp desired target to rails.
        let vx = if target_vx.is_finite() {
            target_vx
        } else {
            0.0
        };
        let vy = if target_vy.is_finite() {
            target_vy
        } else {
            0.0
        };
        let la_x =
            (vx * self.look_ahead_time).clamp(-self.look_ahead_max[0], self.look_ahead_max[0]);
        let la_y =
            (vy * self.look_ahead_time).clamp(-self.look_ahead_max[1], self.look_ahead_max[1]);
        let (goal_x, goal_y) = self.clamp_to_rails(self.anchor_x + la_x, self.anchor_y + la_y);

        // 3. Analytical damped harmonic oscillator update (unconditionally stable, libm-backed).
        let omega = self.spring_stiffness.max(1.0).sqrt();
        let zeta = self.damping_ratio.max(0.05);
        let (nx, nvx) = step_spring_axis(self.camera.center_x, self.vel_x, goal_x, omega, zeta, dt);
        let (ny, nvy) = step_spring_axis(self.camera.center_y, self.vel_y, goal_y, omega, zeta, dt);

        // 4. Re-clamp position to rails so spring overshoot never escapes bounds.
        let (clamped_x, clamped_y) = self.clamp_to_rails(nx, ny);
        self.vel_x = if (clamped_x - nx).abs() > 1e-4 {
            0.0
        } else {
            canonicalize_f32(nvx)
        };
        self.vel_y = if (clamped_y - ny).abs() > 1e-4 {
            0.0
        } else {
            canonicalize_f32(nvy)
        };
        self.camera.center_x = clamped_x;
        self.camera.center_y = clamped_y;

        // 5. Trauma decay and deterministic trauma-squared screen shake.
        if self.trauma > 0.0 {
            self.shake_time = canonicalize_f32(self.shake_time + dt);
            let shake = self.trauma * self.trauma;
            let amp = self.shake_max_offset * shake;
            let t = self.shake_time;
            let ox = amp * (0.65 * sin_f32(t * 47.0) + 0.35 * sin_f32(t * 89.3 + 1.1));
            let oy = amp * (0.65 * cos_f32(t * 53.1 + 0.4) + 0.35 * sin_f32(t * 97.7 + 2.3));
            self.camera.shake_offset_x = canonicalize_f32(ox);
            self.camera.shake_offset_y = canonicalize_f32(oy);
            self.trauma = canonicalize_f32((self.trauma - self.trauma_decay * dt).max(0.0));
            if self.trauma == 0.0 {
                self.camera.shake_offset_x = 0.0;
                self.camera.shake_offset_y = 0.0;
            }
        } else {
            self.camera.shake_offset_x = 0.0;
            self.camera.shake_offset_y = 0.0;
        }

        self.camera
    }
}

/// Exact analytical solution of `x'' + 2*zeta*omega*x' + omega^2*(x - goal) = 0`.
fn step_spring_axis(x: f32, v: f32, goal: f32, omega: f32, zeta: f32, dt: f32) -> (f32, f32) {
    let disp = x - goal;
    if (zeta - 1.0).abs() < 1e-3 {
        // Critically damped case.
        let exp_term = exp_f32(-omega * dt);
        let c1 = disp;
        let c2 = v + omega * disp;
        let new_disp = (c1 + c2 * dt) * exp_term;
        let new_v = (c2 - omega * (c1 + c2 * dt)) * exp_term;
        (canonicalize_f32(goal + new_disp), canonicalize_f32(new_v))
    } else if zeta < 1.0 {
        // Underdamped case.
        let omega_d = omega * (1.0 - zeta * zeta).max(1e-6).sqrt();
        let exp_term = exp_f32(-zeta * omega * dt);
        let cos_t = cos_f32(omega_d * dt);
        let sin_t = sin_f32(omega_d * dt);
        let c1 = disp;
        let c2 = (v + zeta * omega * disp) / omega_d;
        let new_disp = exp_term * (c1 * cos_t + c2 * sin_t);
        let new_v = exp_term
            * ((c2 * omega_d - zeta * omega * c1) * cos_t
                - (c1 * omega_d + zeta * omega * c2) * sin_t);
        (canonicalize_f32(goal + new_disp), canonicalize_f32(new_v))
    } else {
        // Overdamped case.
        let s = (zeta * zeta - 1.0).max(1e-6).sqrt();
        let r1 = -omega * (zeta - s);
        let r2 = -omega * (zeta + s);
        let denom = r1 - r2;
        let c2 = (r1 * disp - v) / denom;
        let c1 = disp - c2;
        let e1 = exp_f32(r1 * dt);
        let e2 = exp_f32(r2 * dt);
        let new_disp = c1 * e1 + c2 * e2;
        let new_v = c1 * r1 * e1 + c2 * r2 * e2;
        (canonicalize_f32(goal + new_disp), canonicalize_f32(new_v))
    }
}
