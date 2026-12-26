//! Ring-buffer ribbon/trail VFX emitter (dash afterimages, weapon swooshes).

use aetheria_math::{canonicalize_f32, hypot_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::batch::{GpuPrimitiveInstance, PrimitiveKind};
use crate::types::MaterialEffect;

/// Rendering style used by [`TrailEmitter`] when converting samples to GPU instances.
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
pub enum TrailStyle {
    /// Connected tapered ribbon segments (weapon swooshes, projectile streaks).
    #[default]
    Ribbon,
    /// Discrete fading ghost quads stamped along the path (dash afterimages).
    Afterimage,
}

/// Single historical sample stored inside [`TrailEmitter`]'s fixed-capacity ring buffer.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrailPoint {
    /// World X coordinate (Y-down).
    pub x: f32,
    /// World Y coordinate (Y-down).
    pub y: f32,
    /// Full ribbon width (or afterimage size) at this sample.
    pub width: f32,
    /// Elapsed age in seconds.
    pub age: f32,
    /// Lifetime in seconds (`> 0.0`).
    pub max_life: f32,
    /// Straight-alpha RGBA base color (`[0.0..=1.0]`).
    pub color: [f32; 4],
}

/// Oriented world-space quad connecting two consecutive trail samples.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RibbonQuad {
    /// Four corners in order: `[start_left, start_right, end_right, end_left]`.
    pub corners: [[f32; 2]; 4],
    /// Normalized trail coordinate at the segment start (`0.0` = oldest, `1.0` = newest).
    pub u0: f32,
    /// Normalized trail coordinate at the segment end.
    pub u1: f32,
    /// Straight-alpha RGBA color at segment start (faded by remaining life).
    pub color_start: [f32; 4],
    /// Straight-alpha RGBA color at segment end (faded by remaining life).
    pub color_end: [f32; 4],
}

/// Fixed-capacity ring-buffer emitter producing tapered ribbon quads and GPU trail instances.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrailEmitter {
    ring: Vec<TrailPoint>,
    head: usize,
    len: usize,
    max_life: f32,
    base_width: f32,
    min_sample_dist: f32,
    style: TrailStyle,
    effect: MaterialEffect,
}

impl TrailEmitter {
    /// Creates a new trail emitter holding up to `capacity` samples.
    #[must_use]
    pub fn new(capacity: usize, max_life: f32, base_width: f32) -> Self {
        let cap = capacity.max(2);
        let life = if max_life.is_finite() {
            canonicalize_f32(max_life.max(0.01))
        } else {
            0.25
        };
        let width = if base_width.is_finite() {
            canonicalize_f32(base_width.max(0.5))
        } else {
            4.0
        };
        Self {
            ring: vec![TrailPoint::default(); cap],
            head: 0,
            len: 0,
            max_life: life,
            base_width: width,
            min_sample_dist: 0.5,
            style: TrailStyle::Ribbon,
            effect: MaterialEffect::default(),
        }
    }

    /// Sets minimum world-unit distance required between consecutive samples.
    #[must_use]
    pub fn with_min_sample_dist(mut self, dist: f32) -> Self {
        if dist.is_finite() {
            self.min_sample_dist = canonicalize_f32(dist.max(0.0));
        }
        self
    }

    /// Selects the output trail style (`Ribbon` or `Afterimage`).
    #[must_use]
    pub const fn with_style(mut self, style: TrailStyle) -> Self {
        self.style = style;
        self
    }

    /// Attaches a [`MaterialEffect`] (e.g. `BlendMode::Additive` or `hit_flash`) to emitted instances.
    #[must_use]
    pub const fn with_effect(mut self, effect: MaterialEffect) -> Self {
        self.effect = effect;
        self
    }

