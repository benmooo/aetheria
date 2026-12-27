//! Deterministic 2D visibility polygons and line-of-sight queries.
//!
//! The visibility region of a point light (or observer) is computed with a
//! deterministic angular ray sweep. Candidate rays are cast toward every
//! occluder endpoint (plus a small angular offset on both sides), toward the
//! bounding box corners, and through a uniform angular fan that samples the
//! maximum-radius horizon. Each ray is clipped against the bounding box, the
//! radius limit, and all occluder segments, selecting the nearest positive hit.
//!
//! All interior arithmetic uses `f64` with `aetheria-math` libm wrappers, and
//! output vertices are canonicalized `f32` values ordered counter-clockwise by
//! polar angle around the origin, so repeated runs are bit-identical.

use aetheria_math::{
    Vec2, atan2_f64, canonicalize_f32, canonicalize_f64, cos_f64, hypot_f64, sin_f64,
};
use core::f64::consts::TAU;
use serde::{Deserialize, Serialize};

use crate::types::PhysicsError;

/// Number of uniform angular samples used to approximate curved horizon arcs.
const UNIFORM_RAY_COUNT: u32 = 96;

/// Angular offset (radians) cast on either side of every occluder endpoint.
const ENDPOINT_ANGLE_EPSILON: f64 = 1.0e-6;

/// Tolerance for de-duplicating candidate ray angles (radians).
const ANGLE_DEDUPE_EPSILON: f64 = 1.0e-12;

/// Tolerance for parallel ray/segment rejection and origin-intersection hits.
const RAY_EPSILON: f64 = 1.0e-9;

/// Tolerance used when testing whether a point lies on a polygon edge.
const POINT_ON_EDGE_EPSILON: f64 = 1.0e-5;

/// A blocking line segment occluder in 2D.
///
/// Both endpoints must be finite and distinct (non-zero length). Occluder
/// segments block visibility on both sides; they have no orientation.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OccluderSegment2D {
    /// First endpoint of the segment.
    pub a: Vec2,
    /// Second endpoint of the segment.
    pub b: Vec2,
}

impl OccluderSegment2D {
    /// Creates a validated occluder segment with canonicalized endpoints.
    ///
    /// Returns [`PhysicsError::NonFiniteInput`] when an endpoint is not finite,
    /// or [`PhysicsError::InvalidDimension`] when the segment has zero length.
    pub fn new(a: Vec2, b: Vec2) -> Result<Self, PhysicsError> {
        validate_segment(a, b)?;
        Ok(Self {
            a: a.canonicalized(),
            b: b.canonicalized(),
        })
    }

    /// Returns the Euclidean segment length.
    pub fn length(&self) -> f32 {
        let dx = f64::from(self.b.x) - f64::from(self.a.x);
        let dy = f64::from(self.b.y) - f64::from(self.a.y);
        canonicalize_f32(hypot_f64(dx, dy) as f32)
    }
}

/// Axis-aligned bounding box limiting the visibility computation.
///
/// Both corners must be finite with `min.x < max.x` and `min.y < max.y`.
/// The visibility origin must lie inside the box (boundary inclusive).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisibilityBounds2D {
    /// Minimum corner (lower-left).
    pub min: Vec2,
    /// Maximum corner (upper-right).
    pub max: Vec2,
}

impl VisibilityBounds2D {
    /// Creates a validated bounding box with canonicalized corners.
    ///
    /// Returns [`PhysicsError::NonFiniteInput`] when a corner is not finite, or
    /// [`PhysicsError::InvalidDimension`] when the box has non-positive extent.
    pub fn new(min: Vec2, max: Vec2) -> Result<Self, PhysicsError> {
        validate_bounds(min, max)?;
        Ok(Self {
            min: min.canonicalized(),
            max: max.canonicalized(),
        })
    }

    /// Returns `true` when `point` lies inside or on the boundary of this box.
    pub fn contains_point(&self, point: Vec2) -> bool {
        point.is_finite()
            && point.x >= self.min.x
            && point.x <= self.max.x
            && point.y >= self.min.y
            && point.y <= self.max.y
    }
}

