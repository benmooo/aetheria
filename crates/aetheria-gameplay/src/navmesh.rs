//! Deterministic 2D convex-polygon navigation mesh and funnel pathfinding.
//!
//! Provides greedy maximal-rectangle merging from [`NavGrid`], validated convex
//! CCW polygon mesh construction, deterministic centroid A* search, and 2D
//! Simple Stupid Funnel Algorithm (SSFA) string-pulling.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use aetheria_math::{Vec2, canonicalize_f32, canonicalize_f64, hypot_f64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::GameplayError;
use crate::spatial_ai::{GridCoord, NavGrid};

const GEOM_EPS: f64 = 1e-4;
const POINT_EPS: f64 = 1e-5;
const AREA_EPS: f64 = 1e-6;
const FUNNEL_EPS_SQ: f64 = 1e-10;

/// Directed portal edge from a [`NavPolygon`] to an adjacent neighbor polygon.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NavPortal {
    /// Target polygon identifier.
    pub neighbor_id: u32,
    /// Left endpoint of the shared portal edge when looking into `neighbor_id`.
    pub left: Vec2,
    /// Right endpoint of the shared portal edge when looking into `neighbor_id`.
    pub right: Vec2,
}

/// Convex counter-clockwise polygon node inside a [`NavMesh2D`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NavPolygon {
    /// Unique polygon identifier within the mesh.
    pub id: u32,
    /// Convex CCW boundary vertices in `(x, y)` world coordinates.
    pub vertices: Vec<Vec2>,
    /// Adjacent portals sorted deterministically by `neighbor_id`.
    pub neighbors: Vec<NavPortal>,
}

/// Deterministic 2D navigation mesh composed of linked convex polygons.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NavMesh2D {
    /// Convex polygons forming the navigable region.
    pub polygons: Vec<NavPolygon>,
}

/// Result of [`find_navmesh_path`]: polygon corridor, taut waypoints, and Euclidean cost.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NavMeshPath {
    /// Ordered sequence of traversed polygon IDs from start to goal.
    pub polygon_ids: Vec<u32>,
    /// Smoothed, taut 2D waypoints from `start` to `goal` via funnel string-pulling.
    pub waypoints: Vec<Vec2>,
    /// Total Euclidean path length along `waypoints`.
    pub total_cost: f64,
}

impl NavMesh2D {
    /// Greedily merges maximal walkable rectangular runs in deterministic `(y, x)` order
    /// into convex polygons and links shared boundary segments as [`NavPortal`]s.
    #[must_use]
    pub fn from_nav_grid(grid: &NavGrid) -> Self {
        let (w, h) = (grid.width as usize, grid.height as usize);
        if w == 0 || h == 0 {
            return Self::default();
        }
        let cs = f64::from(grid.cell_size_milli) / 1000.0;
        let mut visited = vec![false; w.saturating_mul(h)];
        let mut polygons = Vec::new();
        let walkable = |cx: usize, cy: usize, vis: &[bool]| {
            !vis[cy * w + cx] && grid.is_walkable(GridCoord::new(cx as i32, cy as i32))
        };

        for y in 0..h {
            for x in 0..w {
                if !walkable(x, y, &visited) {
                    continue;
                }
                let mut max_w = 1usize;
                while x + max_w < w && walkable(x + max_w, y, &visited) {
                    max_w += 1;
                }
                let mut max_h = 1usize;
                while y + max_h < h && (0..max_w).all(|dx| walkable(x + dx, y + max_h, &visited)) {
                    max_h += 1;
                }
                for dy in 0..max_h {
                    for dx in 0..max_w {
                        visited[(y + dy) * w + (x + dx)] = true;
                    }
                }
                let x0 = canonicalize_f32(((x as f64) * cs) as f32);
                let y0 = canonicalize_f32(((y as f64) * cs) as f32);
                let x1 = canonicalize_f32((((x + max_w) as f64) * cs) as f32);
                let y1 = canonicalize_f32((((y + max_h) as f64) * cs) as f32);
                polygons.push(NavPolygon {
                    id: polygons.len() as u32,
                    vertices: vec![
                        Vec2::new(x0, y0),
                        Vec2::new(x1, y0),
                        Vec2::new(x1, y1),
                        Vec2::new(x0, y1),
                    ],
                    neighbors: Vec::new(),
                });
            }
        }

        link_shared_portals(&mut polygons);
        Self { polygons }
    }

