use aetheria_ecs::EntityId;
use aetheria_math::{Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Shape primitive for [`super::ScriptHostApi::query_shapecast`] and
/// [`super::OwnedScriptWorld::colliders`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum ScriptCastShape {
    /// Circle centered at the query origin or entity position.
    Circle {
        /// Radius in world units (must be finite and `> 0.0`).
        radius: f32,
    },
    /// Axis-aligned rectangle centered at the query origin or entity position.
    Cuboid {
        /// Half-width along `+X` in world units (must be finite and `> 0.0`).
        half_width: f32,
        /// Half-height along `+Y` in world units (must be finite and `> 0.0`).
        half_height: f32,
    },
}

/// Deterministic raycast hit result returned by [`super::ScriptWorldView::query_raycast`]
/// and [`super::ScriptHostApi::query_raycast`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptRaycastHit {
    /// Hit entity identifier.
    pub entity: EntityId,
    /// Distance along normalized ray direction (`>= 0.0`, finite, signed-zero normalized).
    pub distance: f32,
    /// World-space impact point (finite, signed-zero normalized).
    pub point: Vec2,
    /// World-space surface normal at impact (finite, signed-zero normalized).
    pub normal: Vec2,
    /// Whether the hit collider is a sensor.
    pub is_sensor: bool,
}

/// Deterministic swept shape-cast hit result returned by [`super::ScriptWorldView::query_shapecast`]
/// and [`super::ScriptHostApi::query_shapecast`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptShapeCastHit {
    /// Hit entity identifier.
    pub entity: EntityId,
    /// Distance along normalized sweep direction (`>= 0.0`, finite, signed-zero normalized).
    pub distance: f32,
    /// World-space impact point (finite, signed-zero normalized).
    pub point: Vec2,
    /// World-space surface normal at impact (finite, signed-zero normalized).
    pub normal: Vec2,
    /// Whether the hit collider is a sensor.
    pub is_sensor: bool,
}

/// Read-only deterministic event bus record exposed via [`super::ScriptHostApi::read_bus_events`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptBusEvent {
    /// Simulation tick at which the event was published.
    pub tick: u64,
    /// Monotonic bus-wide sequence number.
    pub seq: u64,
    /// Canonical event kind / channel identifier.
    pub kind: String,
    /// Canonical UTF-8 JSON payload.
    pub payload_json: String,
}

pub(super) fn expand_cast_shape(target: ScriptCastShape, cast: ScriptCastShape) -> ScriptCastShape {
    match (target, cast) {
        (ScriptCastShape::Circle { radius: r1 }, ScriptCastShape::Circle { radius: r2 }) => {
            ScriptCastShape::Circle { radius: r1 + r2 }
        }
        (
            ScriptCastShape::Cuboid {
                half_width,
                half_height,
            },
            ScriptCastShape::Circle { radius },
        )
        | (
            ScriptCastShape::Circle { radius },
            ScriptCastShape::Cuboid {
                half_width,
                half_height,
            },
        ) => ScriptCastShape::Cuboid {
            half_width: half_width + radius,
            half_height: half_height + radius,
        },
        (
            ScriptCastShape::Cuboid {
                half_width: w1,
                half_height: h1,
            },
            ScriptCastShape::Cuboid {
                half_width: w2,
                half_height: h2,
            },
        ) => ScriptCastShape::Cuboid {
            half_width: w1 + w2,
            half_height: h1 + h2,
        },
    }
}

pub(super) fn raycast_shape(
    origin: Vec2,
    dir: Vec2,
    max_distance: f32,
    center: Vec2,
    shape: ScriptCastShape,
) -> Option<(f32, Vec2, Vec2)> {
    let fallback_n = Vec2::new(-dir.x, -dir.y).canonicalized();
    match shape {
        ScriptCastShape::Circle { radius } => {
            let m = Vec2::new(origin.x - center.x, origin.y - center.y);
            let b = m.dot(dir);
            let c = m.dot(m) - radius * radius;
            if c <= 0.0 {
                let n = m.try_normalize().unwrap_or(fallback_n).canonicalized();
                return Some((0.0, origin.canonicalized(), n));
            }
            if b > 0.0 {
                return None;
            }
            let disc = b * b - c;
            if disc < 0.0 {
                return None;
            }
            let t = (-b - disc.sqrt()).max(0.0);
            if t > max_distance {
                return None;
            }
            let pt = Vec2::new(origin.x + dir.x * t, origin.y + dir.y * t).canonicalized();
            let n = Vec2::new(pt.x - center.x, pt.y - center.y)
                .try_normalize()
                .unwrap_or(fallback_n)
                .canonicalized();
            Some((canonicalize_f32(t), pt, n))
        }
        ScriptCastShape::Cuboid {
            half_width,
            half_height,
        } => {
            let min_x = center.x - half_width;
            let max_x = center.x + half_width;
            let min_y = center.y - half_height;
            let max_y = center.y + half_height;
            let mut tmin = 0.0_f32;
            let mut tmax = max_distance;
            let mut hit_normal = fallback_n;

            for (o, d, bmin, bmax, axis_x) in [
                (origin.x, dir.x, min_x, max_x, true),
                (origin.y, dir.y, min_y, max_y, false),
            ] {
                if d.abs() <= 1e-12 {
                    if o < bmin || o > bmax {
                        return None;
                    }
                } else {
                    let inv = 1.0 / d;
                    let (mut t1, mut t2, n1, n2) = (
                        (bmin - o) * inv,
                        (bmax - o) * inv,
                        if axis_x {
                            Vec2::new(-1.0, 0.0)
                        } else {
                            Vec2::new(0.0, -1.0)
                        },
                        if axis_x {
                            Vec2::new(1.0, 0.0)
                        } else {
                            Vec2::new(0.0, 1.0)
                        },
                    );
                    let mut n_near = n1;
                    if t1 > t2 {
                        core::mem::swap(&mut t1, &mut t2);
                        n_near = n2;
                    }
                    if t1 > tmin {
                        tmin = t1;
                        hit_normal = n_near;
                    }
                    tmax = tmax.min(t2);
                    if tmin > tmax {
                        return None;
                    }
                }
            }
            let pt = Vec2::new(origin.x + dir.x * tmin, origin.y + dir.y * tmin).canonicalized();
            Some((canonicalize_f32(tmin), pt, hit_normal.canonicalized()))
        }
    }
}