/// Visibility polygon produced by [`compute_visibility_2d`].
///
/// `vertices` are canonicalized and ordered counter-clockwise by polar angle
/// around `origin` (ascending angle in `[0, 2*pi)`). The origin itself is the
/// apex of every ray and is contained by the polygon whenever the origin is
/// strictly inside the bounds and has non-zero visible area.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisibilityPolygon2D {
    /// Ray origin (observer/light position).
    pub origin: Vec2,
    /// Counter-clockwise polygon vertices around `origin`.
    pub vertices: Vec<Vec2>,
    /// Maximum ray distance requested when the polygon was computed.
    pub max_radius: f32,
    /// Number of distinct candidate rays cast during the angular sweep.
    pub rays_cast: u32,
    /// Number of occluder segments considered during the sweep.
    pub segment_count: u32,
}

impl VisibilityPolygon2D {
    /// Returns the number of polygon vertices.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Returns the polygon vertices as a slice.
    pub fn vertices(&self) -> &[Vec2] {
        &self.vertices
    }

    /// Returns the unsigned polygon area computed with the shoelace formula.
    pub fn area(&self) -> f32 {
        if self.vertices.len() < 3 {
            return 0.0;
        }
        let mut twice_area = 0.0_f64;
        for i in 0..self.vertices.len() {
            let a = self.vertices[i];
            let b = self.vertices[(i + 1) % self.vertices.len()];
            twice_area += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
        }
        canonicalize_f32((0.5 * twice_area.abs()) as f32)
    }

    /// Tests whether `point` is inside this visibility polygon.
    ///
    /// Points on the polygon boundary are treated as contained. Non-finite
    /// points always return `false`.
    pub fn contains_point(&self, point: Vec2) -> bool {
        if !point.is_finite() || self.vertices.len() < 3 {
            return false;
        }
        let px = f64::from(point.x);
        let py = f64::from(point.y);
        let n = self.vertices.len();

        // Boundary-inclusive check first so points on edges/walls count as visible.
        for i in 0..n {
            let a = self.vertices[i];
            let b = self.vertices[(i + 1) % n];
            if point_on_segment(px, py, a, b) {
                return true;
            }
        }

        // Deterministic even-odd crossing test with a +X ray.
        let mut inside = false;
        for i in 0..n {
            let a = self.vertices[i];
            let b = self.vertices[(i + 1) % n];
            let ay = f64::from(a.y);
            let by = f64::from(b.y);
            if (ay > py) != (by > py) {
                let ax = f64::from(a.x);
                let bx = f64::from(b.x);
                let x_cross = ax + (py - ay) * (bx - ax) / (by - ay);
                if px < x_cross {
                    inside = !inside;
                }
            }
        }
        inside
    }

    /// Returns `true` when `target` is visible from `origin`.
    ///
    /// This is equivalent to [`VisibilityPolygon2D::contains_point`] and is
    /// provided as the semantic line-of-sight query. Points outside the
    /// maximum radius or bounding box are not part of the polygon and return
    /// `false`.
    pub fn line_of_sight(&self, target: Vec2) -> bool {
        self.contains_point(target)
    }
}