    /// Validates convex CCW polygons (`>= 3` finite vertices, positive area, no reflex
    /// corners or fold-backs) and auto-links shared boundary edges as [`NavPortal`] pairs.
    pub fn from_polygons(polygons: Vec<Vec<Vec2>>) -> Result<Self, GameplayError> {
        let mut built = Vec::with_capacity(polygons.len());
        for (idx, raw_verts) in polygons.into_iter().enumerate() {
            let vertices = validate_convex_ccw_polygon(idx, raw_verts)?;
            built.push(NavPolygon {
                id: idx as u32,
                vertices,
                neighbors: Vec::new(),
            });
        }
        link_shared_portals(&mut built);
        Ok(Self { polygons: built })
    }

    /// Deterministically locates the polygon containing `pos`, breaking boundary ties by
    /// lowest `polygon.id`.
    #[must_use]
    pub fn locate_point(&self, pos: Vec2) -> Option<u32> {
        if !pos.is_finite() {
            return None;
        }
        self.polygons
            .iter()
            .filter(|poly| point_in_convex_ccw(&poly.vertices, pos))
            .map(|poly| poly.id)
            .min()
    }
}

fn poly_err(field: &str, reason: &str) -> GameplayError {
    GameplayError::InvalidConfig {
        field: field.to_string(),
        reason: reason.to_string(),
    }
}

fn validate_convex_ccw_polygon(idx: usize, verts: Vec<Vec2>) -> Result<Vec<Vec2>, GameplayError> {
    let field = format!("navmesh.polygons[{idx}].vertices");
    if verts.len() < 3 {
        return Err(poly_err(&field, "polygon must contain at least 3 vertices"));
    }
    if verts.iter().any(|v| !v.is_finite()) {
        return Err(poly_err(&field, "polygon vertices must be finite"));
    }
    let clean: Vec<Vec2> = verts.into_iter().map(Vec2::canonicalized).collect();
    let n = clean.len();
    let mut area_twice = 0.0_f64;

    for i in 0..n {
        let (a, b) = (clean[i], clean[(i + 1) % n]);
        let (dx, dy) = (
            f64::from(b.x) - f64::from(a.x),
            f64::from(b.y) - f64::from(a.y),
        );
        if dx * dx + dy * dy <= POINT_EPS * POINT_EPS {
            return Err(poly_err(
                &field,
                "polygon contains duplicate or zero-length edge",
            ));
        }
        area_twice += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
    }
    if area_twice <= AREA_EPS {
        return Err(poly_err(&field, "polygon must have positive CCW area"));
    }

    for i in 0..n {
        let (a, b) = (clean[i], clean[(i + 1) % n]);
        let edge_len = edge_len_f64(a, b);
        for (k, &c) in clean.iter().enumerate() {
            if k == i || k == (i + 1) % n {
                continue;
            }
            let cross = triarea2_f64(a, b, c);
            if cross < -POINT_EPS * edge_len {
                return Err(poly_err(
                    &field,
                    "polygon is non-convex or self-intersecting",
                ));
            }
            if k == (i + 2) % n && cross.abs() <= POINT_EPS * edge_len {
                let dot = (f64::from(b.x) - f64::from(a.x)) * (f64::from(c.x) - f64::from(b.x))
                    + (f64::from(b.y) - f64::from(a.y)) * (f64::from(c.y) - f64::from(b.y));
                if dot <= 0.0 {
                    return Err(poly_err(&field, "polygon contains a 180-degree fold-back"));
                }
            }
        }
    }
    Ok(clean)
}

