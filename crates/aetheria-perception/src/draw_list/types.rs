use aetheria_ecs::EntityId;
use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
