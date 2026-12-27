//! Scene extraction and structural edge builders (nodes, spatial, hierarchy, proximity).

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{EntityId, World};
use aetheria_math::{canonicalize_f32, hypot_f32};
use aetheria_sim::SceneHierarchy;
use serde_json::Value;

use super::{
    SemanticWorldGraphConfig, WorldGraphEdge, WorldGraphEdgeKind, WorldGraphNode, sanitize_radius,
};
use crate::draw_list::{json_f32, json_string_vec, read_component_json};

/// Deterministic collision primitive resolved from collider component JSON.
#[derive(Copy, Clone, Debug)]
pub(crate) enum ColliderShape {
    /// Circle with positive `radius`.
    Circle { radius: f32 },
    /// Axis-aligned cuboid with positive half extents.
    Cuboid { hw: f32, hh: f32 },
}

impl ColliderShape {
    /// Returns the axis-aligned bounding box `[min_x, min_y, max_x, max_y]`.
    pub(crate) fn aabb(self, cx: f32, cy: f32) -> [f32; 4] {
        match self {
            Self::Circle { radius } => [cx - radius, cy - radius, cx + radius, cy + radius],
            Self::Cuboid { hw, hh } => [cx - hw, cy - hh, cx + hw, cy + hh],
        }
    }

    /// Returns `true` when point `(px, py)` lies inside or on this shape.
    pub(crate) fn contains_point(self, cx: f32, cy: f32, px: f32, py: f32) -> bool {
        match self {
            Self::Circle { radius } => {
                let dx = px - cx;
                let dy = py - cy;
                dx * dx + dy * dy <= radius * radius
            }
            Self::Cuboid { hw, hh } => {
                px >= cx - hw && px <= cx + hw && py >= cy - hh && py <= cy + hh
            }
        }
    }

    /// Returns `true` when this shape at `(cx, cy)` overlaps `other` at `(ox, oy)`.
    pub(crate) fn overlaps(self, cx: f32, cy: f32, other: Self, ox: f32, oy: f32) -> bool {
        match (self, other) {
            (Self::Circle { radius: r1 }, Self::Circle { radius: r2 }) => {
                let dx = cx - ox;
                let dy = cy - oy;
                let sum = r1 + r2;
                dx * dx + dy * dy <= sum * sum
            }
            (Self::Circle { radius }, Self::Cuboid { hw, hh }) => {
                let dx = (cx - (ox - hw)).max(0.0).max((ox + hw) - cx);
                let dy = (cy - (oy - hh)).max(0.0).max((oy + hh) - cy);
                dx * dx + dy * dy <= radius * radius
            }
            (Self::Cuboid { .. }, Self::Circle { .. }) => other.overlaps(ox, oy, self, cx, cy),
            (Self::Cuboid { hw: w1, hh: h1 }, Self::Cuboid { hw: w2, hh: h2 }) => {
                cx - w1 <= ox + w2 && ox - w2 <= cx + w1 && cy - h1 <= oy + h2 && oy - h2 <= cy + h1
            }
        }
    }
}

/// Collider attached to a graph node.
#[derive(Clone, Debug)]
pub(crate) struct ColliderInfo {
    pub(crate) entity: EntityId,
    pub(crate) cx: f32,
    pub(crate) cy: f32,
    pub(crate) shape: ColliderShape,
    pub(crate) is_sensor: bool,
    pub(crate) is_occluder: bool,
    pub(crate) is_room: bool,
}

