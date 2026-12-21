//! Static region-compressed BFS level reachability and key-lock solver (`ADR-0006` §3).

use crate::error::VerifyError;
use aetheria_spec::CompiledLevel;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Default hard ceiling on expanded `(region, key_mask, switch_mask)` BFS states.
pub const DEFAULT_MAX_EXPANDED_STATES: usize = 50_000;

/// Maximum distinct keys or switches supported by the 64-bit Horizon 1 bitmask.
pub const MAX_BITMASK_ITEMS: usize = 64;

/// Corridor width violation detected by Minkowski clearance checking.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClearanceIssue {
    /// Tile X coordinate of the narrow bottleneck.
    pub x: u32,
    /// Tile Y coordinate of the narrow bottleneck.
    pub y: u32,
    /// Measured corridor width in world units.
    pub measured_width: f32,
    /// Required minimum clearance width (`player_diameter * player_clearance_margin`).
    pub required_width: f32,
    /// Human-readable explanation.
    pub detail: String,
}

/// Structural reachability or progression softlock issue.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SoftlockIssue {
    /// Affected abstract region ID (`usize::MAX` if no region found).
    pub region_id: usize,
    /// Canonical issue kind (`"unreachable_exit"`, `"unreachable_target"`, `"self_locking_key"`, `"dead_end_softlock"`).
    pub kind: String,
    /// Human-readable explanation.
    pub detail: String,
}

