//! Line-of-sight and grid reachability edge builders.

use std::collections::VecDeque;

use aetheria_ecs::EntityId;
use aetheria_math::{canonicalize_f32, hypot_f32};

use super::scene::{ColliderInfo, ColliderShape, SceneData};
use super::{SemanticWorldGraphConfig, WorldGraphEdge, WorldGraphEdgeKind, sanitize_radius};

const GRID_BOUND_CLAMP: f32 = 4096.0;
const HARD_MAX_REACHABILITY_CELLS: usize = 1_000_000;
const DEFAULT_CELL_SIZE: f32 = 8.0;

fn segment_closest_len2(x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let dx = x1 - x0;
    let dy = y1 - y0;
    dx * dx + dy * dy
}

fn segment_intersects_circle(x0: f32, y0: f32, x1: f32, y1: f32, cx: f32, cy: f32, r: f32) -> bool {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len2 = segment_closest_len2(x0, y0, x1, y1);
    let t = if len2 > 0.0 {
        let wx = cx - x0;
        let wy = cy - y0;
        ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let px = x0 + t * vx;
    let py = y0 + t * vy;
    let dx = cx - px;
    let dy = cy - py;
    dx * dx + dy * dy <= r * r
}

fn slab_axis(p: f32, d: f32, min_b: f32, max_b: f32, t0: f32, t1: f32) -> Option<(f32, f32)> {
    if d == 0.0 {
        return (p >= min_b && p <= max_b).then_some((t0, t1));
    }
    let inv = 1.0 / d;
    let (a, b) = ((min_b - p) * inv, (max_b - p) * inv);
    let (near, far) = if a <= b { (a, b) } else { (b, a) };
    let (next_min, next_max) = (t0.max(near), t1.min(far));
    (next_min <= next_max).then_some((next_min, next_max))
}

fn segment_intersects_aabb(x0: f32, y0: f32, x1: f32, y1: f32, aabb: [f32; 4]) -> bool {
    let Some((t0, t1)) = slab_axis(x0, x1 - x0, aabb[0], aabb[2], 0.0, 1.0) else {
        return false;
    };
    slab_axis(y0, y1 - y0, aabb[1], aabb[3], t0, t1).is_some()
}

fn segment_intersects_collider(x0: f32, y0: f32, x1: f32, y1: f32, occ: &ColliderInfo) -> bool {
    match occ.shape {
        ColliderShape::Circle { radius } => {
            segment_intersects_circle(x0, y0, x1, y1, occ.cx, occ.cy, radius)
        }
        ColliderShape::Cuboid { hw, hh } => segment_intersects_aabb(
            x0,
            y0,
            x1,
            y1,
            [occ.cx - hw, occ.cy - hh, occ.cx + hw, occ.cy + hh],
        ),
    }
}

fn segment_blocked(
    scene: &SceneData,
    focus: EntityId,
    fx: f32,
    fy: f32,
    target: EntityId,
    tx: f32,
    ty: f32,
) -> bool {
    scene.occluders.iter().any(|occ| {
        occ.entity != focus
            && occ.entity != target
            && segment_intersects_collider(fx, fy, tx, ty, occ)
    })
}

/// Builds `LineOfSight` edges from the focus node to visible nodes within `los_radius`.
pub(crate) fn build_los_edges(
    scene: &SceneData,
    config: &SemanticWorldGraphConfig,
) -> Vec<WorldGraphEdge> {
    let Some(focus) = scene.focus else {
        return Vec::new();
    };
    let Some(focus_node) = scene.nodes.iter().find(|n| n.entity == focus) else {
        return Vec::new();
    };
    let radius = sanitize_radius(config.los_radius);
    let mut edges = Vec::new();
    for target in &scene.nodes {
        if target.entity == focus {
            continue;
        }
        let distance =
            canonicalize_f32(hypot_f32(target.x - focus_node.x, target.y - focus_node.y));
        if !distance.is_finite() || distance > radius {
            continue;
        }
        if !segment_blocked(
            scene,
            focus,
            focus_node.x,
            focus_node.y,
            target.entity,
            target.x,
            target.y,
        ) {
            edges.push(WorldGraphEdge::new(
                focus,
                target.entity,
                WorldGraphEdgeKind::LineOfSight,
                distance,
            ));
        }
    }
    edges
}

struct ReachGrid {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    cell_size: f32,
    cols: usize,
    rows: usize,
    blocked: Vec<bool>,
}

fn grid_dim(min: f32, max: f32, cell_size: f32) -> usize {
    let span = (max - min).max(0.0);
    let raw = (span / cell_size).ceil();
    if !raw.is_finite() || raw <= 1.0 {
        1
    } else {
        raw as usize
    }
}

impl ReachGrid {
    fn new(scene: &SceneData, config: &SemanticWorldGraphConfig) -> Option<Self> {
        let max_cells = config
            .max_reachability_cells
            .min(HARD_MAX_REACHABILITY_CELLS);
        if max_cells == 0 || scene.nodes.is_empty() {
            return None;
        }
        let base_cell =
            if config.reachability_cell_size.is_finite() && config.reachability_cell_size > 0.0 {
                canonicalize_f32(config.reachability_cell_size)
            } else {
                DEFAULT_CELL_SIZE
            };

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for node in &scene.nodes {
            min_x = min_x.min(node.x);
            min_y = min_y.min(node.y);
            max_x = max_x.max(node.x);
            max_y = max_y.max(node.y);
        }
        for col in &scene.colliders {
            if col.is_sensor {
                continue;
            }
            let aabb = col.shape.aabb(col.cx, col.cy);
            min_x = min_x.min(aabb[0]);
            min_y = min_y.min(aabb[1]);
            max_x = max_x.max(aabb[2]);
            max_y = max_y.max(aabb[3]);
        }
        if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
            return None;
        }
        // Clamp to a bounded world window and add a one-cell margin so paths can route
        // around colliders that sit at the extremes of the node cloud.
        min_x = (min_x.max(-GRID_BOUND_CLAMP) - base_cell).max(-GRID_BOUND_CLAMP);
        min_y = (min_y.max(-GRID_BOUND_CLAMP) - base_cell).max(-GRID_BOUND_CLAMP);
        max_x = (max_x.min(GRID_BOUND_CLAMP) + base_cell).min(GRID_BOUND_CLAMP);
        max_y = (max_y.min(GRID_BOUND_CLAMP) + base_cell).min(GRID_BOUND_CLAMP);

        let mut cell_size = base_cell;
        let mut cols;
        let mut rows;
        let mut iterations = 0usize;
        loop {
            cols = grid_dim(min_x, max_x, cell_size);
            rows = grid_dim(min_y, max_y, cell_size);
            let cells = cols.saturating_mul(rows);
            if cells <= max_cells {
                break;
            }
            iterations += 1;
            if iterations > 256 {
                return None;
            }
            cell_size *= 2.0;
            if !cell_size.is_finite() {
                return None;
            }
        }

        let total = cols.saturating_mul(rows);
        let mut blocked = vec![false; total];
        for row in 0..rows {
            let cy = min_y + (row as f32 + 0.5) * cell_size;
            for col in 0..cols {
                let cx = min_x + (col as f32 + 0.5) * cell_size;
                if scene
                    .occluders
                    .iter()
                    .any(|occ| occ.shape.contains_point(occ.cx, occ.cy, cx, cy))
                {
                    blocked[row * cols + col] = true;
                }
            }
        }

        Some(Self {
            min_x,
            min_y,
            max_x,
            max_y,
            cell_size,
            cols,
            rows,
            blocked,
        })
    }

    fn cell_of(&self, x: f32, y: f32) -> Option<usize> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if x < self.min_x || x > self.max_x || y < self.min_y || y > self.max_y {
            return None;
        }
        let col = (((x - self.min_x) / self.cell_size).floor() as i64)
            .clamp(0, self.cols as i64 - 1) as usize;
        let row = (((y - self.min_y) / self.cell_size).floor() as i64)
            .clamp(0, self.rows as i64 - 1) as usize;
        Some(row * self.cols + col)
    }

    fn free_cell_near(&self, x: f32, y: f32) -> Option<usize> {
        let start = self.cell_of(x, y)?;
        if !self.blocked[start] {
            return Some(start);
        }
        let start_col = start % self.cols;
        let start_row = start / self.cols;
        let mut best: Option<(usize, usize, usize)> = None;
        for row in 0..self.rows {
            for col in 0..self.cols {
                let idx = row * self.cols + col;
                if self.blocked[idx] {
                    continue;
                }
                let dr = row.abs_diff(start_row);
                let dc = col.abs_diff(start_col);
                let candidate = (dr * dr + dc * dc, row, col);
                if best.is_none_or(|current| candidate < current) {
                    best = Some(candidate);
                }
            }
        }
        best.map(|(_, row, col)| row * self.cols + col)
    }

    fn bfs(&self, start: usize) -> Vec<u32> {
        let mut dist = vec![u32::MAX; self.blocked.len()];
        if self.blocked[start] {
            return dist;
        }
        dist[start] = 0;
        let mut queue = VecDeque::new();
        queue.push_back(start);
        while let Some(current) = queue.pop_front() {
            let d = dist[current];
            let row = current / self.cols;
            let col = current % self.cols;
            let neighbors = [
                (row > 0).then(|| (row - 1) * self.cols + col),
                (row + 1 < self.rows).then(|| (row + 1) * self.cols + col),
                (col > 0).then(|| row * self.cols + col - 1),
                (col + 1 < self.cols).then(|| row * self.cols + col + 1),
            ];
            for next in neighbors.into_iter().flatten() {
                if !self.blocked[next] && dist[next] == u32::MAX {
                    dist[next] = d + 1;
                    queue.push_back(next);
                }
            }
        }
        dist
    }
}

