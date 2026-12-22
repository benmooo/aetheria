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

// ============================================================================
// Platformer jump-arc connectivity solver (ADR-0010 §5)
// ============================================================================

fn default_true() -> bool {
    true
}

fn default_player_height_tiles() -> u32 {
    1
}

fn default_wall_jump_height_tiles() -> f32 {
    2.5
}

fn default_wall_jump_distance_tiles() -> f32 {
    3.0
}

fn default_max_expanded_states() -> usize {
    DEFAULT_MAX_EXPANDED_STATES
}

/// Directed bridge edge representing a moving platform linking two standable tiles.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
pub struct MovingPlatformLink {
    /// Start stand tile `(col, row)` in Y-down grid coordinates.
    pub from: (u32, u32),
    /// Destination stand tile `(col, row)` in Y-down grid coordinates.
    pub to: (u32, u32),
    /// When `true` (default for oscillating platforms), travel is permitted in both directions.
    #[serde(default = "default_true")]
    pub bidirectional: bool,
}

impl MovingPlatformLink {
    /// Creates a bidirectional moving-platform link between two stand tiles.
    #[must_use]
    pub const fn bidirectional(from: (u32, u32), to: (u32, u32)) -> Self {
        Self {
            from,
            to,
            bidirectional: true,
        }
    }

    /// Creates a one-way moving-platform link from `from` to `to`.
    #[must_use]
    pub const fn one_way(from: (u32, u32), to: (u32, u32)) -> Self {
        Self {
            from,
            to,
            bidirectional: false,
        }
    }
}

/// Configuration for the static platformer jump-arc solver [`solve_platformer_reachability`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerReachConfig {
    /// Maximum vertical jump apex in tiles (`> 0.0`, finite).
    pub max_jump_height_tiles: f32,
    /// Maximum flat-ground horizontal jump span in tiles (`> 0.0`, finite).
    pub max_jump_distance_tiles: f32,
    /// Maximum safe vertical fall distance in tiles (`None` allows falling any non-void distance).
    #[serde(default)]
    pub max_safe_drop_tiles: Option<u32>,
    /// Player vertical clearance in tiles required to occupy a stand or pass through air (default `1`).
    #[serde(default = "default_player_height_tiles")]
    pub player_height_tiles: u32,
    /// Allow dropping straight down through `one_way_platform` / `one_way:up` ledges.
    #[serde(default = "default_true")]
    pub allow_one_way_drop: bool,
    /// Allow wall-jump climb transitions bouncing off adjacent solid vertical walls.
    #[serde(default)]
    pub allow_wall_jump: bool,
    /// Maximum vertical climb height of a single wall-jump kick in tiles.
    #[serde(default = "default_wall_jump_height_tiles")]
    pub wall_jump_height_tiles: f32,
    /// Maximum horizontal reach of a single wall-jump kick in tiles.
    #[serde(default = "default_wall_jump_distance_tiles")]
    pub wall_jump_distance_tiles: f32,
    /// Explicit moving-platform bridge links connecting standable tiles.
    #[serde(default)]
    pub moving_platform_links: Vec<MovingPlatformLink>,
    /// Hard ceiling on expanded `(stand, key_mask, switch_mask)` BFS states.
    #[serde(default = "default_max_expanded_states")]
    pub max_expanded_states: usize,
    /// When `true`, all collectible shards/objectives must be reachable for `reachable == true`.
    #[serde(default = "default_true")]
    pub require_all_shards: bool,
}

impl Default for PlatformerReachConfig {
    fn default() -> Self {
        Self {
            max_jump_height_tiles: 3.0,
            max_jump_distance_tiles: 5.0,
            max_safe_drop_tiles: None,
            player_height_tiles: default_player_height_tiles(),
            allow_one_way_drop: true,
            allow_wall_jump: false,
            wall_jump_height_tiles: default_wall_jump_height_tiles(),
            wall_jump_distance_tiles: default_wall_jump_distance_tiles(),
            moving_platform_links: Vec::new(),
            max_expanded_states: DEFAULT_MAX_EXPANDED_STATES,
            require_all_shards: true,
        }
    }
}

