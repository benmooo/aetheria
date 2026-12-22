//! Deterministic spatial AI utilities: 4-connected grid BFS/A* pathfinding,
//! exact Bresenham line-of-sight checks, and patrol/chase/telegraph/attack FSM helpers.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};

use aetheria_math::{Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, ensure_non_negative, ensure_positive};

/// Default limits for spatial AI queries.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpatialAiConfig {
    /// Maximum node expansions per BFS/A* call (prevents runaway path queries).
    pub max_search_nodes: usize,
    /// Default cell size (world units) for converting world positions to grid coordinates.
    pub cell_size: f32,
}

impl Default for SpatialAiConfig {
    fn default() -> Self {
        Self {
            max_search_nodes: 2_048,
            cell_size: 16.0,
        }
    }
}

impl SpatialAiConfig {
    /// Validates spatial AI parameters.
    pub fn validate(&self) -> Result<(), GameplayError> {
        if self.max_search_nodes == 0 {
            return Err(GameplayError::InvalidConfig {
                field: "spatial_ai.max_search_nodes".to_string(),
                reason: "must be > 0".to_string(),
            });
        }
        ensure_positive(self.cell_size, "spatial_ai.cell_size")?;
        Ok(())
    }
}

/// Integer grid cell coordinate (`y` increases downward in Aetheria).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct GridCoord {
    /// Column index (`+X`).
    pub x: i32,
    /// Row index (`+Y`).
    pub y: i32,
}

impl GridCoord {
    /// Constructs a grid coordinate.
    #[inline]
    #[must_use]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// Manhattan distance between two cells.
    #[inline]
    #[must_use]
    pub const fn manhattan(self, other: Self) -> u32 {
        self.x.abs_diff(other.x) + self.y.abs_diff(other.y)
    }
}

/// Compact row-major 2D walkability grid (`true` = blocked/solid).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NavGrid {
    /// Width in cells.
    pub width: u32,
    /// Height in cells.
    pub height: u32,
    /// Cell edge length in world units.
    pub cell_size_milli: u32,
    /// Blocked cell flags (`len == width * height`).
    pub blocked: Vec<bool>,
}

impl NavGrid {
    /// Creates an open (all walkable) navigation grid.
    #[must_use]
    pub fn new(width: u32, height: u32, cell_size: f32) -> Self {
        let len = (width as usize).saturating_mul(height as usize);
        let cell_size_milli = (cell_size.max(0.001) * 1000.0) as u32;
        Self {
            width,
            height,
            cell_size_milli,
            blocked: vec![false; len],
        }
    }

    /// Returns `true` when `c` lies inside the grid bounds.
    #[inline]
    #[must_use]
    pub fn in_bounds(&self, c: GridCoord) -> bool {
        c.x >= 0 && c.y >= 0 && (c.x as u32) < self.width && (c.y as u32) < self.height
    }

    /// Marks cell `c` as blocked (`true`) or walkable (`false`).
    pub fn set_blocked(&mut self, c: GridCoord, is_blocked: bool) {
        if let Some(idx) = self.index_of(c) {
            self.blocked[idx] = is_blocked;
        }
    }

    /// Returns `true` when `c` is in bounds and walkable.
    #[must_use]
    pub fn is_walkable(&self, c: GridCoord) -> bool {
        self.index_of(c).is_some_and(|idx| !self.blocked[idx])
    }

    /// Converts a world position into a grid coordinate.
    #[must_use]
    pub fn world_to_grid(&self, pos: Vec2) -> GridCoord {
        let cs = (self.cell_size_milli as f32) / 1000.0;
        GridCoord::new(
            libm::floorf(pos.x / cs) as i32,
            libm::floorf(pos.y / cs) as i32,
        )
    }

    /// Converts a grid coordinate into its world-space cell center.
    #[must_use]
    pub fn grid_to_world_center(&self, c: GridCoord) -> Vec2 {
        let cs = (self.cell_size_milli as f32) / 1000.0;
        Vec2::new((c.x as f32 + 0.5) * cs, (c.y as f32 + 0.5) * cs).canonicalized()
    }

    fn index_of(&self, c: GridCoord) -> Option<usize> {
        if !self.in_bounds(c) {
            return None;
        }
        Some((c.y as usize) * (self.width as usize) + (c.x as usize))
    }
}

const CARDINAL_DIRS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

