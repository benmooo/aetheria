//! Walk, fall, drop-through, and parabolic jump edge builders for the platformer stand graph.

use std::collections::BTreeMap;

use aetheria_spec::CompiledLevel;

use super::grid::{PlatformerTile, classify_platformer_tile};
use super::platformer::StandInfo;
use super::platformer_arcs::{compute_jump_time_window, sample_parabolic_arc};
use super::types::{PlatformerEdgeKind, PlatformerReachConfig};

pub(super) struct EdgeBuildCtx<'a> {
    pub(super) level: &'a CompiledLevel,
    pub(super) config: &'a PlatformerReachConfig,
    pub(super) w: usize,
    pub(super) h: usize,
    pub(super) stands: &'a [StandInfo],
    pub(super) stand_map: &'a [Option<usize>],
    pub(super) key_bits: &'a BTreeMap<String, u64>,
    pub(super) switch_bits: &'a BTreeMap<String, u64>,
    pub(super) tile_shards: &'a [Option<usize>],
}

pub(super) fn add_walk_fall_drop_edges(
    ctx: &EdgeBuildCtx<'_>,
    add_edge: &mut impl FnMut(usize, usize, PlatformerEdgeKind, u64, u64, &[usize]),
) {
    let w = ctx.w;
    let h = ctx.h;

    let tile_at = |x: isize, y: isize| -> PlatformerTile<'_> {
        if x < 0 || x >= w as isize || y >= h as isize {
            return PlatformerTile::Void;
        }
        if y < 0 {
            // Open sky above row 0; enclosed levels place explicit `wall_solid` ceiling tiles.
            return PlatformerTile::Air;
        }
        classify_platformer_tile(&ctx.level.tiles[y as usize * w + x as usize])
    };

    let stand_at = |x: isize, y: isize| -> Option<usize> {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            return None;
        }
        ctx.stand_map[y as usize * w + x as usize]
    };

    // Helper: check a vertical column drop starting from (col, start_row) down to first stand.
    let trace_fall = |col: isize,
                      start_row: isize,
                      origin_row: usize|
     -> Option<(usize, u64, u64, Vec<usize>)> {
        if col < 0 || col >= w as isize || start_row < 0 {
            return None;
        }
        let mut req_k = 0u64;
        let mut req_s = 0u64;
        let mut shards = Vec::new();
        let mut r = start_row;
        while r < h as isize {
            let t = tile_at(col, r);
            match t {
                PlatformerTile::Solid | PlatformerTile::Void | PlatformerTile::Hazard => {
                    return None;
                }
                PlatformerTile::LockedDoor(k) => req_k |= ctx.key_bits[k],
                PlatformerTile::SwitchGate(sw) => req_s |= ctx.switch_bits[sw],
                PlatformerTile::Air | PlatformerTile::OneWayUp => {}
            }
            if let Some(sh) = ctx.tile_shards[r as usize * w + col as usize] {
                shards.push(sh);
            }
            if let Some(dst) = stand_at(col, r) {
                let drop = r.saturating_sub(origin_row as isize) as u32;
                if let Some(max_drop) = ctx.config.max_safe_drop_tiles
                    && drop > max_drop
                {
                    return None;
                }
                return Some((dst, req_k, req_s, shards));
            }
            r += 1;
        }
        None
    };

    // Walk, Fall, DropThrough edges.
    for (sid, s) in ctx.stands.iter().enumerate() {
        for dx in [-1_isize, 1_isize] {
            let nx = s.col as isize + dx;
            let ny = s.row as isize;
            if nx < 0 || nx >= w as isize {
                continue;
            }
            if let Some(dst) = stand_at(nx, ny) {
                add_edge(sid, dst, PlatformerEdgeKind::Walk, 0, 0, &[]);
                continue;
            }
            // If adjacent cell is clear for the player's body, allow walking off and falling.
            let mut clear = true;
            let mut step_k = 0u64;
            let mut step_s = 0u64;
            let mut step_shards = Vec::new();
            for dh in 0..ctx.config.player_height_tiles as isize {
                let cy = ny - dh;
                let t = tile_at(nx, cy);
                match t {
                    PlatformerTile::Solid | PlatformerTile::Void | PlatformerTile::Hazard => {
                        clear = false;
                        break;
                    }
                    PlatformerTile::LockedDoor(k) => step_k |= ctx.key_bits[k],
                    PlatformerTile::SwitchGate(sw) => step_s |= ctx.switch_bits[sw],
                    PlatformerTile::Air | PlatformerTile::OneWayUp => {}
                }
                if cy >= 0
                    && let Some(sh) = ctx.tile_shards[cy as usize * w + nx as usize]
                {
                    step_shards.push(sh);
                }
            }
            if clear && let Some((dst, fk, fs, mut fshards)) = trace_fall(nx, ny + 1, s.row) {
                step_shards.append(&mut fshards);
                add_edge(
                    sid,
                    dst,
                    PlatformerEdgeKind::Fall,
                    step_k | fk,
                    step_s | fs,
                    &step_shards,
                );
            }
        }

        // Drop-through edge when standing on a one-way ledge.
        if ctx.config.allow_one_way_drop
            && s.on_one_way
            && let Some((dst, fk, fs, fshards)) =
                trace_fall(s.col as isize, s.row as isize + 2, s.row)
        {
            add_edge(sid, dst, PlatformerEdgeKind::DropThrough, fk, fs, &fshards);
        }
    }
}