fn link_shared_portals(polygons: &mut [NavPolygon]) {
    let n = polygons.len();
    for i in 0..n {
        for j in (i + 1)..n {
            if let Some((portal_ij, portal_ji)) = shared_edge_portal(&polygons[i], &polygons[j]) {
                polygons[i].neighbors.push(portal_ij);
                polygons[j].neighbors.push(portal_ji);
            }
        }
    }
    for poly in polygons {
        poly.neighbors.sort_by_key(|p| p.neighbor_id);
        poly.neighbors.dedup_by_key(|p| p.neighbor_id);
    }
}

fn shared_edge_portal(a: &NavPolygon, b: &NavPolygon) -> Option<(NavPortal, NavPortal)> {
    let (na, nb) = (a.vertices.len(), b.vertices.len());
    let mut best: Option<(f64, NavPortal, NavPortal)> = None;

    for ia in 0..na {
        let (a0, a1) = (a.vertices[ia], a.vertices[(ia + 1) % na]);
        let (adx, ady) = (
            f64::from(a1.x) - f64::from(a0.x),
            f64::from(a1.y) - f64::from(a0.y),
        );
        let len_a = hypot_f64(adx, ady);
        if len_a <= GEOM_EPS {
            continue;
        }
        let (ux, uy) = (adx / len_a, ady / len_a);

        for ib in 0..nb {
            let (b0, b1) = (b.vertices[ib], b.vertices[(ib + 1) % nb]);
            let (bdx, bdy) = (
                f64::from(b1.x) - f64::from(b0.x),
                f64::from(b1.y) - f64::from(b0.y),
            );
            if bdx * ux + bdy * uy >= -GEOM_EPS {
                continue;
            }
            let d0 = ((f64::from(b0.x) - f64::from(a0.x)) * uy
                - (f64::from(b0.y) - f64::from(a0.y)) * ux)
                .abs();
            let d1 = ((f64::from(b1.x) - f64::from(a0.x)) * uy
                - (f64::from(b1.y) - f64::from(a0.y)) * ux)
                .abs();
            if d0 > GEOM_EPS || d1 > GEOM_EPS {
                continue;
            }
            let t_b0 =
                (f64::from(b0.x) - f64::from(a0.x)) * ux + (f64::from(b0.y) - f64::from(a0.y)) * uy;
            let t_b1 =
                (f64::from(b1.x) - f64::from(a0.x)) * ux + (f64::from(b1.y) - f64::from(a0.y)) * uy;
            let overlap = t_b0.min(len_a) - t_b1.max(0.0);
            if overlap <= GEOM_EPS {
                continue;
            }
            let p_start = if t_b1 <= GEOM_EPS { a0 } else { b1 }.canonicalized();
            let p_end = if t_b0 >= len_a - GEOM_EPS { a1 } else { b0 }.canonicalized();
            let portal_ab = NavPortal {
                neighbor_id: b.id,
                left: p_start,
                right: p_end,
            };
            let portal_ba = NavPortal {
                neighbor_id: a.id,
                left: p_end,
                right: p_start,
            };
            if best.as_ref().is_none_or(|(len, _, _)| overlap > *len) {
                best = Some((overlap, portal_ab, portal_ba));
            }
        }
    }
    best.map(|(_, ab, ba)| (ab, ba))
}

fn point_in_convex_ccw(vertices: &[Vec2], pos: Vec2) -> bool {
    let n = vertices.len();
    n >= 3
        && (0..n).all(|i| {
            let (a, b) = (vertices[i], vertices[(i + 1) % n]);
            triarea2_f64(a, b, pos) >= -POINT_EPS * edge_len_f64(a, b)
        })
}

#[inline]
fn edge_len_f64(a: Vec2, b: Vec2) -> f64 {
    hypot_f64(
        f64::from(b.x) - f64::from(a.x),
        f64::from(b.y) - f64::from(a.y),
    )
}

#[inline]
fn triarea2_f64(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    let (abx, aby) = (
        f64::from(b.x) - f64::from(a.x),
        f64::from(b.y) - f64::from(a.y),
    );
    let (acx, acy) = (
        f64::from(c.x) - f64::from(a.x),
        f64::from(c.y) - f64::from(a.y),
    );
    abx * acy - aby * acx
}

