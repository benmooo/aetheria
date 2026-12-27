//! Deterministic 2D crowd steering and ORCA/RVO local avoidance integrated with
//! [`NavMesh2D`].
//!
//! Agents follow funnel-string-pulled navmesh waypoints while resolving pairwise
//! velocity-obstacle half-plane constraints. All neighbor sampling is sorted
//! deterministically by `(distance, id)` and updates run from a double-buffered
//! snapshot in agent index order.

use aetheria_math::{Vec2, canonicalize_f32, hypot_f64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use crate::error::GameplayError;
use crate::navmesh::{NavMesh2D, find_navmesh_path};

const ARRIVAL_EPS: f32 = 0.05;
const WAYPOINT_EPS: f32 = 1e-3;
const MIN_PAIR_DIST: f64 = 1e-5;
const AVOID_SIDE_BIAS: f64 = 0.1;
const FEAS_EPS: f64 = 1e-9;
const LP_EPS: f64 = 1e-12;
const NAV_MAX_EXPANSIONS: usize = 4096;
const PROJECTION_ITERS: usize = 16;
fn invalid(field: &str, reason: &str) -> GameplayError {
    GameplayError::InvalidConfig {
        field: field.to_string(),
        reason: reason.to_string(),
    }
}
fn check_finite(v: Vec2, field: &str) -> Result<(), GameplayError> {
    v.is_finite()
        .then_some(())
        .ok_or_else(|| invalid(field, "must be finite"))
}
fn require_positive(value: f32, field: &str) -> Result<(), GameplayError> {
    (value.is_finite() && value > 0.0)
        .then_some(())
        .ok_or_else(|| invalid(field, "must be finite and > 0.0"))
}
fn require_non_negative(value: f32, field: &str) -> Result<(), GameplayError> {
    (value.is_finite() && value >= 0.0)
        .then_some(())
        .ok_or_else(|| invalid(field, "must be finite and >= 0.0"))
}
/// Deterministic 2D steering agent suitable for JSON snapshot serialization.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CrowdAgent2D {
    /// Stable unique agent identifier.
    pub id: u32,
    /// Current world position on (or off) the navmesh.
    pub position: Vec2,
    /// Current world velocity.
    pub velocity: Vec2,
    /// Goal position on the navmesh.
    pub goal: Vec2,
    /// Maximum horizontal speed in world units per second.
    pub max_speed: f32,
    /// Avoidance radius in world units.
    pub radius: f32,
    /// Per-agent neighbor cap; `0` defers to [`RvoSolver2D::max_neighbors`].
    pub max_neighbors: u32,
    /// Avoidance priority; higher-priority agents yield less responsibility.
    pub priority: u8,
}

impl CrowdAgent2D {
    /// Constructs a validated agent at rest.
    pub fn new(
        id: u32,
        position: Vec2,
        goal: Vec2,
        max_speed: f32,
        radius: f32,
    ) -> Result<Self, GameplayError> {
        let agent = Self {
            id,
            position: Vec2::new(canonicalize_f32(position.x), canonicalize_f32(position.y)),
            velocity: Vec2::ZERO,
            goal: Vec2::new(canonicalize_f32(goal.x), canonicalize_f32(goal.y)),
            max_speed: canonicalize_f32(max_speed),
            radius: canonicalize_f32(radius),
            max_neighbors: 0,
            priority: 0,
        };
        agent.validate()?;
        Ok(agent)
    }

    /// Validates all finite floats, positive speed/radius, and non-NaN geometry.
    pub fn validate(&self) -> Result<(), GameplayError> {
        let base = format!("crowd_agent[{}]", self.id);
        check_finite(self.position, &format!("{base}.position"))?;
        check_finite(self.velocity, &format!("{base}.velocity"))?;
        check_finite(self.goal, &format!("{base}.goal"))?;
        require_positive(self.max_speed, &format!("{base}.max_speed"))?;
        require_positive(self.radius, &format!("{base}.radius"))
    }
}

