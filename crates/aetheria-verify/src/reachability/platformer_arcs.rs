//! Parabolic jump-arc sampling and wall-jump climb edge generation for platformer reachability.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aetheria_spec::CompiledLevel;

use super::grid::{PlatformerTile, classify_platformer_tile};
use super::platformer::StandInfo;
use super::types::{PlatformerEdgeKind, PlatformerReachConfig};

/// Computes the feasible normalized flight-time interval `[u_lo, u_hi]` for a ballistic jump
/// from `(0, 0)` to `(dx, dy)` (Y-down) under max apex height `h_max` and max flat span `d_max`.
pub(super) fn compute_jump_time_window(
    dx: f32,
    dy: f32,
    h_max: f32,
    d_max: f32,
) -> Option<(f32, f32)> {
    let disc = 1.0 + dy / h_max;
    if disc < -1e-4 {
        return None;
    }
    let root = disc.max(0.0).sqrt();
    let u_hi = 1.0 + root;

    // Horizontal run-speed limit: u >= 2 * |dx| / d_max.
    let mut u_lo = (2.0 * dx.abs()) / d_max;
    // Non-negative upward launch velocity (a >= 0): u^2 >= dy / h_max.
    if dy > 0.0 {
        let u_fall = (dy / h_max).sqrt();
        if u_fall > u_lo {
            u_lo = u_fall;
        }
    }
    // Land at apex or while descending (u >= a): u^2 >= -dy / h_max.
    if dy < 0.0 {
        let u_apex = (-dy / h_max).sqrt();
        if u_apex > u_lo {
            u_lo = u_apex;
        }
    }

    if u_lo > u_hi + 1e-4 {
        return None;
    }
    let u_lo_clamped = u_lo.min(u_hi).max(1e-4);
    Some((u_lo_clamped, u_hi.max(u_lo_clamped)))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sample_parabolic_arc(
    x0: usize,
    y0: usize,
    dx: f32,
    dy: f32,
    u: f32,
    h_max: f32,
    player_height_tiles: u32,
    w: usize,
    h: usize,
    tiles: &[String],
    key_bits: &BTreeMap<String, u64>,
    switch_bits: &BTreeMap<String, u64>,
    tile_shards: &[Option<usize>],
) -> Option<(u64, u64, Vec<usize>)> {
    let a = (u * u - dy / h_max) / (2.0 * u);
    let steps = ((dx.abs() + dy.abs()) * 6.0).ceil().clamp(12.0, 96.0) as usize;
    let ph = player_height_tiles as f32;
    let eps = 1e-3_f32;

    let mut req_k = 0u64;
    let mut req_s = 0u64;
    let mut shards: BTreeSet<usize> = BTreeSet::new();

    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x_center = x0 as f32 + 0.5 + t * dx;
        let feet_y = y0 as f32 + 1.0 + t * dy + h_max * ((t * u) * (t * u) - 2.0 * a * (t * u));
        // If we hit a straight drop / slight numerical overshoot past t=1, clamp cleanly.
        let y_bot = feet_y - eps;
        let y_top = feet_y - ph + eps;

        let cx_lo = (x_center - 0.30).floor() as isize;
        let cx_hi = (x_center + 0.30).floor() as isize;
        let cy_top = y_top.floor() as isize;
        let cy_bot = y_bot.floor() as isize;

        for cy in cy_top..=cy_bot {
            for cx in cx_lo..=cx_hi {
                if cx < 0 || cx >= w as isize || cy >= h as isize {
                    return None;
                }
                if cy < 0 {
                    // Open sky above row 0.
                    continue;
                }
                let idx = cy as usize * w + cx as usize;
                match classify_platformer_tile(&tiles[idx]) {
                    PlatformerTile::Solid | PlatformerTile::Void => return None,
                    PlatformerTile::Hazard => return None,
                    PlatformerTile::LockedDoor(k) => req_k |= key_bits[k],
                    PlatformerTile::SwitchGate(sw) => req_s |= switch_bits[sw],
                    PlatformerTile::Air | PlatformerTile::OneWayUp => {}
                }
                if let Some(sh) = tile_shards[idx] {
                    shards.insert(sh);
                }
            }
        }
    }

    Some((req_k, req_s, shards.into_iter().collect()))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn add_wall_jump_edges(
    level: &CompiledLevel,
    config: &PlatformerReachConfig,
    stands: &[StandInfo],
    stand_map: &[Option<usize>],
    key_bits: &BTreeMap<String, u64>,
    switch_bits: &BTreeMap<String, u64>,
    tile_shards: &[Option<usize>],
    add_edge: &mut impl FnMut(usize, usize, PlatformerEdgeKind, u64, u64, &[usize]),
) {
    let w = level.width as usize;
    let h = level.height as usize;

    let is_solid_wall = |x: isize, y: isize| -> bool {
        if x < 0 || x >= w as isize || y < 0 || y >= h as isize {
            return false;
        }
        matches!(
            classify_platformer_tile(&level.tiles[y as usize * w + x as usize]),
            PlatformerTile::Solid
        )
    };

    let cell_clear = |x: isize, y: isize| -> bool {
        if x < 0 || x >= w as isize || y < 0 || y >= h as isize {
            return false;
        }
        for dh in 0..config.player_height_tiles as isize {
            let cy = y - dh;
            if cy < 0 {
                continue;
            }
            if matches!(
                classify_platformer_tile(&level.tiles[cy as usize * w + x as usize]),
                PlatformerTile::Solid | PlatformerTile::Void | PlatformerTile::Hazard
            ) {
                return false;
            }
        }
        true
    };

    // Derive wall-latch cells: (col, row, wall_dir) where wall_dir is -1 (wall on left) or +1 (wall on right).
    #[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
    struct WallLatch {
        col: usize,
        row: usize,
        wall_dir: isize,
    }

    let mut latches: Vec<WallLatch> = Vec::new();
    for row in 0..h {
        for col in 0..w {
            if !cell_clear(col as isize, row as isize) {
                continue;
            }
            if is_solid_wall(col as isize - 1, row as isize) {
                latches.push(WallLatch {
                    col,
                    row,
                    wall_dir: -1,
                });
            }
            if is_solid_wall(col as isize + 1, row as isize) {
                latches.push(WallLatch {
                    col,
                    row,
                    wall_dir: 1,
                });
            }
        }
    }

    if latches.is_empty() {
        return;
    }

    let wj_h = config.wall_jump_height_tiles;
    let wj_d = config.wall_jump_distance_tiles;
    let j_h = config.max_jump_height_tiles;
    let j_d = config.max_jump_distance_tiles;

    struct LatchEdge {
        target: usize,
        req_keys: u64,
        req_switches: u64,
        shards: Vec<usize>,
    }

    // Precompute latch -> latch kick edges (must kick away from attached wall).
    let mut latch_adj: Vec<Vec<LatchEdge>> = (0..latches.len()).map(|_| Vec::new()).collect();
    for (i, a) in latches.iter().enumerate() {
        let kick_sign = -a.wall_dir;
        for (j, b) in latches.iter().enumerate() {
            if i == j {
                continue;
            }
            let dx_i = b.col as isize - a.col as isize;
            let dy_i = b.row as isize - a.row as isize;
            // Kick horizontally away from attached wall.
            if dx_i * kick_sign <= 0 {
                continue;
            }
            let dx = dx_i as f32;
            let dy = dy_i as f32;
            if -dy > wj_h + 1e-4 {
                continue;
            }
            let Some((u_lo, u_hi)) = compute_jump_time_window(dx, dy, wj_h, wj_d) else {
                continue;
            };
            let arc = [u_lo, 0.5 * (u_lo + u_hi), u_hi].into_iter().find_map(|u| {
                sample_parabolic_arc(
                    a.col,
                    a.row,
                    dx,
                    dy,
                    u,
                    wj_h,
                    config.player_height_tiles,
                    w,
                    h,
                    &level.tiles,
                    key_bits,
                    switch_bits,
                    tile_shards,
                )
            });
            if let Some((req_keys, req_switches, shards)) = arc {
                latch_adj[i].push(LatchEdge {
                    target: j,
                    req_keys,
                    req_switches,
                    shards,
                });
            }
        }
    }

    // Index latch coordinates for starting wall-jump climbs from stands adjacent to walls.
    let mut latch_index: BTreeMap<WallLatch, usize> = BTreeMap::new();
    for (i, &l) in latches.iter().enumerate() {
        latch_index.insert(l, i);
    }

    // Precompute latch -> stand landing edges.
    let mut latch_to_stands: Vec<Vec<LatchEdge>> = (0..latches.len()).map(|_| Vec::new()).collect();
    for (i, a) in latches.iter().enumerate() {
        let kick_sign = -a.wall_dir;
        for (sid, s) in stands.iter().enumerate() {
            let dx_i = s.col as isize - a.col as isize;
            let dy_i = s.row as isize - a.row as isize;
            // Allow kicking away onto a ledge or pulling up onto the wall's own top ledge.
            let pull_up_same_wall = dx_i == a.wall_dir && dy_i == -1;
            if !pull_up_same_wall && dx_i * kick_sign <= 0 {
                continue;
            }
            let dx = dx_i as f32;
            let dy = dy_i as f32;
            if -dy > wj_h + 1e-4 {
                continue;
            }
            let Some((u_lo, u_hi)) = compute_jump_time_window(dx, dy, wj_h, wj_d) else {
                continue;
            };
            let arc = [u_lo, 0.5 * (u_lo + u_hi), u_hi].into_iter().find_map(|u| {
                sample_parabolic_arc(
                    a.col,
                    a.row,
                    dx,
                    dy,
                    u,
                    wj_h,
                    config.player_height_tiles,
                    w,
                    h,
                    &level.tiles,
                    key_bits,
                    switch_bits,
                    tile_shards,
                )
            });
            if let Some((req_keys, req_switches, shards)) = arc {
                latch_to_stands[i].push(LatchEdge {
                    target: sid,
                    req_keys,
                    req_switches,
                    shards,
                });
            }
        }
    }

    // For each stand, find wall latches reachable by an initial jump, then BFS across latches.
    for (from_id, s0) in stands.iter().enumerate() {
        let mut seen: BTreeSet<(usize, u64, u64)> = BTreeSet::new();
        let mut q: VecDeque<(usize, u64, u64, Vec<usize>)> = VecDeque::new();

        for (li, l) in latches.iter().enumerate() {
            // Skip latches sitting directly on another stand (player starts standing there instead).
            if stand_map[l.row * w + l.col] == Some(from_id) && l.col == s0.col && l.row == s0.row {
                // Player can immediately jump straight up along the wall from this stand.
                if let Some(&up_idx) = latch_index.get(&WallLatch {
                    col: l.col,
                    row: l.row.saturating_sub(1),
                    wall_dir: l.wall_dir,
                }) && l.row > 0
                    && seen.insert((up_idx, 0, 0))
                {
                    q.push_back((up_idx, 0, 0, Vec::new()));
                }
            }
            let dx = l.col as f32 - s0.col as f32;
            let dy = l.row as f32 - s0.row as f32;
            if -dy > j_h + 1e-4 {
                continue;
            }
            if let Some(max_drop) = config.max_safe_drop_tiles
                && dy > max_drop as f32
            {
                continue;
            }
            let Some((u_lo, u_hi)) = compute_jump_time_window(dx, dy, j_h, j_d) else {
                continue;
            };
            let arc = [u_lo, 0.5 * (u_lo + u_hi), u_hi].into_iter().find_map(|u| {
                sample_parabolic_arc(
                    s0.col,
                    s0.row,
                    dx,
                    dy,
                    u,
                    j_h,
                    config.player_height_tiles,
                    w,
                    h,
                    &level.tiles,
                    key_bits,
                    switch_bits,
                    tile_shards,
                )
            });
            if let Some((rk, rs, sh)) = arc
                && seen.insert((li, rk, rs))
            {
                q.push_back((li, rk, rs, sh));
            }
        }

        while let Some((li, rk, rs, sh)) = q.pop_front() {
            for edge in &latch_to_stands[li] {
                let mut combined_sh = sh.clone();
                combined_sh.extend_from_slice(&edge.shards);
                add_edge(
                    from_id,
                    edge.target,
                    PlatformerEdgeKind::WallJump,
                    rk | edge.req_keys,
                    rs | edge.req_switches,
                    &combined_sh,
                );
            }
            for edge in &latch_adj[li] {
                let ck = rk | edge.req_keys;
                let cs = rs | edge.req_switches;
                if seen.insert((edge.target, ck, cs)) {
                    let mut combined_sh = sh.clone();
                    combined_sh.extend_from_slice(&edge.shards);
                    q.push_back((edge.target, ck, cs, combined_sh));
                }
            }
        }
    }
}
