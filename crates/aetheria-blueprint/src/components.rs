//! Canonical 16 ECS components for `aetheria-blueprint` (`docs/specs/blueprint-roguelike.md` §3).
//!
//! All components are strictly `postcard`-compatible (flat structs and externally
//! tagged enums; zero `#[serde(flatten)]`, zero untagged/internally-tagged enums)
//! and normalize signed zero (`-0.0` -> `+0.0`) inside [`Component::canonicalize`].

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{Component, EntityId, SchemaRegistry, World};
use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Collision primitive kind for [`Collider2D`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ColliderShapeKind {
    /// Circle shape defined by `radius`.
    Circle,
    /// Axis-aligned rectangle defined by `half_width` and `half_height`.
    Cuboid,
}

/// `core.transform2d` — Y-down 2D world pose (`1 tile = 16.0` world units).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transform2D {
    /// X coordinate (East is `+X`).
    pub x: f32,
    /// Y coordinate (South is `+Y`).
    pub y: f32,
    /// Clockwise rotation in radians (`0.0` faces `+X`).
    pub rot: f32,
}

impl Transform2D {
    /// Constructs a canonicalized transform.
    #[must_use]
    pub const fn new(x: f32, y: f32, rot: f32) -> Self {
        Self { x, y, rot }
    }
}

impl Component for Transform2D {
    const NAME: &'static str = "core.transform2d";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
        self.rot = canonicalize_f32(self.rot);
    }
}

/// `core.velocity` — Y-down 2D linear velocity in world units per second.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Velocity {
    /// X velocity component.
    pub vx: f32,
    /// Y velocity component.
    pub vy: f32,
}

impl Velocity {
    /// Zero velocity constant.
    pub const ZERO: Self = Self { vx: 0.0, vy: 0.0 };

    /// Constructs a velocity vector.
    #[must_use]
    pub const fn new(vx: f32, vy: f32) -> Self {
        Self { vx, vy }
    }
}

impl Component for Velocity {
    const NAME: &'static str = "core.velocity";

    fn canonicalize(&mut self) {
        self.vx = canonicalize_f32(self.vx);
        self.vy = canonicalize_f32(self.vy);
    }
}

/// `core.collider2d` — collision shape and layer/mask metadata.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Collider2D {
    /// Shape primitive (`circle` or `cuboid`).
    pub shape: ColliderShapeKind,
    /// Circle radius (unused for cuboids).
    pub radius: f32,
    /// Cuboid half-width (unused for circles).
    pub half_width: f32,
    /// Cuboid half-height (unused for circles).
    pub half_height: f32,
    /// Logical collision layer name.
    pub layer: String,
    /// Target collision layers interacted with.
    pub mask: Vec<String>,
    /// True when this collider acts as a non-solid trigger sensor.
    pub is_sensor: bool,
}

impl Component for Collider2D {
    const NAME: &'static str = "core.collider2d";

    fn canonicalize(&mut self) {
        self.radius = canonicalize_f32(self.radius);
        self.half_width = canonicalize_f32(self.half_width);
        self.half_height = canonicalize_f32(self.half_height);
    }
}

/// `core.tags` — deterministic sorted set of semantic entity tags.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tags(pub BTreeSet<String>);

impl Tags {
    /// Creates a tag set from string slice items.
    #[must_use]
    pub fn from_items<I, S>(items: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self(items.into_iter().map(Into::into).collect())
    }

    /// Returns `true` when `tag` is present.
    #[must_use]
    pub fn contains(&self, tag: &str) -> bool {
        self.0.contains(tag)
    }
}

impl Component for Tags {
    const NAME: &'static str = "core.tags";
}

/// `core.prefab_ref` — source prefab identifier for spawned entities.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrefabRef {
    /// Prefab ID matching `prefabs/*.toml`.
    pub prefab_id: String,
}

impl Component for PrefabRef {
    const NAME: &'static str = "core.prefab_ref";
}

/// `combat.health` — fixed-point basis-point health and invulnerability frames.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Health {
    /// Current HP in basis points (`0..=max_hp_bp`).
    pub hp_bp: i64,
    /// Maximum HP in basis points.
    pub max_hp_bp: i64,
    /// Remaining invulnerability ticks (i-frames).
    pub invuln_ticks: u32,
}

