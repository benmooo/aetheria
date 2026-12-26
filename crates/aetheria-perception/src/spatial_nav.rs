//! Tier-0 spatial navigation perception hints and deterministic LOS/clearance queries (`M7c-2`).

use aetheria_ecs::{EntityId, World};
use aetheria_math::{atan2_f32, canonicalize_f32, hypot_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::draw_list::{json_f32, json_string_vec, read_component_json};

/// Configuration for [`compute_spatial_nav_hints`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpatialNavConfig {
    /// Maximum query range from origin in world units (default `256.0`).
    pub max_range: f32,
    /// Agent body radius used to inflate obstacle AABBs by `agent_radius * 0.5` (default `8.0`).
    pub agent_radius: f32,
    /// Maximum number of sorted hints returned in [`SpatialNavSummary::hints`] (default `16`).
    pub max_hints: usize,
    /// Optional entity excluded from hints and obstacle checks (e.g. querying agent).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_entity: Option<EntityId>,
}

impl Default for SpatialNavConfig {
    fn default() -> Self {
        Self {
            max_range: 256.0,
            agent_radius: 8.0,
            max_hints: 16,
            exclude_entity: None,
        }
    }
}

/// Semantic navigation role assigned to an entity in [`SpatialNavHint`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
pub enum SpatialNavRelation {
    /// Level exit, portal, or navigation goal.
    Goal,
    /// Damaging trap, spike, hazard, or projectile.
    Hazard,
    /// Solid static wall or obstacle.
    Obstacle,
    /// Door, chest, key, pickup, or other interactable object.
    Interactable,
    /// Friendly NPC or ally actor.
    Ally,
    /// Hostile enemy actor.
    Enemy,
    /// Unclassified entity.
    Other,
}

/// Navigation hint for a single nearby entity relative to the query origin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpatialNavHint {
    /// Full versioned entity handle.
    pub entity: EntityId,
    /// Compact label (`"e<index>"`).
    pub id: String,
    /// Semantic navigation relation.
    pub relation: SpatialNavRelation,
    /// Euclidean distance from query origin to entity position.
    pub distance: f32,
    /// Bearing angle from origin to entity in radians (`atan2(dy, dx)`).
    pub bearing_rad: f32,
    /// `true` iff no other solid static obstacle collider AABB blocks the inflated segment.
    pub line_of_sight: bool,
    /// Minimum distance (`>= 0.0`) from target or segment midpoint to nearest solid obstacle AABB.
    pub clearance: f32,
    /// Short label of the closest blocking obstacle along the segment when `!line_of_sight`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub blocked_by: Option<String>,
}

/// Tier-0 spatial navigation perception summary around `(origin_x, origin_y)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpatialNavSummary {
    /// Query origin X coordinate (canonicalized).
    pub origin_x: f32,
    /// Query origin Y coordinate (canonicalized).
    pub origin_y: f32,
    /// Distance to the nearest in-range [`SpatialNavRelation::Hazard`], if any.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub nearest_hazard_dist: Option<f32>,
    /// Distance to the nearest in-range [`SpatialNavRelation::Goal`], if any.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub nearest_goal_dist: Option<f32>,
    /// Deterministically sorted and truncated spatial navigation hints.
    pub hints: Vec<SpatialNavHint>,
    /// Count of candidate entities omitted due to range culling or `max_hints` truncation.
    pub omitted_count: usize,
}

type Aabb = [f32; 4]; // [min_x, min_y, max_x, max_y]

fn has_tag(tags: &[String], candidates: &[&str]) -> bool {
    tags.iter()
        .any(|t| candidates.iter().any(|c| t.eq_ignore_ascii_case(c)))
}

fn is_obstacle_tag(tag: &str) -> bool {
    let lower = tag.to_ascii_lowercase();
    matches!(lower.as_str(), "wall" | "obstacle" | "solid" | "wall_solid")
        || lower.starts_with("wall_")
        || lower.starts_with("obstacle_")
}