/// Result produced by [`solve_level_reachability`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReachabilityReport {
    /// `true` when the exit and all mandatory objectives are reachable with no softlocks.
    pub reachable: bool,
    /// Shortest region ID path from entry to exit (empty when unreachable).
    pub solution_path: Vec<usize>,
    /// Unreachable target labels (e.g., exit or objective IDs).
    pub unreached_targets: Vec<String>,
    /// Detected progression/softlock issues.
    pub softlocks: Vec<SoftlockIssue>,
    /// Detected corridor clearance violations.
    pub clearance_issues: Vec<ClearanceIssue>,
    /// Number of BFS states expanded.
    pub expanded_states: usize,
    /// Total number of compressed walkable regions.
    pub region_count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct RegionEdge {
    from: usize,
    to: usize,
    required_key_bit: Option<u64>,
    required_switch_bit: Option<u64>,
    one_way: bool,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct SearchState {
    region: usize,
    keys: u64,
    switches: u64,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum TileKind<'a> {
    Wall,
    Walkable,
    LockedDoor(&'a str),
    OneWay(&'static str),
}

fn classify_tile(tag: &str) -> TileKind<'_> {
    if tag == "wall_solid" || tag.starts_with("wall") || tag == "void" || tag == "pit" {
        return TileKind::Wall;
    }
    if let Some(key) = tag.strip_prefix("door_locked:") {
        return TileKind::LockedDoor(key);
    }
    if let Some(dir) = tag.strip_prefix("one_way:") {
        return match dir {
            "north" | "n" => TileKind::OneWay("north"),
            "south" | "s" => TileKind::OneWay("south"),
            "east" | "e" => TileKind::OneWay("east"),
            "west" | "w" => TileKind::OneWay("west"),
            _ => TileKind::Wall,
        };
    }
    TileKind::Walkable
}

fn extract_key_id(tag: &str) -> Option<&str> {
    if let Some(k) = tag.strip_prefix("spawn:key_") {
        return Some(tag.strip_prefix("spawn:").unwrap_or(k));
    }
    if let Some(k) = tag.strip_prefix("key:") {
        return Some(k);
    }
    None
}

fn extract_switch_id(tag: &str) -> Option<&str> {
    tag.strip_prefix("switch:")
}

fn is_exit_tile(tag: &str, level: &CompiledLevel) -> bool {
    tag == "door_exit"
        || tag == level.exit
        || tag
            .strip_prefix("door:")
            .is_some_and(|name| name == level.exit)
}

/// Validates corridor clearance, region reachability, key-lock solvability, self-locking keys,
/// and one-way dead-end softlocks using the default state limit (`50_000`).
pub fn solve_level_reachability(
    level: &CompiledLevel,
    player_diameter: f32,
) -> Result<ReachabilityReport, VerifyError> {
    solve_level_reachability_with_limit(level, player_diameter, DEFAULT_MAX_EXPANDED_STATES)
}

/// Same as [`solve_level_reachability`] with an explicit `max_expanded_states` ceiling.
pub fn solve_level_reachability_with_limit(
    level: &CompiledLevel,
    player_diameter: f32,
    max_expanded_states: usize,
) -> Result<ReachabilityReport, VerifyError> {
    if !player_diameter.is_finite() || player_diameter <= 0.0 {
        return Err(VerifyError::InvalidArgs(format!(
            "player_diameter must be finite and > 0, got {player_diameter}"
        )));
    }
    let w = level.width as usize;
    let h = level.height as usize;
    if w == 0 || h == 0 || level.tiles.len() != w * h {
        return Err(VerifyError::InvalidArgs(
            "level dimensions do not match tile buffer".to_string(),
        ));
    }

    // 1. Check Minkowski corridor clearance.
    let clearance_issues = check_corridor_clearance(level, player_diameter);

    // 2. Flood-fill contiguous walkable tiles into compressed RegionIds.
    let mut region_map: Vec<Option<usize>> = vec![None; w * h];
    let mut region_count = 0usize;
    let dirs: [(isize, isize); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

    for row in 0..h {
        for col in 0..w {
            let idx = row * w + col;
            if region_map[idx].is_some() {
                continue;
            }
            if !matches!(classify_tile(&level.tiles[idx]), TileKind::Walkable) {
                continue;
            }
            let rid = region_count;
            region_count += 1;
            let mut q = VecDeque::new();
            region_map[idx] = Some(rid);
            q.push_back((col, row));
            while let Some((cx, cy)) = q.pop_front() {
                for (dx, dy) in dirs {
                    let nx = cx as isize + dx;
                    let ny = cy as isize + dy;
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let nidx = ny as usize * w + nx as usize;
                    if region_map[nidx].is_none()
                        && matches!(classify_tile(&level.tiles[nidx]), TileKind::Walkable)
                    {
                        region_map[nidx] = Some(rid);
                        q.push_back((nx as usize, ny as usize));
                    }
                }
            }
        }
    }

    // 3. Index keys, switches, entry, exit, objectives per region.
    let mut key_bits: BTreeMap<String, u64> = BTreeMap::new();
    let mut switch_bits: BTreeMap<String, u64> = BTreeMap::new();
    let mut region_keys: Vec<u64> = vec![0; region_count];
    let mut region_switches: Vec<u64> = vec![0; region_count];
    let mut key_regions: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut exit_regions: BTreeSet<usize> = BTreeSet::new();
    let mut objective_regions: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();

    // Register all keys referenced in locked doors first so bit allocation is deterministic.
    for tag in &level.tiles {
        if let TileKind::LockedDoor(key_id) = classify_tile(tag) {
            alloc_bit(&mut key_bits, key_id, "key")?;
        }
        if let Some(key_id) = extract_key_id(tag) {
            alloc_bit(&mut key_bits, key_id, "key")?;
        }
        if let Some(sw_id) = extract_switch_id(tag) {
            alloc_bit(&mut switch_bits, sw_id, "switch")?;
        }
    }

    for row in 0..h {
        for col in 0..w {
            let idx = row * w + col;
            let Some(rid) = region_map[idx] else {
                continue;
            };
            let tag = &level.tiles[idx];
            if let Some(key_id) = extract_key_id(tag) {
                let bit = key_bits[key_id];
                region_keys[rid] |= bit;
                key_regions
                    .entry(key_id.to_string())
                    .or_default()
                    .insert(rid);
            }
            if let Some(sw_id) = extract_switch_id(tag) {
                let bit = switch_bits[sw_id];
                region_switches[rid] |= bit;
            }
            if is_exit_tile(tag, level) {
                exit_regions.insert(rid);
            }
            if let Some(obj) = tag.strip_prefix("objective:") {
                objective_regions
                    .entry(obj.to_string())
                    .or_default()
                    .insert(rid);
            }
        }
    }

    let entry_region = level.entry_positions.first().and_then(|&(ex, ey)| {
        if (ex as usize) < w && (ey as usize) < h {
            region_map[ey as usize * w + ex as usize]
        } else {
            None
        }
    });

    let Some(start_region) = entry_region else {
        return Ok(ReachabilityReport {
            reachable: false,
            solution_path: Vec::new(),
            unreached_targets: vec![level.exit.clone()],
            softlocks: vec![SoftlockIssue {
                region_id: usize::MAX,
                kind: "unreachable_exit".to_string(),
                detail: "entry spawn marker is not inside a walkable region".to_string(),
            }],
            clearance_issues,
            expanded_states: 0,
            region_count,
        });
    };

    // 4. Build typed region transition edges across locked doors and one-way gates.
    let mut edge_set: BTreeSet<RegionEdge> = BTreeSet::new();
    let mut push_edge = |edge: RegionEdge| {
        if edge.from != edge.to {
            edge_set.insert(edge);
        }
    };

    for row in 0..h {
        for col in 0..w {
            let idx = row * w + col;
            match classify_tile(&level.tiles[idx]) {
                TileKind::LockedDoor(key_id) => {
                    let bit = key_bits[key_id];
                    let mut neighbors = BTreeSet::new();
                    for (dx, dy) in dirs {
                        let nx = col as isize + dx;
                        let ny = row as isize + dy;
                        if nx >= 0
                            && ny >= 0
                            && nx < w as isize
                            && ny < h as isize
                            && let Some(r) = region_map[ny as usize * w + nx as usize]
                        {
                            neighbors.insert(r);
                        }
                    }
                    let list: Vec<usize> = neighbors.into_iter().collect();
                    for &a in &list {
                        for &b in &list {
                            if a != b {
                                push_edge(RegionEdge {
                                    from: a,
                                    to: b,
                                    required_key_bit: Some(bit),
                                    required_switch_bit: None,
                                    one_way: false,
                                });
                            }
                        }
                    }
                }
                TileKind::OneWay(dir) => {
                    let ((sx, sy), (tx, ty)) = match dir {
                        "east" => ((-1_isize, 0_isize), (1_isize, 0_isize)),
                        "west" => ((1, 0), (-1, 0)),
                        "south" => ((0, -1), (0, 1)),
                        "north" => ((0, 1), (0, -1)),
                        _ => continue,
                    };
                    let src =
                        sample_region(&region_map, w, h, col as isize + sx, row as isize + sy);
                    let dst =
                        sample_region(&region_map, w, h, col as isize + tx, row as isize + ty);
                    if let (Some(from), Some(to)) = (src, dst) {
                        push_edge(RegionEdge {
                            from,
                            to,
                            required_key_bit: None,
                            required_switch_bit: None,
                            one_way: true,
                        });
                    }
                }
                TileKind::Wall | TileKind::Walkable => {}
            }
        }
    }

    let edges: Vec<RegionEdge> = edge_set.into_iter().collect();
    let mut adj: Vec<Vec<&RegionEdge>> = vec![Vec::new(); region_count];
    for e in &edges {
        adj[e.from].push(e);
    }

    // 5. State-space BFS over (region_id, key_bitmask, switch_bitmask).
    let start_state = SearchState {
        region: start_region,
        keys: region_keys[start_region],
        switches: region_switches[start_region],
    };

    let mut visited: BTreeSet<SearchState> = BTreeSet::new();
    let mut parent: BTreeMap<SearchState, SearchState> = BTreeMap::new();
    let mut queue: VecDeque<SearchState> = VecDeque::new();
    let mut entered_via_one_way: BTreeSet<SearchState> = BTreeSet::new();

    visited.insert(start_state);
    queue.push_back(start_state);

    let mut expanded_states = 0usize;
    let mut reached_exit_state: Option<SearchState> = None;
    let mut reachable_regions: BTreeSet<usize> = BTreeSet::new();
    let mut collected_keys_union: u64 = start_state.keys;

    while let Some(state) = queue.pop_front() {
        expanded_states += 1;
        if expanded_states > max_expanded_states {
            return Err(VerifyError::SolverLimit(format!(
                "exceeded max_expanded_states ({max_expanded_states})"
            )));
        }
        reachable_regions.insert(state.region);
        collected_keys_union |= state.keys;

        if reached_exit_state.is_none() && exit_regions.contains(&state.region) {
            reached_exit_state = Some(state);
        }

        for edge in &adj[state.region] {
            if let Some(req_k) = edge.required_key_bit
                && (state.keys & req_k) != req_k
            {
                continue;
            }
            if let Some(req_s) = edge.required_switch_bit
                && (state.switches & req_s) != req_s
            {
                continue;
            }
            let next = SearchState {
                region: edge.to,
                keys: state.keys | region_keys[edge.to],
                switches: state.switches | region_switches[edge.to],
            };
            if visited.insert(next) {
                parent.insert(next, state);
                if edge.one_way {
                    entered_via_one_way.insert(next);
                }
                queue.push_back(next);
            }
        }
    }

    let solution_path = if let Some(goal) = reached_exit_state {
        let mut rev = vec![goal.region];
        let mut cur = goal;
        while let Some(&prev) = parent.get(&cur) {
            rev.push(prev.region);
            cur = prev;
        }
        rev.reverse();
        rev
    } else {
        Vec::new()
    };

    // 6. Report unreachable targets, self-locking keys, and one-way dead ends.
    let mut unreached_targets = Vec::new();
    let mut softlocks = Vec::new();

    if reached_exit_state.is_none() {
        unreached_targets.push(level.exit.clone());
        softlocks.push(SoftlockIssue {
            region_id: start_region,
            kind: "unreachable_exit".to_string(),
            detail: format!("exit `{}` is not reachable from entry", level.exit),
        });
    }

    for (obj_name, regions) in &objective_regions {
        if regions.is_disjoint(&reachable_regions) {
            unreached_targets.push(obj_name.clone());
            softlocks.push(SoftlockIssue {
                region_id: regions.first().copied().unwrap_or(usize::MAX),
                kind: "unreachable_target".to_string(),
                detail: format!("objective `{obj_name}` is unreachable"),
            });
        }
    }

    // Detect self-locking keys: key exists only in regions unreachable without that very key.
    for (key_id, &bit) in &key_bits {
        if (collected_keys_union & bit) != 0 {
            continue;
        }
        if let Some(regions) = key_regions.get(key_id) {
            let locked_by_self = !regions.is_empty()
                && regions.iter().all(|&r| {
                    edges
                        .iter()
                        .any(|e| e.to == r && e.required_key_bit == Some(bit))
                });
            if locked_by_self {
                softlocks.push(SoftlockIssue {
                    region_id: *regions.first().unwrap_or(&usize::MAX),
                    kind: "self_locking_key".to_string(),
                    detail: format!("key `{key_id}` is locked behind its own door"),
                });
            }
        }
    }

    // Detect one-way dead-end softlocks.
    let mut reported_dead_end_regions: BTreeSet<usize> = BTreeSet::new();
    for state in &entered_via_one_way {
        if exit_regions.contains(&state.region) {
            continue;
        }
        if !can_reach_exit_from(*state, &adj, &region_keys, &region_switches, &exit_regions)
            && reported_dead_end_regions.insert(state.region)
        {
            softlocks.push(SoftlockIssue {
                region_id: state.region,
                kind: "dead_end_softlock".to_string(),
                detail: format!(
                    "one-way transition enters region {} with no path to exit",
                    state.region
                ),
            });
        }
    }

    let reachable = unreached_targets.is_empty() && softlocks.is_empty();

    Ok(ReachabilityReport {
        reachable,
        solution_path,
        unreached_targets,
        softlocks,
        clearance_issues,
        expanded_states,
        region_count,
    })
}

fn can_reach_exit_from(
    start: SearchState,
    adj: &[Vec<&RegionEdge>],
    region_keys: &[u64],
    region_switches: &[u64],
    exit_regions: &BTreeSet<usize>,
) -> bool {
    let mut seen: BTreeSet<SearchState> = BTreeSet::new();
    let mut q: VecDeque<SearchState> = VecDeque::new();
    seen.insert(start);
    q.push_back(start);

    while let Some(s) = q.pop_front() {
        if exit_regions.contains(&s.region) {
            return true;
        }
        for edge in &adj[s.region] {
            if let Some(req_k) = edge.required_key_bit
                && (s.keys & req_k) != req_k
            {
                continue;
            }
            if let Some(req_s) = edge.required_switch_bit
                && (s.switches & req_s) != req_s
            {
                continue;
            }
            let next = SearchState {
                region: edge.to,
                keys: s.keys | region_keys[edge.to],
                switches: s.switches | region_switches[edge.to],
            };
            if seen.insert(next) {
                q.push_back(next);
            }
        }
    }
    false
}

fn alloc_bit(
    map: &mut BTreeMap<String, u64>,
    name: &str,
    kind: &'static str,
) -> Result<u64, VerifyError> {
    if let Some(&bit) = map.get(name) {
        return Ok(bit);
    }
    let idx = map.len();
    if idx >= MAX_BITMASK_ITEMS {
        return Err(VerifyError::SolverLimit(format!(
            "exceeded max {MAX_BITMASK_ITEMS} distinct {kind}s"
        )));
    }
    let bit = 1_u64 << idx;
    map.insert(name.to_string(), bit);
    Ok(bit)
}

fn sample_region(map: &[Option<usize>], w: usize, h: usize, x: isize, y: isize) -> Option<usize> {
    if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
        return None;
    }
    map[y as usize * w + x as usize]
}

fn check_corridor_clearance(level: &CompiledLevel, player_diameter: f32) -> Vec<ClearanceIssue> {
    let w = level.width as usize;
    let h = level.height as usize;
    let tile_px = level.tile_size as f32;
    let required_width = player_diameter * level.player_clearance_margin;
    let mut issues = Vec::new();

    let is_solid = |x: isize, y: isize| -> bool {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            return true;
        }
        matches!(
            classify_tile(&level.tiles[y as usize * w + x as usize]),
            TileKind::Wall
        )
    };

    for row in 0..h {
        for col in 0..w {
            if is_solid(col as isize, row as isize) {
                continue;
            }
            // Check horizontal corridor bottleneck (walls directly above and below).
            let mut v_span = 1usize;
            let mut ry = row as isize - 1;
            while !is_solid(col as isize, ry) {
                v_span += 1;
                ry -= 1;
            }
            let mut ry2 = row as isize + 1;
            while !is_solid(col as isize, ry2) {
                v_span += 1;
                ry2 += 1;
            }
            let bounded_v = is_solid(col as isize, row as isize - 1)
                && is_solid(col as isize, row as isize + 1);

            // Check vertical corridor bottleneck (walls directly left and right).
            let mut h_span = 1usize;
            let mut rx = col as isize - 1;
            while !is_solid(rx, row as isize) {
                h_span += 1;
                rx -= 1;
            }
            let mut rx2 = col as isize + 1;
            while !is_solid(rx2, row as isize) {
                h_span += 1;
                rx2 += 1;
            }
            let bounded_h = is_solid(col as isize - 1, row as isize)
                && is_solid(col as isize + 1, row as isize);

            let mut narrowest: Option<f32> = None;
            if bounded_v {
                let width = v_span as f32 * tile_px;
                if width < required_width {
                    narrowest = Some(width);
                }
            }
            if bounded_h {
                let width = h_span as f32 * tile_px;
                if width < required_width {
                    narrowest = Some(narrowest.map_or(width, |m| m.min(width)));
                }
            }

            if let Some(measured_width) = narrowest {
                issues.push(ClearanceIssue {
                    x: col as u32,
                    y: row as u32,
                    measured_width,
                    required_width,
                    detail: format!(
                        "corridor at ({col}, {row}) width {measured_width:.2} < required {required_width:.2}"
                    ),
                });
            }
        }
    }

    issues
}
