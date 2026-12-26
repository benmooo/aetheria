//! Static platformer jump-arc connectivity solver (`ADR-0010` §5).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aetheria_spec::CompiledLevel;

use super::diagnostics::{PlatformerDiagnosticInput, collect_platformer_diagnostics};
use super::grid::{
    PlatformerTile, alloc_bit, classify_platformer_tile, extract_key_id, extract_shard_label,
    extract_switch_id, is_exit_tile,
};
use super::platformer_arcs::add_wall_jump_edges;
use super::platformer_edges::{EdgeBuildCtx, add_parabolic_jump_edges, add_walk_fall_drop_edges};
use super::types::{
    PlatformerEdgeKind, PlatformerReachConfig, PlatformerReachReport, SoftlockIssue,
};
use crate::error::VerifyError;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct PlatformerEdge {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) kind: PlatformerEdgeKind,
    pub(super) required_keys: u64,
    pub(super) required_switches: u64,
    /// Indices into `shard_names` collected while traversing this edge mid-air.
    pub(super) traversed_shards: Vec<usize>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct PlatformerState {
    pub(super) stand: usize,
    pub(super) keys: u64,
    pub(super) switches: u64,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(super) struct StandInfo {
    pub(super) col: usize,
    pub(super) row: usize,
    pub(super) on_one_way: bool,
    pub(super) enter_key_bit: u64,
    pub(super) enter_switch_bit: u64,
}

/// Validates a platformer level using a deterministic stand-tile graph with walking, falling,
/// one-way ledge drop-through/jump-up, parabolic jump arcs, optional wall-jump climbs, optional
/// moving-platform bridges, and key/switch/shard progression bitmasks (`ADR-0010` §5).
///
/// The existing top-down solver [`super::solve_level_reachability`] is completely unchanged.
pub fn solve_platformer_reachability(
    level: &CompiledLevel,
    config: &PlatformerReachConfig,
) -> Result<PlatformerReachReport, VerifyError> {
    validate_platformer_config(level, config)?;

    let w = level.width as usize;
    let h = level.height as usize;

    // 1. Deterministically allocate key, switch, and shard indices.
    let mut key_bits: BTreeMap<String, u64> = BTreeMap::new();
    let mut switch_bits: BTreeMap<String, u64> = BTreeMap::new();
    let mut shard_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut shard_names: Vec<String> = Vec::new();
    let mut tile_shards: Vec<Option<usize>> = vec![None; w * h];

    for row in 0..h {
        for col in 0..w {
            let idx = row * w + col;
            let tag = &level.tiles[idx];
            match classify_platformer_tile(tag) {
                PlatformerTile::LockedDoor(k) => {
                    alloc_bit(&mut key_bits, k, "key")?;
                }
                PlatformerTile::SwitchGate(sw) => {
                    alloc_bit(&mut switch_bits, sw, "switch")?;
                }
                _ => {}
            }
            if let Some(k) = extract_key_id(tag) {
                alloc_bit(&mut key_bits, k, "key")?;
            }
            if let Some(sw) = extract_switch_id(tag) {
                alloc_bit(&mut switch_bits, sw, "switch")?;
            }
            if let Some(label) = extract_shard_label(tag, col, row) {
                let sid = if let Some(&existing) = shard_index.get(&label) {
                    existing
                } else {
                    let next = shard_names.len();
                    shard_names.push(label.clone());
                    shard_index.insert(label, next);
                    next
                };
                tile_shards[idx] = Some(sid);
            }
        }
    }

    let tile_at = |x: isize, y: isize| -> PlatformerTile<'_> {
        if x < 0 || x >= w as isize || y >= h as isize {
            return PlatformerTile::Void;
        }
        if y < 0 {
            // Open sky above row 0; enclosed levels place explicit `wall_solid` ceiling tiles.
            return PlatformerTile::Air;
        }
        classify_platformer_tile(&level.tiles[y as usize * w + x as usize])
    };

    let has_headroom = |col: usize, row: usize| -> bool {
        for dh in 0..config.player_height_tiles as isize {
            let cy = row as isize - dh;
            if matches!(
                tile_at(col as isize, cy),
                PlatformerTile::Solid | PlatformerTile::Void | PlatformerTile::Hazard
            ) {
                return false;
            }
        }
        true
    };

    // 2. Derive standable floor positions (passable cell directly above Solid or OneWayUp).
    let mut stand_map: Vec<Option<usize>> = vec![None; w * h];
    let mut stands: Vec<StandInfo> = Vec::new();
    let mut stand_keys: Vec<u64> = Vec::new();
    let mut stand_switches: Vec<u64> = Vec::new();
    let mut stand_shards: Vec<Vec<usize>> = Vec::new();
    let mut key_stands: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut exit_stands: BTreeSet<usize> = BTreeSet::new();

    for row in 0..h {
        for col in 0..w {
            let below = tile_at(col as isize, row as isize + 1);
            let on_one_way = match below {
                PlatformerTile::Solid => false,
                PlatformerTile::OneWayUp => true,
                _ => continue,
            };
            let cur = tile_at(col as isize, row as isize);
            if matches!(
                cur,
                PlatformerTile::Solid | PlatformerTile::Void | PlatformerTile::Hazard
            ) {
                continue;
            }
            if !has_headroom(col, row) {
                continue;
            }

            let sid = stands.len();
            let enter_key_bit = match cur {
                PlatformerTile::LockedDoor(k) => key_bits[k],
                _ => 0,
            };
            let enter_switch_bit = match cur {
                PlatformerTile::SwitchGate(sw) => switch_bits[sw],
                _ => 0,
            };

            let idx = row * w + col;
            let tag = &level.tiles[idx];
            stand_map[idx] = Some(sid);
            stands.push(StandInfo {
                col,
                row,
                on_one_way,
                enter_key_bit,
                enter_switch_bit,
            });

            let mut k_mask = 0u64;
            if let Some(k) = extract_key_id(tag) {
                let bit = key_bits[k];
                k_mask |= bit;
                key_stands.entry(k.to_string()).or_default().insert(sid);
            }
            let mut s_mask = 0u64;
            if let Some(sw) = extract_switch_id(tag) {
                s_mask |= switch_bits[sw];
            }
            let mut shards_here = Vec::new();
            if let Some(sh) = tile_shards[idx] {
                shards_here.push(sh);
            }
            if is_exit_tile(tag, level) {
                exit_stands.insert(sid);
            }

            stand_keys.push(k_mask);
            stand_switches.push(s_mask);
            stand_shards.push(shards_here);
        }
    }

    // Validate moving platform links against derived stand grid.
    let validated_links = validate_moving_platform_links(config, w, h, &stand_map)?;

    // Resolve entry stand (if marker sits in mid-air, drop straight down to first stand below).
    let entry_stand = level.entry_positions.first().and_then(|&(ex, ey)| {
        let cx = ex as usize;
        let cy = ey as usize;
        if cx >= w || cy >= h {
            return None;
        }
        if let Some(id) = stand_map[cy * w + cx] {
            return Some(id);
        }
        // Drop down through passable cells to find the supporting floor stand.
        let mut r = cy;
        while r < h {
            let t = tile_at(cx as isize, r as isize);
            if matches!(
                t,
                PlatformerTile::Solid | PlatformerTile::Void | PlatformerTile::Hazard
            ) {
                return None;
            }
            if let Some(id) = stand_map[r * w + cx] {
                return Some(id);
            }
            r += 1;
        }
        None
    });

    let Some(start_stand) = entry_stand else {
        return Ok(PlatformerReachReport {
            reachable: false,
            solution_path: Vec::new(),
            solution_edges: Vec::new(),
            unreached_targets: vec![level.exit.clone()],
            softlocks: vec![SoftlockIssue {
                region_id: usize::MAX,
                kind: "unreachable_exit".to_string(),
                detail: "entry spawn marker is not on or above a standable floor tile".to_string(),
            }],
            stand_count: stands.len(),
            edge_count: 0,
            expanded_states: 0,
        });
    };

    // 3. Build deterministic directed edges over stands.
    let mut edge_map: BTreeMap<(usize, usize, PlatformerEdgeKind, u64, u64), BTreeSet<usize>> =
        BTreeMap::new();
    let mut add_edge = |from: usize,
                        to: usize,
                        kind: PlatformerEdgeKind,
                        req_k: u64,
                        req_s: u64,
                        shards: &[usize]| {
        if from == to {
            return;
        }
        let entry = edge_map
            .entry((
                from,
                to,
                kind,
                req_k | stands[to].enter_key_bit,
                req_s | stands[to].enter_switch_bit,
            ))
            .or_default();
        for &sh in shards {
            entry.insert(sh);
        }
    };

    let edge_ctx = EdgeBuildCtx {
        level,
        config,
        w,
        h,
        stands: &stands,
        stand_map: &stand_map,
        key_bits: &key_bits,
        switch_bits: &switch_bits,
        tile_shards: &tile_shards,
    };
    add_walk_fall_drop_edges(&edge_ctx, &mut add_edge);
    add_parabolic_jump_edges(&edge_ctx, &mut add_edge);

    // Optional wall-jump climb edges (via wall-latch BFS from each stand).
    if config.allow_wall_jump {
        add_wall_jump_edges(
            level,
            config,
            &stands,
            &stand_map,
            &key_bits,
            &switch_bits,
            &tile_shards,
            &mut add_edge,
        );
    }

    // Explicit moving-platform bridge links.
    for (from_id, to_id, bidirectional) in validated_links {
        add_edge(
            from_id,
            to_id,
            PlatformerEdgeKind::MovingPlatform,
            0,
            0,
            &[],
        );
        if bidirectional {
            add_edge(
                to_id,
                from_id,
                PlatformerEdgeKind::MovingPlatform,
                0,
                0,
                &[],
            );
        }
    }

    // Materialize deterministic adjacency lists.
    let edges: Vec<PlatformerEdge> = edge_map
        .into_iter()
        .map(
            |((from, to, kind, required_keys, required_switches), shards)| PlatformerEdge {
                from,
                to,
                kind,
                required_keys,
                required_switches,
                traversed_shards: shards.into_iter().collect(),
            },
        )
        .collect();
    let edge_count = edges.len();
    let mut adj: Vec<Vec<&PlatformerEdge>> = vec![Vec::new(); stands.len()];
    for e in &edges {
        adj[e.from].push(e);
    }

    // 4. Deterministic BFS over (stand, key_mask, switch_mask).
    let start_state = PlatformerState {
        stand: start_stand,
        keys: stand_keys[start_stand],
        switches: stand_switches[start_stand],
    };

    let mut visited: BTreeSet<PlatformerState> = BTreeSet::new();
    let mut parent: BTreeMap<PlatformerState, (PlatformerState, PlatformerEdgeKind)> =
        BTreeMap::new();
    let mut queue: VecDeque<PlatformerState> = VecDeque::new();
    let mut entered_via_drop: BTreeSet<PlatformerState> = BTreeSet::new();

    visited.insert(start_state);
    queue.push_back(start_state);

    let mut expanded_states = 0usize;
    let mut reached_exit_state: Option<PlatformerState> = None;
    let mut collected_keys_union: u64 = start_state.keys;
    let mut reached_shards: BTreeSet<usize> = BTreeSet::new();
    for &sh in &stand_shards[start_stand] {
        reached_shards.insert(sh);
    }

    while let Some(state) = queue.pop_front() {
        expanded_states += 1;
        if expanded_states > config.max_expanded_states {
            return Err(VerifyError::SolverLimit(format!(
                "exceeded max_expanded_states ({})",
                config.max_expanded_states
            )));
        }
        collected_keys_union |= state.keys;
        if reached_exit_state.is_none() && exit_stands.contains(&state.stand) {
            reached_exit_state = Some(state);
        }

        for edge in &adj[state.stand] {
            if (state.keys & edge.required_keys) != edge.required_keys {
                continue;
            }
            if (state.switches & edge.required_switches) != edge.required_switches {
                continue;
            }
            for &sh in &edge.traversed_shards {
                reached_shards.insert(sh);
            }
            let next = PlatformerState {
                stand: edge.to,
                keys: state.keys | stand_keys[edge.to],
                switches: state.switches | stand_switches[edge.to],
            };
            for &sh in &stand_shards[edge.to] {
                reached_shards.insert(sh);
            }
            if visited.insert(next) {
                parent.insert(next, (state, edge.kind));
                if matches!(
                    edge.kind,
                    PlatformerEdgeKind::DropThrough | PlatformerEdgeKind::Fall
                ) {
                    entered_via_drop.insert(next);
                }
                queue.push_back(next);
            }
        }
    }

    let (solution_path, solution_edges) = if let Some(goal) = reached_exit_state {
        let mut rev_path = vec![(stands[goal.stand].col as u32, stands[goal.stand].row as u32)];
        let mut rev_edges = Vec::new();
        let mut cur = goal;
        while let Some(&(prev, kind)) = parent.get(&cur) {
            rev_path.push((stands[prev.stand].col as u32, stands[prev.stand].row as u32));
            rev_edges.push(kind);
            cur = prev;
        }
        rev_path.reverse();
        rev_edges.reverse();
        (rev_path, rev_edges)
    } else {
        (Vec::new(), Vec::new())
    };

    // 5. Report unreachable exit, shards, self-locking keys, and drop-in dead-end softlocks.
    let (unreached_targets, softlocks) =
        collect_platformer_diagnostics(&PlatformerDiagnosticInput {
            level,
            config,
            start_state,
            reached_exit: reached_exit_state.is_some(),
            shard_names: &shard_names,
            reached_shards: &reached_shards,
            key_bits: &key_bits,
            collected_keys_union,
            key_stands: &key_stands,
            entered_via_drop: &entered_via_drop,
            exit_stands: &exit_stands,
            stands: &stands,
            adj: &adj,
            stand_keys: &stand_keys,
            stand_switches: &stand_switches,
        });

    let reachable = reached_exit_state.is_some()
        && softlocks.is_empty()
        && (!config.require_all_shards || unreached_targets.is_empty());

    Ok(PlatformerReachReport {
        reachable,
        solution_path,
        solution_edges,
        unreached_targets,
        softlocks,
        stand_count: stands.len(),
        edge_count,
        expanded_states,
    })
}