    /// Maximum sample count held by the ring buffer.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.ring.len()
    }

    /// Current number of active samples in the ring buffer.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` when there are no active samples.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Clears all samples without reallocating storage.
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Records a new sample at `(x, y)` using `base_width`.
    /// Returns `false` if inputs are non-finite or closer than `min_sample_dist` to the latest sample.
    pub fn push_sample(&mut self, x: f32, y: f32, color: [f32; 4]) -> bool {
        self.push_sample_with_width(x, y, self.base_width, color)
    }

    /// Records a new sample with an explicit ribbon `width`.
    /// Overwrites the oldest sample when the ring buffer is full.
    pub fn push_sample_with_width(&mut self, x: f32, y: f32, width: f32, color: [f32; 4]) -> bool {
        if !x.is_finite() || !y.is_finite() || !width.is_finite() {
            return false;
        }
        let cx = canonicalize_f32(x);
        let cy = canonicalize_f32(y);
        if self.len > 0 && self.min_sample_dist > 0.0 {
            let last_idx = (self.head + self.len - 1) % self.ring.len();
            let last = &self.ring[last_idx];
            if hypot_f32(cx - last.x, cy - last.y) < self.min_sample_dist {
                return false;
            }
        }
        let point = TrailPoint {
            x: cx,
            y: cy,
            width: canonicalize_f32(width.max(0.5)),
            age: 0.0,
            max_life: self.max_life,
            color: color.map(|c| {
                if c.is_finite() {
                    canonicalize_f32(c.clamp(0.0, 1.0))
                } else {
                    0.0
                }
            }),
        };
        let cap = self.ring.len();
        if self.len < cap {
            let write_idx = (self.head + self.len) % cap;
            self.ring[write_idx] = point;
            self.len += 1;
        } else {
            self.ring[self.head] = point;
            self.head = (self.head + 1) % cap;
        }
        true
    }

    /// Advances sample ages by `dt_secs` and evicts expired entries from the tail.
    pub fn advance(&mut self, dt_secs: f32) {
        if !dt_secs.is_finite() || dt_secs <= 0.0 || self.len == 0 {
            return;
        }
        let dt = dt_secs.min(0.25);
        let cap = self.ring.len();
        for i in 0..self.len {
            let idx = (self.head + i) % cap;
            self.ring[idx].age = canonicalize_f32(self.ring[idx].age + dt);
        }
        while self.len > 0 {
            let oldest = &self.ring[self.head];
            if oldest.age >= oldest.max_life {
                self.head = (self.head + 1) % cap;
                self.len -= 1;
            } else {
                break;
            }
        }
    }

    /// Returns active samples ordered chronologically from oldest to newest.
    #[must_use]
    pub fn ordered_points(&self) -> Vec<TrailPoint> {
        let cap = self.ring.len();
        let mut out = Vec::with_capacity(self.len);
        for i in 0..self.len {
            out.push(self.ring[(self.head + i) % cap]);
        }
        out
    }

    /// Builds tapered oriented ribbon quads connecting consecutive active samples.
    #[must_use]
    pub fn to_ribbon_quads(&self) -> Vec<RibbonQuad> {
        if self.len < 2 {
            return Vec::new();
        }
        let pts = self.ordered_points();
        let denom = (pts.len() - 1) as f32;
        let mut quads = Vec::with_capacity(pts.len() - 1);

        for i in 0..(pts.len() - 1) {
            let a = pts[i];
            let b = pts[i + 1];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let seg_len = hypot_f32(dx, dy);
            let (nx, ny) = if seg_len > 1e-5 {
                (-dy / seg_len, dx / seg_len)
            } else {
                (0.0, 1.0)
            };

            let fade_a = (1.0 - a.age / a.max_life.max(1e-4)).clamp(0.0, 1.0);
            let fade_b = (1.0 - b.age / b.max_life.max(1e-4)).clamp(0.0, 1.0);
            let ha = a.width * 0.5 * fade_a;
            let hb = b.width * 0.5 * fade_b;

            quads.push(RibbonQuad {
                corners: [
                    [
                        canonicalize_f32(a.x + nx * ha),
                        canonicalize_f32(a.y + ny * ha),
                    ],
                    [
                        canonicalize_f32(a.x - nx * ha),
                        canonicalize_f32(a.y - ny * ha),
                    ],
                    [
                        canonicalize_f32(b.x - nx * hb),
                        canonicalize_f32(b.y - ny * hb),
                    ],
                    [
                        canonicalize_f32(b.x + nx * hb),
                        canonicalize_f32(b.y + ny * hb),
                    ],
                ],
                u0: canonicalize_f32(i as f32 / denom),
                u1: canonicalize_f32((i + 1) as f32 / denom),
                color_start: [
                    a.color[0],
                    a.color[1],
                    a.color[2],
                    canonicalize_f32(a.color[3] * fade_a),
                ],
                color_end: [
                    b.color[0],
                    b.color[1],
                    b.color[2],
                    canonicalize_f32(b.color[3] * fade_b),
                ],
            });
        }
        quads
    }

    /// Converts active trail samples into instanced Uber-SDF primitives for rendering.
    #[must_use]
    pub fn to_instances(&self, layer_id: u32) -> Vec<GpuPrimitiveInstance> {
        let pts = self.ordered_points();
        if pts.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        match self.style {
            TrailStyle::Ribbon => {
                for pair in pts.windows(2) {
                    let a = pair[0];
                    let b = pair[1];
                    let fade = (1.0 - (a.age + b.age) * 0.5 / a.max_life.max(1e-4)).clamp(0.0, 1.0);
                    let width = ((a.width + b.width) * 0.5 * (0.25 + 0.75 * fade)).max(0.5);
                    let min_x = a.x.min(b.x);
                    let min_y = a.y.min(b.y);
                    let max_x = a.x.max(b.x);
                    let max_y = a.y.max(b.y);
                    let cx = canonicalize_f32((min_x + max_x) * 0.5);
                    let cy = canonicalize_f32((min_y + max_y) * 0.5);
                    let hw = canonicalize_f32(((max_x - min_x) * 0.5 + width).max(1.0));
                    let hh = canonicalize_f32(((max_y - min_y) * 0.5 + width).max(1.0));
                    let col = [
                        b.color[0],
                        b.color[1],
                        b.color[2],
                        canonicalize_f32(b.color[3] * fade),
                    ];
                    let inst = GpuPrimitiveInstance {
                        center_half: [cx, cy, hw, hh],
                        geom: [a.x, a.y, b.x, b.y],
                        color: col,
                        emissive: [col[0], col[1], col[2], canonicalize_f32(fade * 0.85)],
                        uv_rect: [0.0, 0.0, 1.0, 1.0],
                        params: [width, 0.0, 1.0, 1.0],
                        meta: [PrimitiveKind::Line as u32, layer_id, 0, 0],
                    }
                    .with_material_effect(&self.effect);
                    out.push(inst);
                }
            }
            TrailStyle::Afterimage => {
                for p in pts {
                    let fade = (1.0 - p.age / p.max_life.max(1e-4)).clamp(0.0, 1.0);
                    let half = canonicalize_f32((p.width * 0.5 * (0.65 + 0.35 * fade)).max(0.5));
                    let col = [
                        p.color[0],
                        p.color[1],
                        p.color[2],
                        canonicalize_f32(p.color[3] * fade),
                    ];
                    let inst = GpuPrimitiveInstance {
                        center_half: [p.x, p.y, half, half],
                        geom: [p.x, p.y, 0.0, 0.0],
                        color: col,
                        emissive: [col[0], col[1], col[2], canonicalize_f32(fade * 0.65)],
                        uv_rect: [0.0, 0.0, 1.0, 1.0],
                        params: [0.0, (half * 0.25).min(2.5), 0.0, 1.0],
                        meta: [PrimitiveKind::RoundedRect as u32, layer_id, 0, 0],
                    }
                    .with_material_effect(&self.effect);
                    out.push(inst);
                }
            }
        }
        out
    }
}