#[inline]
fn points_close(a: Vec2, b: Vec2) -> bool {
    let (dx, dy) = (
        f64::from(a.x) - f64::from(b.x),
        f64::from(a.y) - f64::from(b.y),
    );
    dx * dx + dy * dy <= FUNNEL_EPS_SQ
}

fn polygon_centroid(vertices: &[Vec2]) -> (f64, f64) {
    let n = vertices.len() as f64;
    let sx: f64 = vertices.iter().map(|v| f64::from(v.x)).sum();
    let sy: f64 = vertices.iter().map(|v| f64::from(v.y)).sum();
    (canonicalize_f64(sx / n), canonicalize_f64(sy / n))
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct PolyAstarNode {
    f_bits: u64,
    g_bits: u64,
    poly_id: u32,
}

impl Ord for PolyAstarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f_bits
            .cmp(&self.f_bits)
            .then_with(|| other.g_bits.cmp(&self.g_bits))
            .then_with(|| other.poly_id.cmp(&self.poly_id))
    }
}

impl PartialOrd for PolyAstarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Deterministic A* over polygon centroids followed by 2D Simple Stupid Funnel Algorithm
/// string-pulling yielding smooth, taut waypoints from `start` to `goal`.
#[must_use]
pub fn find_navmesh_path(
    mesh: &NavMesh2D,
    start: Vec2,
    goal: Vec2,
    max_expansions: usize,
) -> Option<NavMeshPath> {
    if !start.is_finite() || !goal.is_finite() {
        return None;
    }
    let (start_c, goal_c) = (start.canonicalized(), goal.canonicalized());
    let start_poly = mesh.locate_point(start_c)?;
    let goal_poly = mesh.locate_point(goal_c)?;

    if start_poly == goal_poly {
        let mut waypoints = vec![start_c];
        if !points_close(start_c, goal_c) {
            waypoints.push(goal_c);
        }
        return Some(NavMeshPath {
            polygon_ids: vec![start_poly],
            waypoints,
            total_cost: canonicalize_f64(edge_len_f64(start_c, goal_c)),
        });
    }
    if max_expansions == 0 {
        return None;
    }

    let mut id_to_idx = BTreeMap::new();
    let mut centroids = BTreeMap::new();
    for (idx, poly) in mesh.polygons.iter().enumerate() {
        id_to_idx.insert(poly.id, idx);
        centroids.insert(poly.id, polygon_centroid(&poly.vertices));
    }

    let (start_center, goal_center) = (*centroids.get(&start_poly)?, *centroids.get(&goal_poly)?);
    let h0 = canonicalize_f64(hypot_f64(
        goal_center.0 - start_center.0,
        goal_center.1 - start_center.1,
    ));

    let mut open = BinaryHeap::new();
    let mut g_score = BTreeMap::from([(start_poly, 0.0_f64)]);
    let mut came_from = BTreeMap::new();
    open.push(PolyAstarNode {
        f_bits: h0.to_bits(),
        g_bits: 0.0_f64.to_bits(),
        poly_id: start_poly,
    });

    let mut expanded = 0usize;
    let mut found = false;
    while let Some(node) = open.pop() {
        let best_g = g_score.get(&node.poly_id).copied().unwrap_or(f64::INFINITY);
        if node.g_bits > best_g.to_bits() {
            continue;
        }
        if node.poly_id == goal_poly {
            found = true;
            break;
        }
        expanded += 1;
        if expanded > max_expansions {
            return None;
        }

        let cur_idx = *id_to_idx.get(&node.poly_id)?;
        let cur_center = centroids[&node.poly_id];
        let cur_g = g_score[&node.poly_id];
        let mut neighbors = mesh.polygons[cur_idx].neighbors.clone();
        neighbors.sort_by_key(|p| p.neighbor_id);

        for portal in neighbors {
            let next_id = portal.neighbor_id;
            let Some(&next_center) = centroids.get(&next_id) else {
                continue;
            };
            let step = hypot_f64(next_center.0 - cur_center.0, next_center.1 - cur_center.1);
            let tentative_g = canonicalize_f64(cur_g + step);
            let prev_best = g_score.get(&next_id).copied().unwrap_or(f64::INFINITY);
            if tentative_g < prev_best {
                g_score.insert(next_id, tentative_g);
                came_from.insert(next_id, node.poly_id);
                let h = hypot_f64(goal_center.0 - next_center.0, goal_center.1 - next_center.1);
                let f = canonicalize_f64(tentative_g + h);
                open.push(PolyAstarNode {
                    f_bits: f.to_bits(),
                    g_bits: tentative_g.to_bits(),
                    poly_id: next_id,
                });
            }
        }
    }
    if !found {
        return None;
    }

    let polygon_ids = reconstruct_poly_corridor(start_poly, goal_poly, &came_from);
    let waypoints = string_pull_funnel(mesh, &id_to_idx, &polygon_ids, start_c, goal_c)?;
    let total_cost = canonicalize_f64(waypoints.windows(2).map(|w| edge_len_f64(w[0], w[1])).sum());
    Some(NavMeshPath {
        polygon_ids,
        waypoints,
        total_cost,
    })
}