fn validate_moving_platform_links(
    config: &PlatformerReachConfig,
    w: usize,
    h: usize,
    stand_map: &[Option<usize>],
) -> Result<Vec<(usize, usize, bool)>, VerifyError> {
    let mut validated_links: Vec<(usize, usize, bool)> =
        Vec::with_capacity(config.moving_platform_links.len());
    for link in &config.moving_platform_links {
        let (fx, fy) = (link.from.0 as usize, link.from.1 as usize);
        let (tx, ty) = (link.to.0 as usize, link.to.1 as usize);
        if fx >= w || fy >= h {
            return Err(VerifyError::InvalidArgs(format!(
                "moving platform link `from` {:?} is out of bounds",
                link.from
            )));
        }
        if tx >= w || ty >= h {
            return Err(VerifyError::InvalidArgs(format!(
                "moving platform link `to` {:?} is out of bounds",
                link.to
            )));
        }
        let Some(from_id) = stand_map[fy * w + fx] else {
            return Err(VerifyError::InvalidArgs(format!(
                "moving platform link `from` {:?} is not a standable tile",
                link.from
            )));
        };
        let Some(to_id) = stand_map[ty * w + tx] else {
            return Err(VerifyError::InvalidArgs(format!(
                "moving platform link `to` {:?} is not a standable tile",
                link.to
            )));
        };
        validated_links.push((from_id, to_id, link.bidirectional));
    }
    Ok(validated_links)
}