/// Deterministic 4-connected Breadth-First Search shortest path from `start` to `goal`.
///
/// Returns `Some(path)` inclusive of `start` and `goal`, or `None` if unreachable or exceeded `max_nodes`.
#[must_use]
pub fn bfs_path(
    grid: &NavGrid,
    start: GridCoord,
    goal: GridCoord,
    max_nodes: usize,
) -> Option<Vec<GridCoord>> {
    if !grid.is_walkable(start) || !grid.is_walkable(goal) {
        return None;
    }
    if start == goal {
        return Some(vec![start]);
    }
    let mut queue = VecDeque::new();
    let mut came_from: BTreeMap<GridCoord, GridCoord> = BTreeMap::new();
    queue.push_back(start);
    came_from.insert(start, start);

    let mut expanded = 0usize;
    while let Some(cur) = queue.pop_front() {
        expanded += 1;
        if expanded > max_nodes {
            return None;
        }
        for (dx, dy) in CARDINAL_DIRS {
            let next = GridCoord::new(cur.x + dx, cur.y + dy);
            if !grid.is_walkable(next) || came_from.contains_key(&next) {
                continue;
            }
            came_from.insert(next, cur);
            if next == goal {
                return Some(reconstruct_path(start, goal, &came_from));
            }
            queue.push_back(next);
        }
    }
    None
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct AstarNode {
    f: u32,
    g: u32,
    coord: GridCoord,
}

impl Ord for AstarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap order with strict deterministic tie-breaking by (g, y, x).
        other
            .f
            .cmp(&self.f)
            .then_with(|| other.g.cmp(&self.g))
            .then_with(|| other.coord.y.cmp(&self.coord.y))
            .then_with(|| other.coord.x.cmp(&self.coord.x))
    }
}

impl PartialOrd for AstarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Deterministic 4-connected A* shortest path using Manhattan heuristic and canonical tie-breaking.
#[must_use]
pub fn astar_path(
    grid: &NavGrid,
    start: GridCoord,
    goal: GridCoord,
    max_nodes: usize,
) -> Option<Vec<GridCoord>> {
    if !grid.is_walkable(start) || !grid.is_walkable(goal) {
        return None;
    }
    if start == goal {
        return Some(vec![start]);
    }

    let mut open = BinaryHeap::new();
    let mut g_score: BTreeMap<GridCoord, u32> = BTreeMap::new();
    let mut came_from: BTreeMap<GridCoord, GridCoord> = BTreeMap::new();

    g_score.insert(start, 0);
    open.push(AstarNode {
        f: start.manhattan(goal),
        g: 0,
        coord: start,
    });

    let mut expanded = 0usize;
    while let Some(node) = open.pop() {
        let best_g = g_score.get(&node.coord).copied().unwrap_or(u32::MAX);
        if node.g > best_g {
            continue;
        }
        if node.coord == goal {
            return Some(reconstruct_path(start, goal, &came_from));
        }
        expanded += 1;
        if expanded > max_nodes {
            return None;
        }
        for (dx, dy) in CARDINAL_DIRS {
            let next = GridCoord::new(node.coord.x + dx, node.coord.y + dy);
            if !grid.is_walkable(next) {
                continue;
            }
            let tentative_g = node.g.saturating_add(1);
            if tentative_g < g_score.get(&next).copied().unwrap_or(u32::MAX) {
                g_score.insert(next, tentative_g);
                came_from.insert(next, node.coord);
                open.push(AstarNode {
                    f: tentative_g.saturating_add(next.manhattan(goal)),
                    g: tentative_g,
                    coord: next,
                });
            }
        }
    }
    None
}