/// Computes the deterministic 2D visibility polygon for `origin`.
///
/// Rays are cast from `origin` up to `max_radius`, clipped by `bounds` and
/// blocked by the nearest hit among `occluders`. The returned polygon vertices
/// are canonicalized and sorted counter-clockwise around `origin`.
///
/// # Errors
///
/// Returns [`PhysicsError::NonFiniteInput`] for non-finite `origin`,
/// `max_radius`, bounds, or segment endpoints, and
/// [`PhysicsError::InvalidDimension`] for non-positive `max_radius`, degenerate
/// bounds, zero-length segments, or an origin outside `bounds`.
pub fn compute_visibility_2d(
    origin: Vec2,
    max_radius: f32,
    bounds: &VisibilityBounds2D,
    occluders: &[OccluderSegment2D],
) -> Result<VisibilityPolygon2D, PhysicsError> {
    if !origin.is_finite() {
        return Err(PhysicsError::NonFiniteInput {
            context: "visibility origin",
        });
    }
    if !max_radius.is_finite() {
        return Err(PhysicsError::NonFiniteInput {
            context: "visibility max_radius",
        });
    }
    if max_radius <= 0.0 {
        return Err(PhysicsError::InvalidDimension {
            context: "visibility max_radius",
        });
    }
    validate_bounds(bounds.min, bounds.max)?;

    let origin = origin.canonicalized();
    let bounds = VisibilityBounds2D {
        min: bounds.min.canonicalized(),
        max: bounds.max.canonicalized(),
    };
    if !bounds.contains_point(origin) {
        return Err(PhysicsError::InvalidDimension {
            context: "visibility origin bounds",
        });
    }

    // Validate and canonicalize all occluders up front. Store f64 endpoints.
    let mut segments: Vec<[f64; 4]> = Vec::with_capacity(occluders.len());
    for seg in occluders {
        validate_segment(seg.a, seg.b)?;
        let a = seg.a.canonicalized();
        let b = seg.b.canonicalized();
        segments.push([
            f64::from(a.x),
            f64::from(a.y),
            f64::from(b.x),
            f64::from(b.y),
        ]);
    }

    let ox = f64::from(origin.x);
    let oy = f64::from(origin.y);
    let radius = f64::from(max_radius);

    let mut angles: Vec<f64> =
        Vec::with_capacity(UNIFORM_RAY_COUNT as usize + segments.len().saturating_mul(6) + 4);

    // Uniform fan samples the circular horizon and curved arcs.
    for i in 0..UNIFORM_RAY_COUNT {
        let angle = TAU * f64::from(i) / f64::from(UNIFORM_RAY_COUNT);
        angles.push(normalize_angle(angle));
    }

    // Bounding box corners ensure exact clipping corners when the box clips the horizon.
    let corners = [
        (f64::from(bounds.min.x), f64::from(bounds.min.y)),
        (f64::from(bounds.max.x), f64::from(bounds.min.y)),
        (f64::from(bounds.max.x), f64::from(bounds.max.y)),
        (f64::from(bounds.min.x), f64::from(bounds.max.y)),
    ];
    for (cx, cy) in corners {
        if let Some(angle) = angle_to(ox, oy, cx, cy) {
            push_endpoint_angles(&mut angles, angle);
        }
    }

    // Every occluder endpoint contributes its exact angle and both sides.
    for [ax, ay, bx, by] in &segments {
        if let Some(angle) = angle_to(ox, oy, *ax, *ay) {
            push_endpoint_angles(&mut angles, angle);
        }
        if let Some(angle) = angle_to(ox, oy, *bx, *by) {
            push_endpoint_angles(&mut angles, angle);
        }
    }

    let angles = dedupe_angles(angles);
    let mut vertices: Vec<Vec2> = Vec::with_capacity(angles.len());

    for angle in &angles {
        let dir_x = cos_f64(*angle);
        let dir_y = sin_f64(*angle);
        let mut nearest = ray_exit_distance(ox, oy, dir_x, dir_y, &bounds, radius);

        for segment in &segments {
            if let Some(t) = ray_segment_hit((ox, oy), (dir_x, dir_y), segment)
                && t < nearest
            {
                nearest = t;
            }
        }

        let hit = Vec2::new(
            canonicalize_f32((ox + nearest * dir_x) as f32),
            canonicalize_f32((oy + nearest * dir_y) as f32),
        );
        if vertices.last() != Some(&hit) {
            vertices.push(hit);
        }
    }
    while vertices.len() > 1 && vertices.first() == vertices.last() {
        vertices.pop();
    }

    Ok(VisibilityPolygon2D {
        origin,
        vertices,
        max_radius: canonicalize_f32(max_radius),
        rays_cast: u32::try_from(angles.len()).unwrap_or(u32::MAX),
        segment_count: u32::try_from(occluders.len()).unwrap_or(u32::MAX),
    })
}

fn validate_bounds(min: Vec2, max: Vec2) -> Result<(), PhysicsError> {
    if !min.is_finite() || !max.is_finite() {
        return Err(PhysicsError::NonFiniteInput {
            context: "visibility bounds",
        });
    }
    if max.x <= min.x || max.y <= min.y {
        return Err(PhysicsError::InvalidDimension {
            context: "visibility bounds",
        });
    }
    Ok(())
}

fn validate_segment(a: Vec2, b: Vec2) -> Result<(), PhysicsError> {
    if !a.is_finite() || !b.is_finite() {
        return Err(PhysicsError::NonFiniteInput {
            context: "occluder segment endpoint",
        });
    }
    if a.x == b.x && a.y == b.y {
        return Err(PhysicsError::InvalidDimension {
            context: "occluder segment length",
        });
    }
    Ok(())
}