impl PlatformerReachConfig {
    /// Builds a config from world-space jump envelope metrics (e.g. `PlatformerConfig::max_jump_height`
    /// and `PlatformerConfig::max_jump_distance`) divided by `tile_size`.
    pub fn from_world_envelope(
        max_jump_height_world: f32,
        max_jump_distance_world: f32,
        tile_size: u32,
    ) -> Result<Self, VerifyError> {
        if tile_size == 0 {
            return Err(VerifyError::InvalidArgs(
                "tile_size must be > 0".to_string(),
            ));
        }
        let s = tile_size as f32;
        if !max_jump_height_world.is_finite() || max_jump_height_world <= 0.0 {
            return Err(VerifyError::InvalidArgs(format!(
                "max_jump_height_world must be finite and > 0, got {max_jump_height_world}"
            )));
        }
        if !max_jump_distance_world.is_finite() || max_jump_distance_world <= 0.0 {
            return Err(VerifyError::InvalidArgs(format!(
                "max_jump_distance_world must be finite and > 0, got {max_jump_distance_world}"
            )));
        }
        Ok(Self {
            max_jump_height_tiles: max_jump_height_world / s,
            max_jump_distance_tiles: max_jump_distance_world / s,
            ..Self::default()
        })
    }
}

/// Kind of directed transition edge in the platformer stand graph.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PlatformerEdgeKind {
    /// Horizontal step between adjacent stand tiles at the same elevation.
    Walk,
    /// Gravity fall onto a lower stand tile from an adjacent ledge.
    Fall,
    /// Intentional drop-through straight down through a one-way ledge.
    DropThrough,
    /// Parabolic jump arc within the configured height/distance envelope.
    Jump,
    /// Wall-jump climb edge bouncing off an adjacent solid vertical wall.
    WallJump,
    /// Explicit moving-platform bridge connecting two stand tiles.
    MovingPlatform,
}

/// Result produced by [`solve_platformer_reachability`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerReachReport {
    /// `true` when the exit and all required shards/objectives are reachable with no softlocks.
    pub reachable: bool,
    /// Shortest stand tile path `[(col, row), ...]` from entry to exit (empty when unreachable).
    pub solution_path: Vec<(u32, u32)>,
    /// Edge kinds traversed along `solution_path` (`solution_path.len().saturating_sub(1)`).
    pub solution_edges: Vec<PlatformerEdgeKind>,
    /// Unreachable target labels (exit, shards, or objectives).
    pub unreached_targets: Vec<String>,
    /// Detected progression/softlock issues.
    pub softlocks: Vec<SoftlockIssue>,
    /// Total number of derived standable floor tiles.
    pub stand_count: usize,
    /// Total number of directed graph edges constructed.
    pub edge_count: usize,
    /// Number of BFS states expanded.
    pub expanded_states: usize,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum PlatformerTile<'a> {
    Solid,
    Void,
    OneWayUp,
    Hazard,
    Air,
    LockedDoor(&'a str),
    SwitchGate(&'a str),
}

fn classify_platformer_tile(tag: &str) -> PlatformerTile<'_> {
    if tag == "void" || tag == "pit" {
        return PlatformerTile::Void;
    }
    if tag == "one_way_platform"
        || tag == "platform_one_way"
        || tag == "one_way:up"
        || tag == "one_way:north"
        || tag == "one_way:n"
    {
        return PlatformerTile::OneWayUp;
    }
    if tag == "spike"
        || tag == "spike_hazard"
        || tag.starts_with("spike:")
        || tag.starts_with("hazard:")
    {
        return PlatformerTile::Hazard;
    }
    if let Some(key) = tag.strip_prefix("door_locked:") {
        return PlatformerTile::LockedDoor(key);
    }
    if let Some(sw) = tag
        .strip_prefix("gate_switch:")
        .or_else(|| tag.strip_prefix("door_switch:"))
    {
        return PlatformerTile::SwitchGate(sw);
    }
    if tag == "wall_solid" || tag.starts_with("wall") {
        return PlatformerTile::Solid;
    }
    PlatformerTile::Air
}