/// Builds `Reachability` edges from the focus node to grid-reachable nodes via 4-neighbor BFS.
pub(crate) fn build_reachability_edges(
    scene: &SceneData,
    config: &SemanticWorldGraphConfig,
) -> Vec<WorldGraphEdge> {
    let Some(focus) = scene.focus else {
        return Vec::new();
    };
    let Some(focus_node) = scene.nodes.iter().find(|n| n.entity == focus) else {
        return Vec::new();
    };
    let Some(grid) = ReachGrid::new(scene, config) else {
        return Vec::new();
    };
    let Some(start) = grid.free_cell_near(focus_node.x, focus_node.y) else {
        return Vec::new();
    };
    let dist = grid.bfs(start);
    let mut edges = Vec::new();
    for node in &scene.nodes {
        if node.entity == focus {
            continue;
        }
        let Some(cell) = grid.cell_of(node.x, node.y) else {
            continue;
        };
        if grid.blocked[cell] {
            continue;
        }
        let steps = dist[cell];
        if steps == u32::MAX {
            continue;
        }
        let distance = canonicalize_f32(steps as f32 * grid.cell_size);
        if distance.is_finite() {
            edges.push(WorldGraphEdge::new(
                focus,
                node.entity,
                WorldGraphEdgeKind::Reachability,
                distance,
            ));
        }
    }
    edges
}