fn classify_relation(world: &World, eid: EntityId, tags: &[String]) -> SpatialNavRelation {
    if has_tag(tags, &["goal", "exit", "portal"]) {
        SpatialNavRelation::Goal
    } else if has_tag(tags, &["hazard", "trap", "spike", "projectile"])
        || read_component_json(world, eid, "combat.projectile").is_some()
    {
        SpatialNavRelation::Hazard
    } else if tags.iter().any(|t| is_obstacle_tag(t)) {
        SpatialNavRelation::Obstacle
    } else if has_tag(tags, &["interactable", "chest", "door", "pickup", "key"])
        || read_component_json(world, eid, "world.door").is_some()
        || read_component_json(world, eid, "world.key_item").is_some()
    {
        SpatialNavRelation::Interactable
    } else if has_tag(tags, &["enemy"]) || read_component_json(world, eid, "ai.brain").is_some() {
        SpatialNavRelation::Enemy
    } else if has_tag(tags, &["ally", "npc"]) {
        SpatialNavRelation::Ally
    } else {
        SpatialNavRelation::Other
    }
}

fn read_solid_aabb(world: &World, eid: EntityId, x: f32, y: f32) -> Option<Aabb> {
    let col = read_component_json(world, eid, "core.collider2d")
        .or_else(|| read_component_json(world, eid, "core.collider"))?;
    if col
        .get("is_sensor")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let pos = |k: &str| json_f32(&col, k).filter(|v| v.is_finite() && *v > 0.0);
    let shape = col.get("shape").and_then(Value::as_str);
    let radius = pos("radius");
    let hw = pos("half_width")
        .or_else(|| pos("half_w"))
        .or_else(|| pos("hx"))
        .or_else(|| pos("width").map(|w| w * 0.5));
    let hh = pos("half_height")
        .or_else(|| pos("half_h"))
        .or_else(|| pos("hy"))
        .or_else(|| pos("height").map(|h| h * 0.5));
    let (hx, hy) = if shape.is_some_and(|s| s.eq_ignore_ascii_case("circle")) {
        let r = radius?;
        (r, r)
    } else if let (Some(w), Some(h)) = (hw, hh) {
        (w, h)
    } else {
        let r = radius?;
        (r, r)
    };
    Some([x - hx, y - hy, x + hx, y + hy])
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

/// Exact Liang-Barsky / slab segment-vs-AABB intersection test on `t in [0.0, 1.0]`.
fn segment_intersects_aabb(x0: f32, y0: f32, x1: f32, y1: f32, b: &Aabb, inf: f32) -> Option<f32> {
    let (t0, t1) = slab_axis(x0, x1 - x0, b[0] - inf, b[2] + inf, 0.0, 1.0)?;
    let (t0, _) = slab_axis(y0, y1 - y0, b[1] - inf, b[3] + inf, t0, t1)?;
    Some(canonicalize_f32(t0))
}

fn point_to_aabb_distance(px: f32, py: f32, b: &Aabb) -> f32 {
    let dx = (b[0] - px).max(0.0).max(px - b[2]);
    let dy = (b[1] - py).max(0.0).max(py - b[3]);
    hypot_f32(dx, dy)
}

/// Computes deterministic Tier-0 [`SpatialNavSummary`] navigation hints around `(origin_x, origin_y)`.
pub fn compute_spatial_nav_hints(
    world: &World,
    origin_x: f32,
    origin_y: f32,
    config: &SpatialNavConfig,
) -> SpatialNavSummary {
    if !origin_x.is_finite() || !origin_y.is_finite() {
        return SpatialNavSummary {
            origin_x: 0.0,
            origin_y: 0.0,
            nearest_hazard_dist: None,
            nearest_goal_dist: None,
            hints: Vec::new(),
            omitted_count: 0,
        };
    }

    let (ox, oy) = (canonicalize_f32(origin_x), canonicalize_f32(origin_y));
    let max_range = if config.max_range.is_nan() {
        0.0
    } else {
        config.max_range.max(0.0)
    };
    let inflate = if config.agent_radius.is_finite() && config.agent_radius > 0.0 {
        config.agent_radius * 0.5
    } else {
        0.0
    };
    let fallback_clearance = if max_range.is_finite() {
        canonicalize_f32(max_range)
    } else {
        0.0
    };

    let mut entities: Vec<(EntityId, f32, f32, SpatialNavRelation)> = Vec::new();
    let mut obstacles: Vec<(EntityId, Aabb)> = Vec::new();

    for eid in world.alive_entities() {
        if config.exclude_entity == Some(eid) {
            continue;
        }
        let Some(tf) = read_component_json(world, eid, "core.transform2d") else {
            continue;
        };
        let (Some(x), Some(y)) = (json_f32(&tf, "x"), json_f32(&tf, "y")) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let tags = read_component_json(world, eid, "core.tags")
            .map(|v| json_string_vec(&v))
            .unwrap_or_default();
        let relation = classify_relation(world, eid, &tags);
        if relation == SpatialNavRelation::Obstacle
            && let Some(aabb) = read_solid_aabb(world, eid, x, y)
        {
            obstacles.push((eid, aabb));
        }
        entities.push((eid, x, y, relation));
    }

    let (mut nearest_hazard_dist, mut nearest_goal_dist) = (None::<f32>, None::<f32>);
    let mut out_of_range_count = 0usize;
    let mut hints = Vec::new();

    for (eid, tx, ty, relation) in entities {
        let (dx, dy) = (tx - ox, ty - oy);
        let distance = hypot_f32(dx, dy);
        if !distance.is_finite() || distance > max_range {
            out_of_range_count = out_of_range_count.saturating_add(1);
            continue;
        }
        if relation == SpatialNavRelation::Hazard {
            nearest_hazard_dist = Some(nearest_hazard_dist.map_or(distance, |p| p.min(distance)));
        } else if relation == SpatialNavRelation::Goal {
            nearest_goal_dist = Some(nearest_goal_dist.map_or(distance, |p| p.min(distance)));
        }

        let (mid_x, mid_y) = ((ox + tx) * 0.5, (oy + ty) * 0.5);
        let mut best_block: Option<(f32, EntityId)> = None;
        let mut min_clearance: Option<f32> = None;

        for &(obs_id, ref aabb) in &obstacles {
            if obs_id == eid {
                continue;
            }
            if let Some(t_hit) = segment_intersects_aabb(ox, oy, tx, ty, aabb, inflate)
                && best_block.is_none_or(|(pt, pe)| (t_hit.to_bits(), obs_id) < (pt.to_bits(), pe))
            {
                best_block = Some((t_hit, obs_id));
            }
            let d = point_to_aabb_distance(tx, ty, aabb)
                .min(point_to_aabb_distance(mid_x, mid_y, aabb));
            min_clearance = Some(min_clearance.map_or(d, |p| p.min(d)));
        }

        let blocked_by = best_block.map(|(_, obs_id)| obs_id.short_label());
        hints.push(SpatialNavHint {
            entity: eid,
            id: eid.short_label(),
            relation,
            distance: canonicalize_f32(distance),
            bearing_rad: canonicalize_f32(atan2_f32(dy, dx)),
            line_of_sight: blocked_by.is_none(),
            clearance: canonicalize_f32(min_clearance.unwrap_or(fallback_clearance).max(0.0)),
            blocked_by,
        });
    }

    hints.sort_by(|a, b| {
        (a.distance.to_bits(), a.relation, a.entity).cmp(&(
            b.distance.to_bits(),
            b.relation,
            b.entity,
        ))
    });
    let truncated_count = hints.len().saturating_sub(config.max_hints);
    hints.truncate(config.max_hints);

    SpatialNavSummary {
        origin_x: ox,
        origin_y: oy,
        nearest_hazard_dist: nearest_hazard_dist.map(canonicalize_f32),
        nearest_goal_dist: nearest_goal_dist.map(canonicalize_f32),
        hints,
        omitted_count: out_of_range_count.saturating_add(truncated_count),
    }
}
