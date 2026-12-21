//! Backend-agnostic Y-down `DrawList` IR shared by Tier-1 (`tiny-skia`) and Tier-2 (`wgpu`).

use aetheria_ecs::{EntityId, World};
use aetheria_math::canonicalize_f32;
use aetheria_sim::InvariantViolation;
use aetheria_spec::CompiledLevel;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Straight-alpha RGBA8 color.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Rgba8 {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`).
    pub a: u8,
}

impl Rgba8 {
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);
    /// Opaque black.
    pub const BLACK: Self = Self::new(0, 0, 0, 255);
    /// Opaque white.
    pub const WHITE: Self = Self::new(255, 255, 255, 255);
    /// Default slate background.
    pub const BG_SLATE: Self = Self::new(15, 23, 42, 255);
    /// Solid wall tile color.
    pub const WALL: Self = Self::new(51, 65, 85, 255);
    /// Floor tile color.
    pub const FLOOR: Self = Self::new(30, 41, 59, 255);
    /// Door tile/entity color.
    pub const DOOR: Self = Self::new(217, 119, 6, 255);
    /// Hazard tile color.
    pub const HAZARD: Self = Self::new(185, 28, 28, 255);
    /// Player silhouette color.
    pub const PLAYER: Self = Self::new(56, 189, 248, 255);
    /// Enemy silhouette color.
    pub const ENEMY: Self = Self::new(244, 63, 94, 255);
    /// Projectile silhouette color.
    pub const PROJECTILE: Self = Self::new(250, 204, 21, 255);
    /// Pickup/key silhouette color.
    pub const PICKUP: Self = Self::new(74, 222, 128, 255);
    /// Neutral prop/crate silhouette color.
    pub const PROP: Self = Self::new(148, 163, 184, 255);
    /// Active hitbox overlay color (crimson).
    pub const HITBOX: Self = Self::new(239, 68, 68, 220);
    /// Vulnerable hurtbox overlay color (cyan).
    pub const HURTBOX: Self = Self::new(34, 211, 238, 200);
    /// Velocity arrow color.
    pub const VELOCITY: Self = Self::new(253, 224, 71, 255);
    /// Invariant violation highlight color.
    pub const VIOLATION: Self = Self::new(255, 0, 128, 255);
    /// Navgrid walkable tint.
    pub const NAV_WALKABLE: Self = Self::new(34, 197, 94, 48);
    /// Navgrid blocked tint.
    pub const NAV_BLOCKED: Self = Self::new(239, 68, 68, 56);

    /// Creates a new straight-alpha RGBA8 color.
    #[inline]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Returns a copy with alpha replaced.
    #[inline]
    pub const fn with_alpha(self, a: u8) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a,
        }
    }
}

/// Axis-aligned rectangle in Y-down world space (`+X` East, `+Y` South).
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RectF32 {
    /// Left X coordinate.
    pub x: f32,
    /// Top Y coordinate.
    pub y: f32,
    /// Width in world units.
    pub w: f32,
    /// Height in world units.
    pub h: f32,
}

impl RectF32 {
    /// Constructs a rectangle with signed-zero-normalized coordinates.
    #[inline]
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            x: canonicalize_f32(x),
            y: canonicalize_f32(y),
            w: canonicalize_f32(w),
            h: canonicalize_f32(h),
        }
    }

    /// Constructs a rectangle from `(min_x, min_y, max_x, max_y)`.
    #[inline]
    pub fn from_bounds(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> Self {
        Self::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    /// Returns the rectangle center `(cx, cy)`.
    #[inline]
    pub fn center(self) -> (f32, f32) {
        (
            canonicalize_f32(self.x + self.w * 0.5),
            canonicalize_f32(self.y + self.h * 0.5),
        )
    }

    /// Returns `true` if all components are finite.
    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.w.is_finite() && self.h.is_finite()
    }

    /// Returns a copy with `-0.0` normalized to `+0.0`.
    #[inline]
    pub fn canonicalized(self) -> Self {
        Self::new(self.x, self.y, self.w, self.h)
    }
}

/// Toggleable semantic overlay layer bitflags (ADR-0005 §4).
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
pub struct LayerMask(pub u32);

impl LayerMask {
    /// Floor, walls, hazards, doors.
    pub const TILES: Self = Self(1 << 0);
    /// Entity silhouettes / sprites.
    pub const SPRITES: Self = Self(1 << 1);
    /// Active attack / projectile hitboxes.
    pub const HITBOXES: Self = Self(1 << 2);
    /// Vulnerable body hurtboxes.
    pub const HURTBOXES: Self = Self(1 << 3);
    /// Scaled velocity / knockback vectors.
    pub const VELOCITIES: Self = Self(1 << 4);
    /// Walkable vs blocked tile navigation tint.
    pub const NAVGRID: Self = Self(1 << 5);
    /// Compact `e<index>` entity ID labels.
    pub const IDS: Self = Self(1 << 6);
    /// Double-ring highlights around entities failing invariants.
    pub const VIOLATIONS: Self = Self(1 << 7);

    /// Standard debug overlay set (all except `NAVGRID`).
    pub const DEFAULT_DEBUG: Self = Self(
        Self::TILES.0
            | Self::SPRITES.0
            | Self::HITBOXES.0
            | Self::HURTBOXES.0
            | Self::VELOCITIES.0
            | Self::IDS.0
            | Self::VIOLATIONS.0,
    );

    /// All defined semantic layers enabled.
    pub const ALL: Self = Self(Self::DEFAULT_DEBUG.0 | Self::NAVGRID.0);

    /// Empty mask.
    #[inline]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Returns `true` when all bits in `flag` are set.
    #[inline]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Returns the union of `self` and `other`.
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns a copy with `flag` enabled.
    #[inline]
    pub const fn with(self, flag: Self) -> Self {
        Self(self.0 | flag.0)
    }

    /// Returns a copy with `flag` cleared.
    #[inline]
    pub const fn without(self, flag: Self) -> Self {
        Self(self.0 & !flag.0)
    }
}

/// Ordered rendering layer inside a [`DrawList`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum DrawLayer {
    /// Static level tile geometry.
    Tiles = 0,
    /// Navigation / walkability tint overlay.
    NavGrid = 1,
    /// Entity silhouettes or sprites.
    Sprites = 2,
    /// Vulnerable body hurtboxes.
    Hurtboxes = 3,
    /// Active attack / projectile hitboxes.
    Hitboxes = 4,
    /// Scaled velocity vectors.
    Velocities = 5,
    /// Invariant violation highlight rings.
    Violations = 6,
    /// Entity ID labels and text tags.
    Ids = 7,
}

/// Backend-agnostic drawing primitive (Y-down world coordinates, externally tagged).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum DrawShape {
    /// Filled axis-aligned rectangle.
    FillRect {
        /// Rectangle bounds in world space.
        rect: RectF32,
        /// Fill color.
        color: Rgba8,
    },
    /// Stroked axis-aligned rectangle outline.
    StrokeRect {
        /// Rectangle bounds in world space.
        rect: RectF32,
        /// Stroke color.
        color: Rgba8,
        /// Stroke width in world units.
        width: f32,
    },
    /// Filled circle.
    FillCircle {
        /// Center X coordinate.
        cx: f32,
        /// Center Y coordinate.
        cy: f32,
        /// Radius in world units.
        radius: f32,
        /// Fill color.
        color: Rgba8,
    },
    /// Stroked circle outline.
    StrokeCircle {
        /// Center X coordinate.
        cx: f32,
        /// Center Y coordinate.
        cy: f32,
        /// Radius in world units.
        radius: f32,
        /// Stroke color.
        color: Rgba8,
        /// Stroke width in world units.
        width: f32,
    },
    /// Line segment.
    Line {
        /// Start X coordinate.
        x0: f32,
        /// Start Y coordinate.
        y0: f32,
        /// End X coordinate.
        x1: f32,
        /// End Y coordinate.
        y1: f32,
        /// Stroke color.
        color: Rgba8,
        /// Stroke width in world units.
        width: f32,
    },
    /// Directed arrow segment from `(x0, y0)` to `(x1, y1)`.
    Arrow {
        /// Tail X coordinate.
        x0: f32,
        /// Tail Y coordinate.
        y0: f32,
        /// Tip X coordinate.
        x1: f32,
        /// Tip Y coordinate.
        y1: f32,
        /// Arrow color.
        color: Rgba8,
        /// Line width in world units.
        width: f32,
    },
    /// Integer-aligned bitmap label anchored at `(x, y)` in world space.
    Label {
        /// Anchor X coordinate.
        x: f32,
        /// Anchor Y coordinate.
        y: f32,
        /// ASCII label text.
        text: String,
        /// Foreground text color.
        color: Rgba8,
        /// Optional opaque/translucent background pill.
        bg: Option<Rgba8>,
    },
}

/// Sorted drawing command inside a [`DrawList`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrawCmd {
    /// Semantic layer.
    pub layer: DrawLayer,
    /// Fine ordering inside the layer.
    pub z_order: i32,
    /// Optional owning entity ID for deterministic tie-breaking and correlation.
    pub entity_id: Option<EntityId>,
    /// Monotonic command sequence number.
    pub seq: u64,
    /// Drawing primitive payload.
    pub shape: DrawShape,
}

impl DrawCmd {
    /// Canonical deterministic sort key `(layer, z_order, entity_id, seq)`.
    #[inline]
    pub fn sort_key(&self) -> (DrawLayer, i32, Option<EntityId>, u64) {
        (self.layer, self.z_order, self.entity_id, self.seq)
    }
}

/// Semantic color legend entry explaining rendered overlays.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LegendEntry {
    /// Short label (e.g., `"player"`).
    pub label: String,
    /// Swatch color.
    pub color: Rgba8,
    /// Semantic meaning description.
    pub meaning: String,
}

/// Complete immutable `DrawList` IR consumed by both Tier-1 and Tier-2 renderers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrawList {
    /// World-space Y-down viewport bounds.
    pub viewport: RectF32,
    /// Background clear color.
    pub background: Rgba8,
    /// Deterministically sorted drawing commands.
    pub commands: Vec<DrawCmd>,
    /// Legend describing colors and overlays.
    pub legend: Vec<LegendEntry>,
}

impl DrawList {
    /// Sorts `commands` canonically by `(layer, z_order, entity_id, seq)`.
    pub fn sort_canonical(&mut self) {
        self.commands.sort_by_key(DrawCmd::sort_key);
    }
}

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