fn validate_platformer_config(
    level: &CompiledLevel,
    config: &PlatformerReachConfig,
) -> Result<(), VerifyError> {
    if !config.max_jump_height_tiles.is_finite() || config.max_jump_height_tiles <= 0.0 {
        return Err(VerifyError::InvalidArgs(format!(
            "max_jump_height_tiles must be finite and > 0, got {}",
            config.max_jump_height_tiles
        )));
    }
    if !config.max_jump_distance_tiles.is_finite() || config.max_jump_distance_tiles <= 0.0 {
        return Err(VerifyError::InvalidArgs(format!(
            "max_jump_distance_tiles must be finite and > 0, got {}",
            config.max_jump_distance_tiles
        )));
    }
    if config.player_height_tiles == 0 {
        return Err(VerifyError::InvalidArgs(
            "player_height_tiles must be >= 1".to_string(),
        ));
    }
    if config.allow_wall_jump {
        if !config.wall_jump_height_tiles.is_finite() || config.wall_jump_height_tiles <= 0.0 {
            return Err(VerifyError::InvalidArgs(format!(
                "wall_jump_height_tiles must be finite and > 0, got {}",
                config.wall_jump_height_tiles
            )));
        }
        if !config.wall_jump_distance_tiles.is_finite() || config.wall_jump_distance_tiles <= 0.0 {
            return Err(VerifyError::InvalidArgs(format!(
                "wall_jump_distance_tiles must be finite and > 0, got {}",
                config.wall_jump_distance_tiles
            )));
        }
    }
    let w = level.width as usize;
    let h = level.height as usize;
    if w == 0 || h == 0 || level.tiles.len() != w * h {
        return Err(VerifyError::InvalidArgs(
            "level dimensions do not match tile buffer".to_string(),
        ));
    }
    Ok(())
}