/// Deterministic 2D ORCA/RVO velocity-obstacle local avoidance configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RvoSolver2D {
    /// Look-ahead time horizon in seconds.
    pub time_horizon: f32,
    /// Maximum neighbor query distance in world units.
    pub neighbor_distance: f32,
    /// Default cap on nearest neighbors sampled per agent.
    pub max_neighbors: u32,
    /// Extra clearance added to each pair's combined radius.
    pub safety_margin: f32,
    /// Strength of an extra soft separation push on overlapping neighbors.
    pub separation_weight: f32,
}

impl Default for RvoSolver2D {
    fn default() -> Self {
        Self {
            time_horizon: 2.0,
            neighbor_distance: 12.0,
            max_neighbors: 8,
            safety_margin: 0.05,
            separation_weight: 0.05,
        }
    }
}

impl RvoSolver2D {
    /// Validates all solver configuration fields.
    pub fn validate(&self) -> Result<(), GameplayError> {
        require_positive(self.time_horizon, "rvo.time_horizon")?;
        require_positive(self.neighbor_distance, "rvo.neighbor_distance")?;
        if self.max_neighbors == 0 {
            return Err(invalid("rvo.max_neighbors", "must be > 0"));
        }
        require_non_negative(self.safety_margin, "rvo.safety_margin")?;
        require_non_negative(self.separation_weight, "rvo.separation_weight")
    }

    /// Computes safe velocities for straight-line desired velocities toward each goal.
    #[must_use]
    pub fn solve_velocities(&self, agents: &[CrowdAgent2D]) -> Vec<Vec2> {
        let desired: Vec<Vec2> = agents
            .iter()
            .map(|agent| {
                let to_goal = agent.goal - agent.position;
                let dist = to_goal.length();
                if !to_goal.is_finite() || !dist.is_finite() || dist <= ARRIVAL_EPS {
                    Vec2::ZERO
                } else {
                    clamp_speed(to_goal.normalize() * agent.max_speed, agent.max_speed)
                }
            })
            .collect();
        self.solve_with_desired(agents, &desired)
    }

    /// Computes safe velocities for explicit preferred velocities (one per agent).
    ///
    /// Missing desired entries fall back to [`Vec2::ZERO`]. Neighbor lists are
    /// sorted by `(distance, id, index)` and capped deterministically.
    #[must_use]
    pub fn solve_with_desired(&self, agents: &[CrowdAgent2D], desired: &[Vec2]) -> Vec<Vec2> {
        let horizon = sanitize(self.time_horizon, 2.0, true);
        let neighbor_dist = sanitize(self.neighbor_distance, 12.0, true) as f64;
        let safety = sanitize(self.safety_margin, 0.05, false);
        let sep_weight = sanitize(self.separation_weight, 0.05, false);
        let default_cap = self.max_neighbors.max(1) as usize;
        agents
            .iter()
            .enumerate()
            .map(|(idx, agent)| {
                if agent.validate().is_err() {
                    return Vec2::ZERO;
                }
                let max_speed = agent.max_speed;
                let mut pref =
                    clamp_speed(desired.get(idx).copied().unwrap_or(Vec2::ZERO), max_speed);
                let cap = if agent.max_neighbors > 0 {
                    agent.max_neighbors as usize
                } else {
                    default_cap
                };
                let mut neighbors: Vec<(u64, u32, usize, f64, f64)> = Vec::new();
                let neighbour_limit_sq = neighbor_dist * neighbor_dist;
                for (j, other) in agents.iter().enumerate() {
                    if j == idx {
                        continue;
                    }
                    let dx = f64::from(other.position.x) - f64::from(agent.position.x);
                    let dy = f64::from(other.position.y) - f64::from(agent.position.y);
                    let dist_sq = dx * dx + dy * dy;
                    if !dist_sq.is_finite() {
                        continue;
                    }
                    let combined =
                        f64::from(agent.radius) + f64::from(other.radius) + f64::from(safety);
                    if dist_sq <= neighbour_limit_sq || dist_sq <= combined * combined {
                        neighbors.push((dist_sq.to_bits(), other.id, j, dx, dy));
                    }
                }
                neighbors.sort_unstable_by_key(|n| (n.0, n.1, n.2));
                neighbors.truncate(cap);
                let mut constraints: Vec<HalfPlane> = Vec::with_capacity(neighbors.len());
                let mut sep_x = 0.0_f64;
                let mut sep_y = 0.0_f64;
                for &(_, _, j, dx, dy) in &neighbors {
                    let other = &agents[j];
                    if let Some(hp) = pair_constraint(agent, other, horizon, safety) {
                        constraints.push(hp);
                    }
                    if sep_weight > 0.0 {
                        let range =
                            f64::from(agent.radius) + f64::from(other.radius) + f64::from(safety);
                        let dist = hypot_f64(dx, dy);
                        if dist > MIN_PAIR_DIST && dist < range {
                            let push = 1.0 - dist / range;
                            sep_x -= dx / dist * push;
                            sep_y -= dy / dist * push;
                        }
                    }
                }
                if sep_weight > 0.0 && (sep_x != 0.0 || sep_y != 0.0) {
                    let weight = f64::from(sep_weight) * f64::from(max_speed);
                    pref = Vec2::new(
                        canonicalize_f32((f64::from(pref.x) + sep_x * weight) as f32),
                        canonicalize_f32((f64::from(pref.y) + sep_y * weight) as f32),
                    );
                }
                solve_halfplanes(&constraints, pref, max_speed)
            })
            .collect()
    }
}