pub(super) fn add_parabolic_jump_edges(
    ctx: &EdgeBuildCtx<'_>,
    add_edge: &mut impl FnMut(usize, usize, PlatformerEdgeKind, u64, u64, &[usize]),
) {
    let cap_h = ctx.config.max_jump_height_tiles;
    let cap_d = ctx.config.max_jump_distance_tiles;
    let max_rise_rows = cap_h.ceil() as isize;

    for (from_id, s0) in ctx.stands.iter().enumerate() {
        for (to_id, s1) in ctx.stands.iter().enumerate() {
            if from_id == to_id {
                continue;
            }
            let dx_i = s1.col as isize - s0.col as isize;
            let dy_i = s1.row as isize - s0.row as isize;
            if -dy_i > max_rise_rows {
                continue;
            }
            if let Some(max_drop) = ctx.config.max_safe_drop_tiles
                && dy_i > max_drop as isize
            {
                continue;
            }
            let dx = dx_i as f32;
            let dy = dy_i as f32;
            // Quick horizontal reject using exact parabolic reach envelope.
            let rise = -dy;
            if rise > cap_h + 1e-4 {
                continue;
            }
            let (u_lo, u_hi) = match compute_jump_time_window(dx, dy, cap_h, cap_d) {
                Some(win) => win,
                None => continue,
            };
            let candidates = [u_lo, 0.5 * (u_lo + u_hi), u_hi];
            let mut best: Option<(u64, u64, Vec<usize>)> = None;
            for u in candidates {
                if let Some((rk, rs, sh)) = sample_parabolic_arc(
                    s0.col,
                    s0.row,
                    dx,
                    dy,
                    u,
                    cap_h,
                    ctx.config.player_height_tiles,
                    ctx.w,
                    ctx.h,
                    &ctx.level.tiles,
                    ctx.key_bits,
                    ctx.switch_bits,
                    ctx.tile_shards,
                ) {
                    let gated_score = (rk.count_ones() + rs.count_ones()) as usize;
                    let replace = match &best {
                        None => true,
                        Some((bk, bs, bsh)) => {
                            let b_score = (bk.count_ones() + bs.count_ones()) as usize;
                            gated_score < b_score
                                || (gated_score == b_score && sh.len() > bsh.len())
                        }
                    };
                    if replace {
                        best = Some((rk, rs, sh));
                    }
                }
            }
            if let Some((rk, rs, sh)) = best {
                add_edge(from_id, to_id, PlatformerEdgeKind::Jump, rk, rs, &sh);
            }
        }
    }
}