/// Axis-aligned room volume from `world.room_bounds`.
#[derive(Copy, Clone, Debug)]
pub(crate) struct RoomRect {
    pub(crate) entity: EntityId,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

impl RoomRect {
    fn center(self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// Extracted deterministic scene snapshot used by edge builders.
#[derive(Clone, Debug)]
pub(crate) struct SceneData {
    pub(crate) nodes: Vec<WorldGraphNode>,
    pub(crate) node_set: BTreeSet<EntityId>,
    pub(crate) colliders: Vec<ColliderInfo>,
    pub(crate) occluders: Vec<ColliderInfo>,
    pub(crate) rooms: Vec<RoomRect>,
    pub(crate) focus: Option<EntityId>,
}

struct RoleFlags<'a> {
    room: bool,
    door: bool,
    key: bool,
    brain: bool,
    projectile: bool,
    has_collider: bool,
    collider_layer: &'a str,
}

fn has_tag(tags: &[String], name: &str) -> bool {
    tags.iter().any(|t| t.eq_ignore_ascii_case(name))
}

fn is_wall_tag(tag: &str) -> bool {
    let lower = tag.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "wall" | "wall_solid" | "solid" | "static" | "obstacle" | "wall_tile"
    ) || lower.starts_with("wall_")
        || lower.starts_with("obstacle_")
}

fn classify_role(tags: &[String], prefab: Option<&str>, flags: &RoleFlags<'_>) -> &'static str {
    if has_tag(tags, "player") || prefab.is_some_and(|p| p.eq_ignore_ascii_case("player")) {
        return "player";
    }
    if has_tag(tags, "enemy") || flags.brain {
        return "enemy";
    }
    if flags.projectile || has_tag(tags, "projectile") {
        return "projectile";
    }
    if flags.room || has_tag(tags, "room") {
        return "room";
    }
    if flags.door || has_tag(tags, "door") {
        return "door";
    }
    if flags.key || has_tag(tags, "key") {
        return "key";
    }
    if has_tag(tags, "pickup") || has_tag(tags, "chest") || has_tag(tags, "loot") {
        return "pickup";
    }
    let wall_layer = matches!(flags.collider_layer, "world" | "wall");
    let prefab_wall = prefab.is_some_and(|p| {
        let lower = p.to_ascii_lowercase();
        lower.contains("wall") || lower.contains("obstacle")
    });
    if tags.iter().any(|t| is_wall_tag(t)) || wall_layer || prefab_wall {
        return "wall";
    }
    if prefab.is_some() || !tags.is_empty() || flags.has_collider {
        "prop"
    } else {
        "other"
    }
}

fn is_occluder_entity(tags: &[String], role: &str, layer: &str, prefab: Option<&str>) -> bool {
    role == "wall"
        || tags.iter().any(|t| is_wall_tag(t))
        || matches!(layer, "world" | "wall")
        || prefab.is_some_and(|p| {
            let lower = p.to_ascii_lowercase();
            lower.contains("wall") || lower.contains("obstacle")
        })
}

fn read_room(world: &World, eid: EntityId) -> Option<RoomRect> {
    let value = read_component_json(world, eid, "world.room_bounds")?;
    let x = json_f32(&value, "x").filter(|v| v.is_finite())?;
    let y = json_f32(&value, "y").filter(|v| v.is_finite())?;
    let w = json_f32(&value, "w").filter(|v| v.is_finite() && *v > 0.0)?;
    let h = json_f32(&value, "h").filter(|v| v.is_finite() && *v > 0.0)?;
    Some(RoomRect {
        entity: eid,
        x,
        y,
        w,
        h,
    })
}

fn positive_f32(value: &Value, keys: &[&str]) -> Option<f32> {
    keys.iter()
        .find_map(|key| json_f32(value, key).filter(|v| v.is_finite() && *v > 0.0))
}

fn read_collider_raw(world: &World, eid: EntityId) -> Option<(ColliderShape, bool, String)> {
    let col = read_component_json(world, eid, "core.collider2d")
        .or_else(|| read_component_json(world, eid, "core.collider"))?;
    let is_sensor = col
        .get("is_sensor")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let layer = col
        .get("layer")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let shape_name = col
        .get("shape")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let radius = positive_f32(&col, &["radius"]);
    let hw = positive_f32(&col, &["half_width", "half_w", "hx"])
        .or_else(|| positive_f32(&col, &["width"]).map(|w| w * 0.5));
    let hh = positive_f32(&col, &["half_height", "half_h", "hy"])
        .or_else(|| positive_f32(&col, &["height"]).map(|h| h * 0.5));

    let shape = if shape_name == "circle" {
        let r = radius.or(hw)?;
        ColliderShape::Circle {
            radius: canonicalize_f32(r),
        }
    } else if matches!(shape_name.as_str(), "cuboid" | "rect" | "rectangle" | "box") {
        if let (Some(hw), Some(hh)) = (hw, hh) {
            ColliderShape::Cuboid {
                hw: canonicalize_f32(hw),
                hh: canonicalize_f32(hh),
            }
        } else {
            let r = radius?;
            ColliderShape::Circle {
                radius: canonicalize_f32(r),
            }
        }
    } else if let (Some(hw), Some(hh)) = (hw, hh) {
        ColliderShape::Cuboid {
            hw: canonicalize_f32(hw),
            hh: canonicalize_f32(hh),
        }
    } else {
        let r = radius?;
        ColliderShape::Circle {
            radius: canonicalize_f32(r),
        }
    };
    Some((shape, is_sensor, layer))
}

impl SceneData {
    /// Extracts all alive entities as nodes (sorted by `EntityId`) and colliders/rooms.
    pub(crate) fn extract(world: &World) -> Self {
        let mut ids = world.alive_entities();
        ids.sort();
        ids.dedup();

        let mut nodes = Vec::new();
        let mut colliders = Vec::new();
        let mut occluders = Vec::new();
        let mut rooms = Vec::new();
        let mut focus_player: Option<EntityId> = None;
        let mut focus_any: Option<EntityId> = None;

        for eid in ids {
            let room = read_room(world, eid);
            let transform_xy = read_component_json(world, eid, "core.transform2d").and_then(|tf| {
                let x = json_f32(&tf, "x").filter(|v| v.is_finite())?;
                let y = json_f32(&tf, "y").filter(|v| v.is_finite())?;
                Some((x, y))
            });
            let (x, y) = transform_xy
                .or_else(|| room.map(RoomRect::center))
                .unwrap_or((0.0, 0.0));
            let x = canonicalize_f32(x);
            let y = canonicalize_f32(y);

            let tags: Vec<String> = read_component_json(world, eid, "core.tags")
                .map(|v| json_string_vec(&v))
                .unwrap_or_default()
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let prefab = read_component_json(world, eid, "core.prefab_ref").and_then(|v| {
                v.get("prefab_id")
                    .or_else(|| v.get("prefab"))
                    .or_else(|| v.get("id"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            });
            let has_door = read_component_json(world, eid, "world.door").is_some();
            let has_key = read_component_json(world, eid, "world.key_item").is_some();
            let has_brain = read_component_json(world, eid, "ai.brain").is_some();
            let has_projectile = read_component_json(world, eid, "combat.projectile").is_some();
            let raw_collider = read_collider_raw(world, eid);

            let flags = RoleFlags {
                room: room.is_some(),
                door: has_door,
                key: has_key,
                brain: has_brain,
                projectile: has_projectile,
                has_collider: raw_collider.is_some(),
                collider_layer: raw_collider
                    .as_ref()
                    .map(|(_, _, layer)| layer.as_str())
                    .unwrap_or(""),
            };
            let role = classify_role(&tags, prefab.as_deref(), &flags);

            if let Some(rect) = room {
                rooms.push(rect);
            }

            if let Some((shape, is_sensor, layer)) = raw_collider {
                let is_room = role == "room";
                let is_occluder = !is_sensor
                    && !is_room
                    && is_occluder_entity(&tags, role, &layer, prefab.as_deref());
                let info = ColliderInfo {
                    entity: eid,
                    cx: x,
                    cy: y,
                    shape,
                    is_sensor,
                    is_occluder,
                    is_room,
                };
                if is_occluder {
                    occluders.push(info.clone());
                }
                colliders.push(info);
            }

            nodes.push(WorldGraphNode {
                entity: eid,
                label: eid.short_label(),
                prefab: prefab.clone(),
                tags,
                x,
                y,
                role: role.to_string(),
            });

            if role == "player" && focus_player.is_none() {
                focus_player = Some(eid);
            }
            if focus_any.is_none() {
                focus_any = Some(eid);
            }
        }

        let node_set = nodes.iter().map(|n| n.entity).collect();
        Self {
            nodes,
            node_set,
            colliders,
            occluders,
            rooms,
            focus: focus_player.or(focus_any),
        }
    }
}

/// Builds `Hierarchy` edges (`parent -> child`) from an optional scene hierarchy.
pub(crate) fn build_hierarchy_edges(
    scene: &SceneData,
    hierarchy: Option<&SceneHierarchy>,
) -> Vec<WorldGraphEdge> {
    let Some(hierarchy) = hierarchy else {
        return Vec::new();
    };
    let mut edges = Vec::new();
    for node in &scene.nodes {
        if let Some(parent) = hierarchy.parent(node.entity)
            && parent != node.entity
            && scene.node_set.contains(&parent)
        {
            edges.push(WorldGraphEdge::new(
                parent,
                node.entity,
                WorldGraphEdgeKind::Hierarchy,
                0.0,
            ));
        }
    }
    edges
}

/// Builds `Spatial` edges: room containment plus non-static collider overlaps.
pub(crate) fn build_spatial_edges(scene: &SceneData) -> Vec<WorldGraphEdge> {
    let mut edges = Vec::new();
    for room in &scene.rooms {
        for node in &scene.nodes {
            if node.entity == room.entity {
                continue;
            }
            if room.contains(node.x, node.y) {
                edges.push(WorldGraphEdge::new(
                    room.entity,
                    node.entity,
                    WorldGraphEdgeKind::Spatial,
                    0.0,
                ));
            }
        }
    }
    for (i, a) in scene.colliders.iter().enumerate() {
        for b in scene.colliders.iter().skip(i + 1) {
            if a.entity == b.entity || a.is_sensor || b.is_sensor || a.is_room || b.is_room {
                continue;
            }
            // Avoid static wall-wall adjacency noise; require at least one non-occluder actor.
            if a.is_occluder && b.is_occluder {
                continue;
            }
            if !scene.node_set.contains(&a.entity) || !scene.node_set.contains(&b.entity) {
                continue;
            }
            if a.shape.overlaps(a.cx, a.cy, b.shape, b.cx, b.cy) {
                let (from, to) = if a.entity < b.entity {
                    (a.entity, b.entity)
                } else {
                    (b.entity, a.entity)
                };
                edges.push(WorldGraphEdge::new(
                    from,
                    to,
                    WorldGraphEdgeKind::Spatial,
                    0.0,
                ));
            }
        }
    }
    edges
}

/// Builds `Proximity` edges: nearest neighbors per node, emitted once from min to max id.
pub(crate) fn build_proximity_edges(
    scene: &SceneData,
    config: &SemanticWorldGraphConfig,
) -> Vec<WorldGraphEdge> {
    let radius = sanitize_radius(config.proximity_radius);
    if radius <= 0.0 || config.max_proximity_neighbors == 0 {
        return Vec::new();
    }
    let mut pairs: BTreeMap<(EntityId, EntityId), f32> = BTreeMap::new();
    for (i, a) in scene.nodes.iter().enumerate() {
        let mut near: Vec<(u32, EntityId, f32)> = Vec::new();
        for (j, b) in scene.nodes.iter().enumerate() {
            if i == j {
                continue;
            }
            let dist = canonicalize_f32(hypot_f32(b.x - a.x, b.y - a.y));
            if dist.is_finite() && dist <= radius {
                near.push((dist.to_bits(), b.entity, dist));
            }
        }
        near.sort_by_key(|(bits, entity, _)| (*bits, *entity));
        near.truncate(config.max_proximity_neighbors);
        for (_, other, dist) in near {
            let key = if a.entity < other {
                (a.entity, other)
            } else {
                (other, a.entity)
            };
            pairs.entry(key).or_insert(dist);
        }
    }
    pairs
        .into_iter()
        .map(|((from, to), distance)| {
            WorldGraphEdge::new(from, to, WorldGraphEdgeKind::Proximity, distance)
        })
        .collect()
}