/// Serializable summary returned by [`step_crowd_avoidance`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CrowdStepReport {
    /// Number of agents processed.
    pub agent_count: usize,
    /// Agents whose position changed this step.
    pub moved: usize,
    /// Agents whose position did not change this step.
    pub stuck: usize,
    /// Agents within arrival tolerance of their goal after integration.
    pub arrived: usize,
    /// Agents whose full move was rejected by the navmesh.
    pub blocked: usize,
    /// Agents for which a navmesh path was recomputed successfully.
    pub path_recomputed: usize,
    /// Agents whose avoidance velocity differed from the preferred velocity.
    pub collisions_avoided: usize,
}

/// Advances all agents one tick: navmesh path steering, ORCA local avoidance,
/// speed clamping, and navmesh-constrained integration from a snapshot buffer.
pub fn step_crowd_avoidance(
    mesh: &NavMesh2D,
    agents: &mut [CrowdAgent2D],
    dt: f32,
    solver: &RvoSolver2D,
) -> Result<CrowdStepReport, GameplayError> {
    if !dt.is_finite() || dt <= 0.0 {
        return Err(invalid("crowd.dt", "must be finite and > 0.0"));
    }
    solver.validate()?;
    let mut seen_ids = BTreeSet::new();
    for (idx, agent) in agents.iter().enumerate() {
        agent.validate()?;
        if !seen_ids.insert(agent.id) {
            return Err(invalid(&format!("agents[{idx}].id"), "duplicate agent id"));
        }
    }
    if agents.is_empty() {
        return Ok(CrowdStepReport::default());
    }
    let snapshot: Vec<CrowdAgent2D> = agents.to_vec();
    let mut desired = Vec::with_capacity(snapshot.len());
    let mut path_recomputed = 0usize;
    for agent in &snapshot {
        let (velocity, recomputed) = desired_velocity(mesh, agent, dt);
        if recomputed {
            path_recomputed += 1;
        }
        desired.push(velocity);
    }
    let safe = solver.solve_with_desired(&snapshot, &desired);
    let collisions_avoided = desired
        .iter()
        .zip(&safe)
        .filter(|(want, got)| (**want - **got).length_sq() > 1e-8)
        .count();
    let mut moved = 0usize;
    let mut blocked = 0usize;
    for (idx, agent) in agents.iter_mut().enumerate() {
        let want = safe.get(idx).copied().unwrap_or(Vec2::ZERO);
        let vel = clamp_speed(want, agent.max_speed);
        let old = agent.position;
        let step_x = canonicalize_f32(vel.x * dt);
        let step_y = canonicalize_f32(vel.y * dt);
        let candidate = Vec2::new(
            canonicalize_f32(old.x + step_x),
            canonicalize_f32(old.y + step_y),
        );
        let mut applied_vel = vel;
        if candidate.is_finite() && mesh.locate_point(candidate).is_some() {
            agent.position = candidate;
        } else {
            let slide_x = Vec2::new(canonicalize_f32(old.x + step_x), old.y);
            let slide_y = Vec2::new(old.x, canonicalize_f32(old.y + step_y));
            if slide_x.is_finite() && mesh.locate_point(slide_x).is_some() {
                agent.position = slide_x;
                applied_vel = Vec2::new(canonicalize_f32(vel.x), 0.0);
            } else if slide_y.is_finite() && mesh.locate_point(slide_y).is_some() {
                agent.position = slide_y;
                applied_vel = Vec2::new(0.0, canonicalize_f32(vel.y));
            } else {
                blocked += 1;
                applied_vel = Vec2::ZERO;
            }
        }
        agent.velocity = applied_vel;
        if agent.position != old {
            moved += 1;
        }
    }
    let arrived = agents
        .iter()
        .filter(|agent| agent.position.distance(agent.goal) <= ARRIVAL_EPS)
        .count();
    Ok(CrowdStepReport {
        agent_count: agents.len(),
        moved,
        stuck: agents.len().saturating_sub(moved),
        arrived,
        blocked,
        path_recomputed,
        collisions_avoided,
    })
}
fn sanitize(value: f32, fallback: f32, strictly_positive: bool) -> f32 {
    let ok = value.is_finite() && (value > 0.0 || (!strictly_positive && value >= 0.0));
    if ok { value } else { fallback }
}
fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}
fn clamp_speed(velocity: Vec2, max_speed: f32) -> Vec2 {
    let len = velocity.length();
    if !velocity.is_finite() || !len.is_finite() || !max_speed.is_finite() || max_speed <= 0.0 {
        return Vec2::ZERO;
    }
    let scale = (max_speed / len).min(1.0);
    Vec2::new(
        canonicalize_f32(velocity.x * scale),
        canonicalize_f32(velocity.y * scale),
    )
    .canonicalized()
}
fn desired_velocity(mesh: &NavMesh2D, agent: &CrowdAgent2D, dt: f32) -> (Vec2, bool) {
    if mesh.locate_point(agent.position).is_none() {
        return (Vec2::ZERO, false);
    }
    let Some(path) = find_navmesh_path(mesh, agent.position, agent.goal, NAV_MAX_EXPANSIONS) else {
        return (Vec2::ZERO, false);
    };
    let to_goal = agent.goal - agent.position;
    let goal_dist = to_goal.length();
    if !goal_dist.is_finite() || goal_dist <= ARRIVAL_EPS {
        return (Vec2::ZERO, true);
    }
    let target = path
        .waypoints
        .iter()
        .skip(1)
        .find(|wp| wp.distance(agent.position) > WAYPOINT_EPS)
        .copied()
        .unwrap_or(agent.goal);
    let Some(dir) = (target - agent.position).try_normalize() else {
        return (Vec2::ZERO, true);
    };
    let mut speed = agent.max_speed;
    if target == agent.goal && goal_dist < agent.max_speed * dt && dt > 0.0 {
        speed = speed.min(goal_dist / dt);
    }
    let desired = Vec2::new(
        canonicalize_f32(dir.x * speed),
        canonicalize_f32(dir.y * speed),
    );
    (clamp_speed(desired, agent.max_speed), true)
}
#[derive(Copy, Clone)]
struct HalfPlane {
    nx: f64,
    ny: f64,
    c: f64,
}
fn tilt_normal(nx: f64, ny: f64) -> (f64, f64) {
    let (tx, ty) = (nx - AVOID_SIDE_BIAS * ny, ny + AVOID_SIDE_BIAS * nx);
    let len = hypot_f64(tx, ty);
    if len > 0.0 {
        (tx / len, ty / len)
    } else {
        (nx, ny)
    }
}
fn responsibility(a: &CrowdAgent2D, b: &CrowdAgent2D) -> f64 {
    let wa = (f64::from(a.priority) + 1.0) * f64::from(a.radius);
    let wb = (f64::from(b.priority) + 1.0) * f64::from(b.radius);
    let sum = wa + wb;
    if sum > 0.0 && sum.is_finite() {
        wb / sum
    } else {
        0.5
    }
}
fn pair_constraint(
    a: &CrowdAgent2D,
    b: &CrowdAgent2D,
    horizon: f32,
    safety_margin: f32,
) -> Option<HalfPlane> {
    let mut px = f64::from(b.position.x) - f64::from(a.position.x);
    let mut py = f64::from(b.position.y) - f64::from(a.position.y);
    let mut dist_sq = px * px + py * py;
    let combined = f64::from(a.radius) + f64::from(b.radius) + f64::from(safety_margin);
    if !dist_sq.is_finite() || combined <= 0.0 || !combined.is_finite() {
        return None;
    }
    if dist_sq <= MIN_PAIR_DIST * MIN_PAIR_DIST {
        let sign = if a.id <= b.id { 1.0 } else { -1.0 };
        px = sign * MIN_PAIR_DIST;
        py = 0.0;
        dist_sq = px * px;
    }
    let dist = hypot_f64(px, py);
    let inv_h = 1.0 / f64::from(horizon);
    let rvx = f64::from(a.velocity.x) - f64::from(b.velocity.x);
    let rvy = f64::from(a.velocity.y) - f64::from(b.velocity.y);
    let resp = responsibility(a, b);
    if dist <= combined {
        let (away_x, away_y) = (-px / dist, -py / dist);
        let (nx, ny) = tilt_normal(away_x, away_y);
        let needed = (combined - dist) * inv_h - (rvx * away_x + rvy * away_y);
        if needed <= 0.0 {
            return None;
        }
        let c = nx * (f64::from(a.velocity.x) + resp * needed * away_x)
            + ny * (f64::from(a.velocity.y) + resp * needed * away_y);
        return Some(HalfPlane { nx, ny, c });
    }
    let wx = rvx - inv_h * px;
    let wy = rvy - inv_h * py;
    let w_len_sq = wx * wx + wy * wy;
    let dot = wx * px + wy * py;
    let combined_sq = combined * combined;
    let (dir_x, dir_y, ux, uy) =
        if dot < 0.0 && dot * dot > combined_sq * w_len_sq && w_len_sq > LP_EPS {
            let w_len = w_len_sq.sqrt();
            let uw_x = wx / w_len;
            let uw_y = wy / w_len;
            let scale = combined * inv_h - w_len;
            (uw_y, -uw_x, scale * uw_x, scale * uw_y)
        } else {
            let leg = (dist_sq - combined_sq).max(0.0).sqrt();
            let (dx, dy) = if px * wy - py * wx > 0.0 {
                (
                    (px * leg - py * combined) / dist_sq,
                    (px * combined + py * leg) / dist_sq,
                )
            } else {
                (
                    -(px * leg + py * combined) / dist_sq,
                    -(-px * combined + py * leg) / dist_sq,
                )
            };
            let dot2 = rvx * dx + rvy * dy;
            (dx, dy, dot2 * dx - rvx, dot2 * dy - rvy)
        };
    let (nx, ny) = tilt_normal(-dir_y, dir_x);
    let c = nx * (f64::from(a.velocity.x) + resp * ux) + ny * (f64::from(a.velocity.y) + resp * uy);
    if !nx.is_finite() || !ny.is_finite() || !c.is_finite() {
        return None;
    }
    Some(HalfPlane { nx, ny, c })
}
fn solve_halfplanes(constraints: &[HalfPlane], preferred: Vec2, max_speed: f32) -> Vec2 {
    let radius = f64::from(max_speed);
    if !radius.is_finite() || radius <= 0.0 {
        return Vec2::ZERO;
    }
    let mut px = f64::from(finite_or_zero(preferred.x));
    let mut py = f64::from(finite_or_zero(preferred.y));
    let plen = hypot_f64(px, py);
    if plen > radius && plen > 0.0 {
        let scale = radius / plen;
        px *= scale;
        py *= scale;
    }
    let feasible = |vx: f64, vy: f64| {
        constraints
            .iter()
            .all(|h| h.nx * vx + h.ny * vy + FEAS_EPS >= h.c)
    };
    if feasible(px, py) {
        return to_velocity(px, py, max_speed);
    }
    let mut best: Option<(f64, f64, f64)> = None;
    let radius_sq = radius * radius;
    for (i, h) in constraints.iter().enumerate() {
        let (p0x, p0y) = (h.c * h.nx, h.c * h.ny);
        let p0_sq = p0x * p0x + p0y * p0y;
        if p0_sq > radius_sq + FEAS_EPS {
            continue;
        }
        let half = (radius_sq - p0_sq).max(0.0).sqrt();
        let (mut t_low, mut t_high) = (-half, half);
        let (dir_x, dir_y) = (-h.ny, h.nx);
        let t_pref = (px - p0x) * dir_x + (py - p0y) * dir_y;
        let mut ok = true;
        for (j, g) in constraints.iter().enumerate() {
            if i == j {
                continue;
            }
            let a = g.nx * dir_x + g.ny * dir_y;
            let b = g.c - (g.nx * p0x + g.ny * p0y);
            if a.abs() <= LP_EPS {
                if b > FEAS_EPS {
                    ok = false;
                    break;
                }
            } else if a > 0.0 {
                t_low = t_low.max(b / a);
            } else {
                t_high = t_high.min(b / a);
            }
            if t_low > t_high + FEAS_EPS {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        let t = t_pref.clamp(t_low, t_high);
        let cx = p0x + t * dir_x;
        let cy = p0y + t * dir_y;
        if !feasible(cx, cy) {
            continue;
        }
        let d2 = (cx - px) * (cx - px) + (cy - py) * (cy - py);
        if best.is_none_or(|(best_d2, _, _)| d2 < best_d2) {
            best = Some((d2, cx, cy));
        }
    }
    if let Some((_, bx, by)) = best {
        return to_velocity(bx, by, max_speed);
    }
    // Infeasible intersection: fall back to deterministic cyclic half-plane projection.
    let mut vx = px;
    let mut vy = py;
    for _ in 0..PROJECTION_ITERS {
        for h in constraints {
            let projection = h.nx * vx + h.ny * vy;
            if projection < h.c {
                let delta = h.c - projection;
                vx += delta * h.nx;
                vy += delta * h.ny;
            }
        }
        let len = hypot_f64(vx, vy);
        if len > radius && len > 0.0 {
            let scale = radius / len;
            vx *= scale;
            vy *= scale;
        }
    }
    to_velocity(vx, vy, max_speed)
}
fn to_velocity(x: f64, y: f64, max_speed: f32) -> Vec2 {
    if !x.is_finite() || !y.is_finite() {
        return Vec2::ZERO;
    }
    let radius = f64::from(max_speed);
    let len = hypot_f64(x, y);
    let scale = if len > 0.0 {
        (radius / len).min(1.0)
    } else {
        1.0
    };
    let vx = canonicalize_f32((x * scale) as f32);
    let vy = canonicalize_f32((y * scale) as f32);
    clamp_speed(Vec2::new(vx, vy), max_speed)
}
