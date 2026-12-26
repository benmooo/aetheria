use super::types::{
    DrawCmd, DrawLayer, DrawList, DrawShape, LayerMask, LegendEntry, RectF32, Rgba8,
};
use aetheria_ecs::{EntityId, World};
use aetheria_math::canonicalize_f32;
use aetheria_sim::InvariantViolation;
use aetheria_spec::CompiledLevel;
use serde_json::Value;

/// Helper reading an optional registered component as canonical JSON without failing.
pub(crate) fn read_component_json(world: &World, id: EntityId, name: &str) -> Option<Value> {
    world.registry().get_by_name(name)?;
    world.get_component_json(id, name).ok().flatten()
}

pub(crate) fn json_f32(value: &Value, key: &str) -> Option<f32> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .map(|v| canonicalize_f32(v as f32))
}

pub(crate) fn json_string_vec(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect(),
        Value::Object(map) => map
            .get("value")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn entity_primary_color(
    tags: &[String],
    prefab: Option<&str>,
    has_door: bool,
    has_key: bool,
) -> Rgba8 {
    if tags.iter().any(|t| t == "player") || prefab == Some("player") {
        Rgba8::PLAYER
    } else if tags.iter().any(|t| t == "projectile") {
        Rgba8::PROJECTILE
    } else if tags.iter().any(|t| t == "enemy") {
        Rgba8::ENEMY
    } else if has_key || tags.iter().any(|t| t == "pickup" || t == "key") {
        Rgba8::PICKUP
    } else if has_door || tags.iter().any(|t| t == "door") {
        Rgba8::DOOR
    } else {
        Rgba8::PROP
    }
}

/// Lowers an immutable [`World`] snapshot, optional [`CompiledLevel`], and active
/// [`InvariantViolation`]s into a canonically sorted [`DrawList`].
pub fn build_draw_list(
    world: &World,
    level: Option<&CompiledLevel>,
    violations: &[InvariantViolation],
    layer_mask: LayerMask,
    focus_viewport: Option<RectF32>,
) -> DrawList {
    let mut commands = Vec::new();
    let mut seq: u64 = 0;
    let mut next_seq = || {
        let s = seq;
        seq = seq.saturating_add(1);
        s
    };

    // Track entity IDs implicated in active violations.
    let mut violated_entities: std::collections::BTreeSet<EntityId> =
        std::collections::BTreeSet::new();
    for v in violations {
        for &eid in &v.entities {
            violated_entities.insert(eid);
        }
    }

    // 1. Tiles & NavGrid layers from compiled level.
    if let Some(lvl) = level {
        for row in 0..lvl.height {
            for col in 0..lvl.width {
                let Some(tag) = lvl.tile_at(col, row) else {
                    continue;
                };
                let (x0, y0, x1, y1) = lvl.tile_world_aabb(col, row);
                let rect = RectF32::from_bounds(x0, y0, x1, y1);
                let is_wall = tag.contains("wall");
                let is_door = tag.contains("door");
                let is_hazard = tag.contains("hazard") || tag.contains("spike");

                if layer_mask.contains(LayerMask::TILES) {
                    let color = if is_wall {
                        Rgba8::WALL
                    } else if is_door {
                        Rgba8::DOOR
                    } else if is_hazard {
                        Rgba8::HAZARD
                    } else {
                        Rgba8::FLOOR
                    };
                    commands.push(DrawCmd {
                        layer: DrawLayer::Tiles,
                        z_order: if is_wall { 1 } else { 0 },
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect { rect, color },
                    });
                }

                if layer_mask.contains(LayerMask::NAVGRID) {
                    commands.push(DrawCmd {
                        layer: DrawLayer::NavGrid,
                        z_order: 0,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect,
                            color: if is_wall {
                                Rgba8::NAV_BLOCKED
                            } else {
                                Rgba8::NAV_WALKABLE
                            },
                        },
                    });
                }
            }
        }
    }

    // 2. Inspect alive entities in canonical ascending EntityId order.
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for eid in world.alive_entities() {
        let Some(tf) = read_component_json(world, eid, "core.transform2d") else {
            continue;
        };
        let (Some(x), Some(y)) = (json_f32(&tf, "x"), json_f32(&tf, "y")) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() {
            continue;
        }

        min_x = min_x.min(x - 16.0);
        min_y = min_y.min(y - 16.0);
        max_x = max_x.max(x + 16.0);
        max_y = max_y.max(y + 16.0);

        let tags = read_component_json(world, eid, "core.tags")
            .map(|v| json_string_vec(&v))
            .unwrap_or_default();
        let prefab = read_component_json(world, eid, "core.prefab_ref").and_then(|v| {
            v.get("prefab_id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        });
        let has_door = read_component_json(world, eid, "world.door").is_some();
        let has_key = read_component_json(world, eid, "world.key_item").is_some();
        let is_projectile = read_component_json(world, eid, "combat.projectile").is_some()
            || tags.iter().any(|t| t == "projectile");
        let color = entity_primary_color(&tags, prefab.as_deref(), has_door, has_key);

        let collider = read_component_json(world, eid, "core.collider2d");
        let (col_radius, half_w, half_h) = if let Some(col_val) = &collider {
            let shape_kind = col_val.get("shape").and_then(Value::as_str);
            let r = json_f32(col_val, "radius").unwrap_or(6.0).max(1.0);
            let hw = json_f32(col_val, "half_width")
                .or_else(|| json_f32(col_val, "half_w"))
                .or_else(|| json_f32(col_val, "hx"));
            let hh = json_f32(col_val, "half_height")
                .or_else(|| json_f32(col_val, "half_h"))
                .or_else(|| json_f32(col_val, "hy"));
            let is_cuboid = match (shape_kind, hw, hh) {
                (Some("cuboid"), Some(w), Some(h)) | (None, Some(w), Some(h)) => w > 0.0 && h > 0.0,
                _ => false,
            };
            if is_cuboid {
                (r, hw, hh)
            } else {
                (r, None, None)
            }
        } else if is_projectile {
            (3.0, None, None)
        } else {
            (6.0, None, None)
        };

        if layer_mask.contains(LayerMask::SPRITES) {
            let shape = match (half_w, half_h) {
                (Some(hw), Some(hh)) => DrawShape::FillRect {
                    rect: RectF32::new(x - hw, y - hh, hw * 2.0, hh * 2.0),
                    color,
                },
                _ => DrawShape::FillCircle {
                    cx: x,
                    cy: y,
                    radius: col_radius,
                    color,
                },
            };
            commands.push(DrawCmd {
                layer: DrawLayer::Sprites,
                z_order: if is_projectile { 3 } else { 2 },
                entity_id: Some(eid),
                seq: next_seq(),
                shape,
            });
        }

        if is_projectile && layer_mask.contains(LayerMask::HITBOXES) {
            commands.push(DrawCmd {
                layer: DrawLayer::Hitboxes,
                z_order: 0,
                entity_id: Some(eid),
                seq: next_seq(),
                shape: DrawShape::StrokeCircle {
                    cx: x,
                    cy: y,
                    radius: col_radius + 1.0,
                    color: Rgba8::HITBOX,
                    width: 1.5,
                },
            });
        } else if !is_projectile && layer_mask.contains(LayerMask::HURTBOXES) {
            let shape = match (half_w, half_h) {
                (Some(hw), Some(hh)) => DrawShape::StrokeRect {
                    rect: RectF32::new(x - hw, y - hh, hw * 2.0, hh * 2.0),
                    color: Rgba8::HURTBOX,
                    width: 1.0,
                },
                _ => DrawShape::StrokeCircle {
                    cx: x,
                    cy: y,
                    radius: col_radius,
                    color: Rgba8::HURTBOX,
                    width: 1.0,
                },
            };
            commands.push(DrawCmd {
                layer: DrawLayer::Hurtboxes,
                z_order: 0,
                entity_id: Some(eid),
                seq: next_seq(),
                shape,
            });
        }

        if layer_mask.contains(LayerMask::VELOCITIES)
            && let Some(vel) = read_component_json(world, eid, "core.velocity")
            && let (Some(vx), Some(vy)) = (json_f32(&vel, "vx"), json_f32(&vel, "vy"))
            && vx.is_finite()
            && vy.is_finite()
            && (vx != 0.0 || vy != 0.0)
        {
            let scale = 0.25_f32;
            commands.push(DrawCmd {
                layer: DrawLayer::Velocities,
                z_order: 0,
                entity_id: Some(eid),
                seq: next_seq(),
                shape: DrawShape::Arrow {
                    x0: x,
                    y0: y,
                    x1: canonicalize_f32(x + vx * scale),
                    y1: canonicalize_f32(y + vy * scale),
                    color: Rgba8::VELOCITY,
                    width: 1.25,
                },
            });
        }

        if layer_mask.contains(LayerMask::VIOLATIONS) && violated_entities.contains(&eid) {
            commands.push(DrawCmd {
                layer: DrawLayer::Violations,
                z_order: 0,
                entity_id: Some(eid),
                seq: next_seq(),
                shape: DrawShape::StrokeCircle {
                    cx: x,
                    cy: y,
                    radius: col_radius + 4.0,
                    color: Rgba8::VIOLATION,
                    width: 2.0,
                },
            });
            commands.push(DrawCmd {
                layer: DrawLayer::Violations,
                z_order: 1,
                entity_id: Some(eid),
                seq: next_seq(),
                shape: DrawShape::StrokeCircle {
                    cx: x,
                    cy: y,
                    radius: col_radius + 7.5,
                    color: Rgba8::VIOLATION.with_alpha(180),
                    width: 1.25,
                },
            });
        }

        if layer_mask.contains(LayerMask::IDS) {
            commands.push(DrawCmd {
                layer: DrawLayer::Ids,
                z_order: 0,
                entity_id: Some(eid),
                seq: next_seq(),
                shape: DrawShape::Label {
                    x: canonicalize_f32(x + col_radius + 2.0),
                    y: canonicalize_f32(y - col_radius - 6.0),
                    text: eid.short_label(),
                    color: Rgba8::WHITE,
                    bg: Some(Rgba8::new(15, 23, 42, 200)),
                },
            });
        }
    }

    let viewport = if let Some(vp) = focus_viewport {
        vp.canonicalized()
    } else if let Some(lvl) = level {
        RectF32::new(
            0.0,
            0.0,
            (lvl.width * lvl.tile_size) as f32,
            (lvl.height * lvl.tile_size) as f32,
        )
    } else if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
        RectF32::from_bounds(min_x, min_y, max_x, max_y)
    } else {
        RectF32::new(0.0, 0.0, 256.0, 256.0)
    };

    let mut legend = vec![
        LegendEntry {
            label: "player".to_string(),
            color: Rgba8::PLAYER,
            meaning: "Active player entity".to_string(),
        },
        LegendEntry {
            label: "enemy".to_string(),
            color: Rgba8::ENEMY,
            meaning: "Hostile enemy actor".to_string(),
        },
        LegendEntry {
            label: "projectile".to_string(),
            color: Rgba8::PROJECTILE,
            meaning: "Active projectile".to_string(),
        },
        LegendEntry {
            label: "pickup".to_string(),
            color: Rgba8::PICKUP,
            meaning: "Key or consumable pickup".to_string(),
        },
        LegendEntry {
            label: "wall".to_string(),
            color: Rgba8::WALL,
            meaning: "Solid tile obstacle".to_string(),
        },
    ];
    if layer_mask.contains(LayerMask::HITBOXES) {
        legend.push(LegendEntry {
            label: "hitbox".to_string(),
            color: Rgba8::HITBOX,
            meaning: "Active attack/projectile hitbox".to_string(),
        });
    }
    if layer_mask.contains(LayerMask::HURTBOXES) {
        legend.push(LegendEntry {
            label: "hurtbox".to_string(),
            color: Rgba8::HURTBOX,
            meaning: "Vulnerable entity hurtbox".to_string(),
        });
    }
    if layer_mask.contains(LayerMask::VIOLATIONS) && !violated_entities.is_empty() {
        legend.push(LegendEntry {
            label: "violation".to_string(),
            color: Rgba8::VIOLATION,
            meaning: "Entity implicated in invariant violation".to_string(),
        });
    }

    let mut draw_list = DrawList {
        viewport,
        background: Rgba8::BG_SLATE,
        commands,
        legend,
    };
    draw_list.sort_canonical();
    draw_list
}