fn reconstruct_poly_corridor(start: u32, goal: u32, came_from: &BTreeMap<u32, u32>) -> Vec<u32> {
    let mut path = vec![goal];
    let mut cur = goal;
    while cur != start {
        let Some(&prev) = came_from.get(&cur) else {
            break;
        };
        if prev == cur {
            break;
        }
        path.push(prev);
        cur = prev;
    }
    path.reverse();
    path
}

fn string_pull_funnel(
    mesh: &NavMesh2D,
    id_to_idx: &BTreeMap<u32, usize>,
    corridor: &[u32],
    start: Vec2,
    goal: Vec2,
) -> Option<Vec<Vec2>> {
    let mut portals: Vec<(Vec2, Vec2)> = Vec::with_capacity(corridor.len() + 1);
    portals.push((start, start));
    for win in corridor.windows(2) {
        let poly_idx = *id_to_idx.get(&win[0])?;
        let portal = mesh.polygons[poly_idx]
            .neighbors
            .iter()
            .find(|p| p.neighbor_id == win[1])?;
        portals.push((portal.left.canonicalized(), portal.right.canonicalized()));
    }
    portals.push((goal, goal));

    let mut waypoints = vec![start];
    let (mut apex, mut portal_left, mut portal_right) = (start, start, start);
    let (mut left_index, mut right_index) = (0usize, 0usize);
    let max_iters = portals
        .len()
        .saturating_mul(portals.len())
        .saturating_add(16);
    let (mut iters, mut i) = (0usize, 1usize);

    while i < portals.len() && iters < max_iters {
        iters += 1;
        let (left, right) = portals[i];

        if triarea2_f64(apex, portal_right, right) <= 0.0 {
            if points_close(apex, portal_right) || triarea2_f64(apex, portal_left, right) > 0.0 {
                portal_right = right;
                right_index = i;
            } else {
                if !points_close(*waypoints.last().unwrap_or(&apex), portal_left) {
                    waypoints.push(portal_left);
                }
                apex = portal_left;
                let apex_index = left_index;
                (portal_left, portal_right) = (apex, apex);
                (left_index, right_index) = (apex_index, apex_index);
                i = apex_index + 1;
                continue;
            }
        }

        if triarea2_f64(apex, portal_left, left) >= 0.0 {
            if points_close(apex, portal_left) || triarea2_f64(apex, portal_right, left) < 0.0 {
                portal_left = left;
                left_index = i;
            } else {
                if !points_close(*waypoints.last().unwrap_or(&apex), portal_right) {
                    waypoints.push(portal_right);
                }
                apex = portal_right;
                let apex_index = right_index;
                (portal_left, portal_right) = (apex, apex);
                (left_index, right_index) = (apex_index, apex_index);
                i = apex_index + 1;
                continue;
            }
        }
        i += 1;
    }

    if !points_close(*waypoints.last().unwrap_or(&start), goal) {
        waypoints.push(goal);
    }
    Some(waypoints)
}