impl Health {
    /// Creates a full-health component.
    #[must_use]
    pub const fn full(max_hp_bp: i64) -> Self {
        Self {
            hp_bp: max_hp_bp,
            max_hp_bp,
            invuln_ticks: 0,
        }
    }
}

impl Component for Health {
    const NAME: &'static str = "combat.health";
}

/// `combat.stamina` — fixed-point stamina pool and per-tick regen.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stamina {
    /// Current stamina in basis points (`0..=max_stamina_bp`).
    pub stamina_bp: i64,
    /// Maximum stamina in basis points.
    pub max_stamina_bp: i64,
    /// Stamina regenerated each non-dash tick in basis points.
    pub regen_per_tick_bp: i64,
}

impl Component for Stamina {
    const NAME: &'static str = "combat.stamina";
}

/// `combat.weapon_loadout` — equipped weapon ID and burst counter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WeaponLoadout {
    /// Active weapon ID matching `tables/weapons.toml`.
    pub weapon_id: String,
    /// Remaining shots queued inside the active burst.
    pub burst_remaining: u8,
}

impl Component for WeaponLoadout {
    const NAME: &'static str = "combat.weapon_loadout";
}

/// `combat.cooldowns` — monotonic integer tick cooldown timers.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cooldowns {
    /// Remaining ticks until primary attack may fire again.
    pub primary_ticks: u32,
    /// Remaining ticks until secondary skill may fire again.
    pub secondary_ticks: u32,
    /// Remaining ticks until dash may activate again.
    pub dash_ticks: u32,
    /// Remaining ticks until the next projectile in an active burst.
    pub burst_ticks: u32,
}

impl Component for Cooldowns {
    const NAME: &'static str = "combat.cooldowns";
}

/// Single active status effect entry inside [`StatusEffects`].
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema)]
pub struct StatusInstance {
    /// Semantic status identifier (e.g., `"poison"`, `"slow"`, `"stagger"`).
    pub kind: String,
    /// Optional source entity that inflicted the status.
    pub source_entity: Option<EntityId>,
    /// Remaining duration in simulation ticks.
    pub remaining_ticks: u32,
    /// Fixed-point potency in basis points.
    pub potency_bp: i64,
}

/// `combat.status_effects` — canonically sorted active status effect instances.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusEffects {
    /// Sorted by `(kind, source_entity)`.
    pub instances: Vec<StatusInstance>,
}

impl StatusEffects {
    /// Sorts instances canonically by `(kind, source_entity)`.
    pub fn sort_canonical(&mut self) {
        self.instances
            .sort_by(|a, b| (&a.kind, a.source_entity).cmp(&(&b.kind, b.source_entity)));
    }
}

impl Component for StatusEffects {
    const NAME: &'static str = "combat.status_effects";
}

/// `combat.projectile` — authoritative projectile ownership, damage, and TTL.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Projectile {
    /// Entity that spawned this projectile.
    pub owner: EntityId,
    /// Damage dealt on hit in basis points.
    pub damage_bp: i64,
    /// Remaining lifetime in ticks before automatic despawn.
    pub ttl_ticks: u32,
    /// Remaining piercing hits before despawn.
    pub pierce_left: u8,
}

impl Component for Projectile {
    const NAME: &'static str = "combat.projectile";
}

/// `core.inventory` — player gold, keys, and consumable item counts.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Inventory {
    /// Gold balance in basis points (must remain `>= 0`).
    pub gold_bp: i64,
    /// Collected key IDs.
    pub keys: BTreeSet<String>,
    /// Stackable item counts keyed by item ID.
    pub items: BTreeMap<String, u32>,
}

impl Component for Inventory {
    const NAME: &'static str = "core.inventory";
}