fn extract_shard_label(tag: &str, col: usize, row: usize) -> Option<String> {
    if tag == "shard" || tag == "spawn:shard" || tag == "collectible:shard" {
        return Some(format!("shard_{col}_{row}"));
    }
    if let Some(name) = tag.strip_prefix("shard:") {
        return Some(name.to_string());
    }
    if let Some(name) = tag.strip_prefix("spawn:shard_") {
        return Some(format!("shard_{name}"));
    }
    if let Some(name) = tag.strip_prefix("objective:") {
        return Some(name.to_string());
    }
    None
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct PlatformerEdge {
    from: usize,
    to: usize,
    kind: PlatformerEdgeKind,
    required_keys: u64,
    required_switches: u64,
    /// Indices into `shard_names` collected while traversing this edge mid-air.
    traversed_shards: Vec<usize>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct PlatformerState {
    stand: usize,
    keys: u64,
    switches: u64,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
struct StandInfo {
    col: usize,
    row: usize,
    on_one_way: bool,
    enter_key_bit: u64,
    enter_switch_bit: u64,
}

/// Validates a platformer level using a deterministic stand-tile graph with walking, falling,
/// one-way ledge drop-through/jump-up, parabolic jump arcs, optional wall-jump climbs, optional
/// moving-platform bridges, and key/switch/shard progression bitmasks (`ADR-0010` §5).
///
/// The existing top-down solver [`solve_level_reachability`] is completely unchanged.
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

    // Also include stand_map lookup helper.
    let stand_at = |x: isize, y: isize| -> Option<usize> {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            return None;
        }
        stand_map[y as usize * w + x as usize]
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
                PlatformerTile::LockedDoor(k) => req_k |= key_bits[k],
                PlatformerTile::SwitchGate(sw) => req_s |= switch_bits[sw],
                PlatformerTile::Air | PlatformerTile::OneWayUp => {}
            }
            if let Some(sh) = tile_shards[r as usize * w + col as usize] {
                shards.push(sh);
            }
            if let Some(dst) = stand_at(col, r) {
                let drop = r.saturating_sub(origin_row as isize) as u32;
                if let Some(max_drop) = config.max_safe_drop_tiles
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
    for (sid, s) in stands.iter().enumerate() {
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
            for dh in 0..config.player_height_tiles as isize {
                let cy = ny - dh;
                let t = tile_at(nx, cy);
                match t {
                    PlatformerTile::Solid | PlatformerTile::Void | PlatformerTile::Hazard => {
                        clear = false;
                        break;
                    }
                    PlatformerTile::LockedDoor(k) => step_k |= key_bits[k],
                    PlatformerTile::SwitchGate(sw) => step_s |= switch_bits[sw],
                    PlatformerTile::Air | PlatformerTile::OneWayUp => {}
                }
                if cy >= 0
                    && let Some(sh) = tile_shards[cy as usize * w + nx as usize]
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
        if config.allow_one_way_drop
            && s.on_one_way
            && let Some((dst, fk, fs, fshards)) =
                trace_fall(s.col as isize, s.row as isize + 2, s.row)
        {
            add_edge(sid, dst, PlatformerEdgeKind::DropThrough, fk, fs, &fshards);
        }
    }

    // Parabolic Jump edges within (max_jump_height_tiles, max_jump_distance_tiles).
    let cap_h = config.max_jump_height_tiles;
    let cap_d = config.max_jump_distance_tiles;
    let max_rise_rows = cap_h.ceil() as isize;
    for (from_id, s0) in stands.iter().enumerate() {
        for (to_id, s1) in stands.iter().enumerate() {
            if from_id == to_id {
                continue;
            }
            let dx_i = s1.col as isize - s0.col as isize;
            let dy_i = s1.row as isize - s0.row as isize;
            if -dy_i > max_rise_rows {
                continue;
            }
            if let Some(max_drop) = config.max_safe_drop_tiles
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
                    config.player_height_tiles,
                    w,
                    h,
                    &level.tiles,
                    &key_bits,
                    &switch_bits,
                    &tile_shards,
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
    let mut unreached_targets = Vec::new();
    let mut softlocks = Vec::new();

    if reached_exit_state.is_none() {
        unreached_targets.push(level.exit.clone());
        softlocks.push(SoftlockIssue {
            region_id: start_stand,
            kind: "unreachable_exit".to_string(),
            detail: format!("exit `{}` is not reachable from entry", level.exit),
        });
    }

    for (sid, label) in shard_names.iter().enumerate() {
        if !reached_shards.contains(&sid) {
            unreached_targets.push(label.clone());
            if config.require_all_shards {
                softlocks.push(SoftlockIssue {
                    region_id: usize::MAX,
                    kind: "unreachable_target".to_string(),
                    detail: format!("shard/objective `{label}` is unreachable"),
                });
            }
        }
    }

    // Detect self-locking keys: key is never collected normally, yet becomes reachable
    // when starting with that very key bit granted (i.e. locked behind its own door).
    for (key_id, &bit) in &key_bits {
        if (collected_keys_union & bit) != 0 {
            continue;
        }
        if let Some(stands_with_key) = key_stands.get(key_id)
            && !stands_with_key.is_empty()
            && can_reach_any_stand_with_key(
                PlatformerState {
                    stand: start_state.stand,
                    keys: start_state.keys | bit,
                    switches: start_state.switches,
                },
                &adj,
                &stand_keys,
                &stand_switches,
                stands_with_key,
            )
        {
            softlocks.push(SoftlockIssue {
                region_id: *stands_with_key.first().unwrap_or(&usize::MAX),
                kind: "self_locking_key".to_string(),
                detail: format!("key `{key_id}` is locked behind its own door"),
            });
        }
    }

    // Detect one-way drop/fall dead-end softlocks.
    let mut reported_dead_end_stands: BTreeSet<usize> = BTreeSet::new();
    for state in &entered_via_drop {
        if exit_stands.contains(&state.stand) {
            continue;
        }
        if !can_platformer_reach_exit(*state, &adj, &stand_keys, &stand_switches, &exit_stands)
            && reported_dead_end_stands.insert(state.stand)
        {
            softlocks.push(SoftlockIssue {
                region_id: state.stand,
                kind: "dead_end_softlock".to_string(),
                detail: format!(
                    "one-way drop/fall lands at ({}, {}) with no path back to exit",
                    stands[state.stand].col, stands[state.stand].row
                ),
            });
        }
    }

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

/// Computes the feasible normalized flight-time interval `[u_lo, u_hi]` for a ballistic jump
/// from `(0, 0)` to `(dx, dy)` (Y-down) under max apex height `h_max` and max flat span `d_max`.
fn compute_jump_time_window(dx: f32, dy: f32, h_max: f32, d_max: f32) -> Option<(f32, f32)> {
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
fn sample_parabolic_arc(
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
fn add_wall_jump_edges(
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

fn can_platformer_reach_exit(
    start: PlatformerState,
    adj: &[Vec<&PlatformerEdge>],
    stand_keys: &[u64],
    stand_switches: &[u64],
    exit_stands: &BTreeSet<usize>,
) -> bool {
    can_reach_any_stand_with_key(start, adj, stand_keys, stand_switches, exit_stands)
}

fn can_reach_any_stand_with_key(
    start: PlatformerState,
    adj: &[Vec<&PlatformerEdge>],
    stand_keys: &[u64],
    stand_switches: &[u64],
    targets: &BTreeSet<usize>,
) -> bool {
    let mut seen: BTreeSet<PlatformerState> = BTreeSet::new();
    let mut q: VecDeque<PlatformerState> = VecDeque::new();
    seen.insert(start);
    q.push_back(start);

    while let Some(s) = q.pop_front() {
        if targets.contains(&s.stand) {
            return true;
        }
        for edge in &adj[s.stand] {
            if (s.keys & edge.required_keys) != edge.required_keys {
                continue;
            }
            if (s.switches & edge.required_switches) != edge.required_switches {
                continue;
            }
            let next = PlatformerState {
                stand: edge.to,
                keys: s.keys | stand_keys[edge.to],
                switches: s.switches | stand_switches[edge.to],
            };
            if seen.insert(next) {
                q.push_back(next);
            }
        }
    }
    false
}