fn reconstruct_path(
    start: GridCoord,
    goal: GridCoord,
    came_from: &BTreeMap<GridCoord, GridCoord>,
) -> Vec<GridCoord> {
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

/// Deterministic integer Bresenham line-of-sight test between two grid cells.
///
/// Returns `true` if every intermediate cell (and both endpoints) is walkable.
#[must_use]
pub fn has_line_of_sight(grid: &NavGrid, from: GridCoord, to: GridCoord) -> bool {
    if !grid.is_walkable(from) || !grid.is_walkable(to) {
        return false;
    }
    let mut x0 = from.x;
    let mut y0 = from.y;
    let x1 = to.x;
    let y1 = to.y;

    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;

    loop {
        if !grid.is_walkable(GridCoord::new(x0, y0)) {
            return false;
        }
        if x0 == x1 && y0 == y1 {
            return true;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

/// Generic enemy AI FSM states.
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
pub enum AiFsmState {
    /// Waiting / scanning for target.
    #[default]
    Idle,
    /// Walking between waypoints or patrolling.
    Patrol,
    /// Pursuing an acquired target.
    Chase,
    /// Attack wind-up warning window.
    Telegraph,
    /// Executing active attack on this tick.
    Attack,
    /// Post-attack recovery cooldown.
    Recover,
    /// Staggered by hit reaction.
    Stagger,
    /// Defeated.
    Dead,
}

/// Tuning parameters for the generic patrol / chase / telegraph FSM.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AiFsmConfig {
    /// Detection radius to begin chasing target.
    pub aggro_radius: f32,
    /// Hysteresis multiplier before losing aggro (`>= 1.0`).
    pub disengage_mult: f32,
    /// Distance at which chasing transitions into attack telegraphing.
    pub attack_range: f32,
    /// Normal patrol speed (units / sec).
    pub patrol_speed: f32,
    /// Chase speed (units / sec).
    pub chase_speed: f32,
    /// Duration of `Idle` before starting `Patrol`.
    pub idle_ticks: u32,
    /// Duration of `Patrol` before resting in `Idle`.
    pub patrol_ticks: u32,
    /// Wind-up warning duration before attack triggers.
    pub telegraph_ticks: u32,
    /// Recovery duration after an attack.
    pub recover_ticks: u32,
    /// Stagger duration when interrupted.
    pub stagger_ticks: u32,
}

impl Default for AiFsmConfig {
    fn default() -> Self {
        Self {
            aggro_radius: 112.0,
            disengage_mult: 1.35,
            attack_range: 40.0,
            patrol_speed: 28.0,
            chase_speed: 62.0,
            idle_ticks: 45,
            patrol_ticks: 60,
            telegraph_ticks: 18,
            recover_ticks: 30,
            stagger_ticks: 8,
        }
    }
}

impl AiFsmConfig {
    /// Validates AI FSM tuning values.
    pub fn validate(&self) -> Result<(), GameplayError> {
        ensure_positive(self.aggro_radius, "ai_fsm.aggro_radius")?;
        ensure_positive(self.disengage_mult, "ai_fsm.disengage_mult")?;
        ensure_non_negative(self.attack_range, "ai_fsm.attack_range")?;
        ensure_non_negative(self.patrol_speed, "ai_fsm.patrol_speed")?;
        ensure_non_negative(self.chase_speed, "ai_fsm.chase_speed")?;
        Ok(())
    }
}

/// Persistent FSM state data (`postcard`-compatible).
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AiFsmStateData {
    /// Current state.
    pub state: AiFsmState,
    /// Ticks elapsed in the current state.
    pub state_ticks: u32,
    /// Current patrol heading direction.
    pub patrol_dir: Vec2,
}

/// Result of advancing [`step_ai_fsm`] by one tick.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AiFsmOutput {
    /// Desired linear steering velocity (canonicalized).
    pub desired_velocity: Vec2,
    /// `true` on the tick an attack executes.
    pub trigger_attack: bool,
    /// `true` when the FSM transitioned to a new state this tick.
    pub state_changed: bool,
}

/// Pure deterministic transition + steering step for patrol/chase/telegraph/attack AI.
#[must_use]
pub fn step_ai_fsm(
    cfg: &AiFsmConfig,
    data: &mut AiFsmStateData,
    self_pos: Vec2,
    target_pos: Option<Vec2>,
    target_in_los: bool,
) -> AiFsmOutput {
    let prev = data.state;
    data.state_ticks = data.state_ticks.saturating_add(1);

    let (dist, dir) = if let Some(tp) = target_pos {
        let delta = Vec2::new(tp.x - self_pos.x, tp.y - self_pos.y);
        let d = delta.length();
        let n = delta.try_normalize().unwrap_or(Vec2::X);
        (d, n)
    } else {
        (f32::INFINITY, Vec2::X)
    };

    let sees_aggro = target_pos.is_some() && target_in_los && dist <= cfg.aggro_radius;
    let mut desired_velocity = Vec2::ZERO;
    let mut trigger_attack = false;

    match data.state {
        AiFsmState::Idle => {
            if sees_aggro {
                data.state = AiFsmState::Chase;
                data.state_ticks = 0;
            } else if data.state_ticks >= cfg.idle_ticks {
                data.state = AiFsmState::Patrol;
                data.state_ticks = 0;
            }
        }
        AiFsmState::Patrol => {
            if sees_aggro {
                data.state = AiFsmState::Chase;
                data.state_ticks = 0;
            } else {
                let pdir = data.patrol_dir.try_normalize().unwrap_or(Vec2::X);
                desired_velocity = Vec2::new(pdir.x * cfg.patrol_speed, pdir.y * cfg.patrol_speed);
                if data.state_ticks >= cfg.patrol_ticks {
                    data.state = AiFsmState::Idle;
                    data.state_ticks = 0;
                    // Reverse patrol heading for simple back-and-forth pacing.
                    data.patrol_dir = Vec2::new(-pdir.x, -pdir.y).canonicalized();
                }
            }
        }
        AiFsmState::Chase => {
            let disengage = canonicalize_f32(cfg.aggro_radius * cfg.disengage_mult);
            if target_pos.is_none() || dist > disengage {
                data.state = AiFsmState::Idle;
                data.state_ticks = 0;
            } else if target_in_los && dist <= cfg.attack_range {
                data.state = AiFsmState::Telegraph;
                data.state_ticks = 0;
            } else {
                desired_velocity = Vec2::new(dir.x * cfg.chase_speed, dir.y * cfg.chase_speed);
            }
        }
        AiFsmState::Telegraph => {
            if data.state_ticks >= cfg.telegraph_ticks {
                data.state = AiFsmState::Attack;
                data.state_ticks = 0;
            }
        }
        AiFsmState::Attack => {
            trigger_attack = true;
            data.state = AiFsmState::Recover;
            data.state_ticks = 0;
        }
        AiFsmState::Recover => {
            if data.state_ticks >= cfg.recover_ticks {
                data.state = AiFsmState::Chase;
                data.state_ticks = 0;
            }
        }
        AiFsmState::Stagger => {
            if data.state_ticks >= cfg.stagger_ticks {
                data.state = AiFsmState::Chase;
                data.state_ticks = 0;
            }
        }
        AiFsmState::Dead => {}
    }

    AiFsmOutput {
        desired_velocity: desired_velocity.canonicalized(),
        trigger_attack,
        state_changed: data.state != prev,
    }
}