/// Enemy AI state machine states (`docs/specs/blueprint-roguelike.md` §4).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum AiState {
    /// Standing still awaiting aggro or patrol timer.
    Idle,
    /// Drifting along deterministic patrol direction.
    Patrol,
    /// Moving toward target within aggro radius.
    Chase,
    /// Visible attack wind-up before executing attack.
    Telegraph,
    /// Executing melee lunge or projectile volley.
    Attack,
    /// Post-attack recovery window.
    Recover,
    /// Hit-reaction stagger.
    Stagger,
    /// Defeated (pending cleanup).
    Dead,
}

/// `ai.brain` — deterministic enemy AI state machine component.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AiBrain {
    /// Current AI state.
    pub state: AiState,
    /// Ticks remaining or elapsed in current state.
    pub state_ticks: u32,
    /// Current target entity, if acquired.
    pub target: Option<EntityId>,
}

impl Component for AiBrain {
    const NAME: &'static str = "ai.brain";
}

/// `world.door` — locked or exit door connecting rooms or levels.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Door {
    /// Stable door identifier.
    pub door_id: String,
    /// Optional key ID required to unlock the door.
    pub required_key: Option<String>,
    /// True once unlocked/opened.
    pub is_open: bool,
    /// Optional target level ID for level exits.
    pub target_level: Option<String>,
}

impl Component for Door {
    const NAME: &'static str = "world.door";
}

/// `world.key_item` — collectible key matching a [`Door::required_key`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyItem {
    /// Key identifier matched against locked doors.
    pub key_id: String,
}

impl Component for KeyItem {
    const NAME: &'static str = "world.key_item";
}

/// Room progression state machine states (`docs/specs/blueprint-roguelike.md` §4).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum RoomState {
    /// Player has not entered yet.
    Unvisited,
    /// Active combat encounter inside room.
    LockedCombat,
    /// All enemies in room defeated.
    Cleared,
    /// Room cleared and exit available.
    ExitOpen,
}

/// `world.room_bounds` — Y-down axis-aligned room volume and progression state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RoomBounds {
    /// Stable room identifier.
    pub room_id: String,
    /// Top-left X world coordinate.
    pub x: f32,
    /// Top-left Y world coordinate.
    pub y: f32,
    /// Room width in world units.
    pub w: f32,
    /// Room height in world units.
    pub h: f32,
    /// Current progression state.
    pub state: RoomState,
}

impl RoomBounds {
    /// Returns `true` when world point `(px, py)` falls within this room's rectangle.
    #[must_use]
    pub fn contains_point(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

impl Component for RoomBounds {
    const NAME: &'static str = "world.room_bounds";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
        self.w = canonicalize_f32(self.w);
        self.h = canonicalize_f32(self.h);
    }
}

/// Registers all 16 canonical blueprint components into `registry`.
pub fn register_blueprint_schema(registry: &mut SchemaRegistry) {
    registry.register::<Transform2D>();
    registry.register::<Velocity>();
    registry.register::<Collider2D>();
    registry.register::<Tags>();
    registry.register::<PrefabRef>();
    registry.register::<Health>();
    registry.register::<Stamina>();
    registry.register::<WeaponLoadout>();
    registry.register::<Cooldowns>();
    registry.register::<StatusEffects>();
    registry.register::<Projectile>();
    registry.register::<Inventory>();
    registry.register::<AiBrain>();
    registry.register::<Door>();
    registry.register::<KeyItem>();
    registry.register::<RoomBounds>();
}

/// Constructs a standalone [`SchemaRegistry`] containing all 16 canonical components.
#[must_use]
pub fn blueprint_schema_registry() -> SchemaRegistry {
    let mut registry = SchemaRegistry::new();
    register_blueprint_schema(&mut registry);
    registry
}

/// Registers all 16 canonical blueprint components into `world`.
pub fn register_blueprint_components(world: &mut World) {
    world.register::<Transform2D>();
    world.register::<Velocity>();
    world.register::<Collider2D>();
    world.register::<Tags>();
    world.register::<PrefabRef>();
    world.register::<Health>();
    world.register::<Stamina>();
    world.register::<WeaponLoadout>();
    world.register::<Cooldowns>();
    world.register::<StatusEffects>();
    world.register::<Projectile>();
    world.register::<Inventory>();
    world.register::<AiBrain>();
    world.register::<Door>();
    world.register::<KeyItem>();
    world.register::<RoomBounds>();
}