fn normalize_angle(angle: f64) -> f64 {
    let mut a = angle % TAU;
    if a < 0.0 {
        a += TAU;
    }
    if a >= TAU {
        a = 0.0;
    }
    canonicalize_f64(a)
}

fn angle_to(ox: f64, oy: f64, px: f64, py: f64) -> Option<f64> {
    let dx = px - ox;
    let dy = py - oy;
    if dx == 0.0 && dy == 0.0 {
        return None;
    }
    Some(normalize_angle(atan2_f64(dy, dx)))
}

fn push_endpoint_angles(angles: &mut Vec<f64>, angle: f64) {
    angles.push(normalize_angle(angle - ENDPOINT_ANGLE_EPSILON));
    angles.push(angle);
    angles.push(normalize_angle(angle + ENDPOINT_ANGLE_EPSILON));
}

fn dedupe_angles(mut angles: Vec<f64>) -> Vec<f64> {
    angles.sort_by(|a, b| a.total_cmp(b));
    let mut unique: Vec<f64> = Vec::with_capacity(angles.len());
    for angle in angles {
        if let Some(last) = unique.last()
            && (angle - *last).abs() <= ANGLE_DEDUPE_EPSILON
        {
            continue;
        }
        unique.push(angle);
    }
    // Merge the wrap-around seam (angles just below 2*pi and just above 0).
    if unique.len() > 1 {
        let first = unique[0];
        let last = *unique.last().unwrap_or(&first);
        if (first + TAU - last).abs() <= ANGLE_DEDUPE_EPSILON {
            unique.pop();
        }
    }
    unique
}

/// Distance from `origin` to the first exit of `bounds` or the radius limit.
fn ray_exit_distance(
    ox: f64,
    oy: f64,
    dx: f64,
    dy: f64,
    bounds: &VisibilityBounds2D,
    radius: f64,
) -> f64 {
    let mut nearest = radius;
    let min_x = f64::from(bounds.min.x);
    let max_x = f64::from(bounds.max.x);
    let min_y = f64::from(bounds.min.y);
    let max_y = f64::from(bounds.max.y);

    if dx > 0.0 {
        nearest = nearest.min((max_x - ox) / dx);
    } else if dx < 0.0 {
        nearest = nearest.min((min_x - ox) / dx);
    }
    if dy > 0.0 {
        nearest = nearest.min((max_y - oy) / dy);
    } else if dy < 0.0 {
        nearest = nearest.min((min_y - oy) / dy);
    }
    nearest.max(0.0)
}

/// Computes the nearest positive ray/segment intersection distance, if any.
fn ray_segment_hit(origin: (f64, f64), dir: (f64, f64), segment: &[f64; 4]) -> Option<f64> {
    let (ox, oy) = origin;
    let (dx, dy) = dir;
    let [ax, ay, bx, by] = *segment;
    let sx = bx - ax;
    let sy = by - ay;
    let denom = dx * sy - dy * sx;
    if denom.abs() <= RAY_EPSILON {
        return None;
    }
    let qx = ax - ox;
    let qy = ay - oy;
    let t = (qx * sy - qy * sx) / denom;
    let u = (qx * dy - qy * dx) / denom;
    if t <= RAY_EPSILON || !(-RAY_EPSILON..=1.0 + RAY_EPSILON).contains(&u) {
        return None;
    }
    Some(t)
}

fn point_on_segment(px: f64, py: f64, a: Vec2, b: Vec2) -> bool {
    let ax = f64::from(a.x);
    let ay = f64::from(a.y);
    let bx = f64::from(b.x);
    let by = f64::from(b.y);
    let dx = bx - ax;
    let dy = by - ay;
    let len = hypot_f64(dx, dy);
    if len == 0.0 {
        return hypot_f64(px - ax, py - ay) <= POINT_ON_EDGE_EPSILON;
    }
    let cross = (px - ax) * dy - (py - ay) * dx;
    let perpendicular = cross.abs() / len;
    if perpendicular > POINT_ON_EDGE_EPSILON {
        return false;
    }
    let dot = (px - ax) * dx + (py - ay) * dy;
    dot >= -POINT_ON_EDGE_EPSILON * len && dot <= len * len + POINT_ON_EDGE_EPSILON * len
}
