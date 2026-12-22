//! Deterministic combat core: hitbox/hurtbox overlap & swept AABB queries,
//! fixed-point basis-point (`_bp`) damage resolution, hitstop ticks, invulnerability
//! frames, and projectile TTL / bounce / pierce stepping.

use std::collections::BTreeSet;

use aetheria_ecs::EntityId;
use aetheria_math::{DT_SECS, Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, ensure_non_negative};

/// Percentage multiplier identity scale (`10_000 = 100.00% = 1.0x`).
///
/// Distinct from `aetheria_math::BP_SCALE` (`100 = 1.00` fixed-point value scale).
pub const MULT_SCALE_BP: i64 = 10_000;

/// Configuration defaults for combat core rules.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CombatCoreConfig {
    /// Default hitstop ticks triggered on impactful non-lethal hits.
    pub default_hitstop_ticks: u32,
    /// Default hurt invulnerability ticks granted after taking damage.
    pub default_hurt_invuln_ticks: u32,
    /// Minimum damage (in `_bp`) applied when an attack hits a target with high armor.
    pub min_damage_bp: i64,
    /// Default projectile TTL in ticks if unspecified.
    pub default_projectile_ttl_ticks: u32,
}

impl Default for CombatCoreConfig {
    fn default() -> Self {
        Self {
            default_hitstop_ticks: 2,
            default_hurt_invuln_ticks: 30,
            min_damage_bp: 1,
            default_projectile_ttl_ticks: 90,
        }
    }
}

impl CombatCoreConfig {
    /// Validates combat defaults.
    pub fn validate(&self) -> Result<(), GameplayError> {
        if self.min_damage_bp < 0 {
            return Err(GameplayError::InvalidConfig {
                field: "combat.min_damage_bp".to_string(),
                reason: "must be >= 0".to_string(),
            });
        }
        Ok(())
    }
}

/// Axis-aligned 2D bounding box in Y-down world coordinates.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Aabb2D {
    /// Minimum X edge.
    pub min_x: f32,
    /// Minimum Y edge.
    pub min_y: f32,
    /// Maximum X edge.
    pub max_x: f32,
    /// Maximum Y edge.
    pub max_y: f32,
}

impl Aabb2D {
    /// Constructs a canonicalized AABB from center and half-extents.
    #[must_use]
    pub fn from_center(center: Vec2, half_w: f32, half_h: f32) -> Self {
        let hw = half_w.abs();
        let hh = half_h.abs();
        Self {
            min_x: canonicalize_f32(center.x - hw),
            min_y: canonicalize_f32(center.y - hh),
            max_x: canonicalize_f32(center.x + hw),
            max_y: canonicalize_f32(center.y + hh),
        }
    }

    /// Center point of the AABB.
    #[must_use]
    pub fn center(&self) -> Vec2 {
        Vec2::new(
            (self.min_x + self.max_x) * 0.5,
            (self.min_y + self.max_y) * 0.5,
        )
        .canonicalized()
    }

    /// Width along X.
    #[must_use]
    pub fn width(&self) -> f32 {
        canonicalize_f32((self.max_x - self.min_x).max(0.0))
    }

    /// Height along Y.
    #[must_use]
    pub fn height(&self) -> f32 {
        canonicalize_f32((self.max_y - self.min_y).max(0.0))
    }

    /// Returns `true` when `self` and `other` overlap (strict interior intersection).
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.min_x < other.max_x
            && self.max_x > other.min_x
            && self.min_y < other.max_y
            && self.max_y > other.min_y
    }

    /// Normalizes signed zeros.
    pub fn canonicalize(&mut self) {
        self.min_x = canonicalize_f32(self.min_x);
        self.min_y = canonicalize_f32(self.min_y);
        self.max_x = canonicalize_f32(self.max_x);
        self.max_y = canonicalize_f32(self.max_y);
    }
}

/// Result of a swept AABB cast against a stationary AABB.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SweepHit {
    /// Normalized time of impact in `0.0..=1.0`.
    pub toi: f32,
    /// Surface normal pointing outward from the stationary target toward the moving box.
    pub normal: Vec2,
}

/// Tests static overlap between two AABBs.
#[inline]
#[must_use]
pub fn overlap_aabb_2d(a: &Aabb2D, b: &Aabb2D) -> bool {
    a.overlaps(b)
}

/// Sweeps `moving` by displacement `delta` against `target` using the slab method.
///
/// Returns `Some(SweepHit)` with normalized `toi` in `[0.0, 1.0]` if a hit occurs.
#[must_use]
pub fn sweep_aabb_2d(moving: &Aabb2D, delta: Vec2, target: &Aabb2D) -> Option<SweepHit> {
    if !delta.is_finite() {
        return None;
    }
    if moving.overlaps(target) {
        return Some(SweepHit {
            toi: 0.0,
            normal: Vec2::ZERO,
        });
    }

    // Minkowski expansion of target by moving's half-extents.
    let mh_w = moving.width() * 0.5;
    let mh_h = moving.height() * 0.5;
    let exp_min_x = target.min_x - mh_w;
    let exp_max_x = target.max_x + mh_w;
    let exp_min_y = target.min_y - mh_h;
    let exp_max_y = target.max_y + mh_h;

    let origin = moving.center();

    let (tx_entry, tx_exit, nx) = if delta.x == 0.0 {
        if origin.x <= exp_min_x || origin.x >= exp_max_x {
            return None;
        }
        (f32::NEG_INFINITY, f32::INFINITY, 0.0)
    } else if delta.x > 0.0 {
        (
            (exp_min_x - origin.x) / delta.x,
            (exp_max_x - origin.x) / delta.x,
            -1.0,
        )
    } else {
        (
            (exp_max_x - origin.x) / delta.x,
            (exp_min_x - origin.x) / delta.x,
            1.0,
        )
    };

    let (ty_entry, ty_exit, ny) = if delta.y == 0.0 {
        if origin.y <= exp_min_y || origin.y >= exp_max_y {
            return None;
        }
        (f32::NEG_INFINITY, f32::INFINITY, 0.0)
    } else if delta.y > 0.0 {
        (
            (exp_min_y - origin.y) / delta.y,
            (exp_max_y - origin.y) / delta.y,
            -1.0,
        )
    } else {
        (
            (exp_max_y - origin.y) / delta.y,
            (exp_min_y - origin.y) / delta.y,
            1.0,
        )
    };

    let t_entry = tx_entry.max(ty_entry);
    let t_exit = tx_exit.min(ty_exit);

    if t_entry > t_exit || t_exit < 0.0 || t_entry > 1.0 {
        return None;
    }

    let toi = canonicalize_f32(t_entry.max(0.0));
    let normal = if tx_entry > ty_entry {
        Vec2::new(nx, 0.0)
    } else {
        Vec2::new(0.0, ny)
    }
    .canonicalized();

    Some(SweepHit { toi, normal })
}

/// Active offensive hitbox volume.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hitbox {
    /// Owning entity (ignored when self-hit is disallowed).
    pub owner: EntityId,
    /// Faction / team bitmask for friendly-fire filtering.
    pub team_mask: u32,
    /// World-space bounding box.
    pub bounds: Aabb2D,
    /// Base damage in basis points (`_bp`).
    pub damage_bp: i64,
    /// Knockback impulse applied on hit.
    pub knockback: Vec2,
    /// Hitstop ticks requested on connect.
    pub hitstop_ticks: u32,
}

/// Vulnerable hurtbox volume attached to a target entity.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hurtbox {
    /// Owning entity.
    pub owner: EntityId,
    /// Team membership bitmask.
    pub team_bit: u32,
    /// World-space bounding box.
    pub bounds: Aabb2D,
    /// Remaining invulnerability ticks (0 = vulnerable).
    pub invuln_ticks: u32,
}

/// Canonical match between an offensive hitbox and a vulnerable hurtbox.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HitboxOverlap {
    /// Attacking entity.
    pub attacker: EntityId,
    /// Defending entity.
    pub defender: EntityId,
    /// Normalized time of impact (`0.0` for static overlap).
    pub toi: f32,
    /// Contact normal.
    pub normal: Vec2,
    /// Base damage in `_bp`.
    pub damage_bp: i64,
    /// Knockback impulse.
    pub knockback: Vec2,
    /// Hitstop ticks requested.
    pub hitstop_ticks: u32,
}

/// Resolves all valid hitbox vs hurtbox hits in deterministic `(attacker, defender)` order.
///
/// Optionally sweeps each hitbox by its displacement from `hitbox_deltas`.
#[must_use]
pub fn resolve_hitbox_hurtbox_pairs(
    hitboxes: &[(Hitbox, Vec2)],
    hurtboxes: &[Hurtbox],
) -> Vec<HitboxOverlap> {
    let mut hits = Vec::new();
    for (hb, delta) in hitboxes {
        for hurt in hurtboxes {
            if hb.owner == hurt.owner || hurt.invuln_ticks > 0 {
                continue;
            }
            if (hb.team_mask & hurt.team_bit) == 0 {
                continue;
            }
            let maybe_hit = if delta.x != 0.0 || delta.y != 0.0 {
                sweep_aabb_2d(&hb.bounds, *delta, &hurt.bounds)
            } else if hb.bounds.overlaps(&hurt.bounds) {
                Some(SweepHit {
                    toi: 0.0,
                    normal: Vec2::ZERO,
                })
            } else {
                None
            };
            if let Some(hit) = maybe_hit {
                hits.push(HitboxOverlap {
                    attacker: hb.owner,
                    defender: hurt.owner,
                    toi: hit.toi,
                    normal: hit.normal,
                    damage_bp: hb.damage_bp,
                    knockback: hb.knockback.canonicalized(),
                    hitstop_ticks: hb.hitstop_ticks,
                });
            }
        }
    }
    hits.sort_by_key(|a| (a.attacker, a.defender));
    hits
}

/// Input parameters for basis-point damage calculation.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DamageSpec {
    /// Raw incoming damage in basis points (`>= 0`).
    pub raw_damage_bp: i64,
    /// Outgoing damage multiplier in basis points (`10_000` = `1.0x`).
    pub attacker_mult_bp: i64,
    /// Incoming damage multiplier in basis points (`10_000` = `1.0x`).
    pub defender_taken_mult_bp: i64,
    /// Flat armor mitigation subtracted after multipliers (in `_bp`).
    pub flat_armor_bp: i64,
    /// Minimum damage floor when `raw_damage_bp > 0`.
    pub min_damage_bp: i64,
    /// Invulnerability frames granted on hit.
    pub grant_invuln_ticks: u32,
    /// Hitstop ticks requested on connect.
    pub hitstop_ticks: u32,
}

impl DamageSpec {
    /// Creates a simple unmodified damage spec.
    #[must_use]
    pub const fn simple(raw_damage_bp: i64, grant_invuln_ticks: u32, hitstop_ticks: u32) -> Self {
        Self {
            raw_damage_bp,
            attacker_mult_bp: MULT_SCALE_BP,
            defender_taken_mult_bp: MULT_SCALE_BP,
            flat_armor_bp: 0,
            min_damage_bp: 1,
            grant_invuln_ticks,
            hitstop_ticks,
        }
    }
}

/// Outcome of applying [`DamageSpec`] against an actor's HP and invulnerability state.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DamageResult {
    /// `true` when damage was actually applied (not blocked by i-frames or zero raw).
    pub applied: bool,
    /// Final damage deducted in `_bp`.
    pub damage_dealt_bp: i64,
    /// Resulting HP clamped to `0..=max_hp_bp`.
    pub new_hp_bp: i64,
    /// Resulting invulnerability ticks.
    pub new_invuln_ticks: u32,
    /// `true` if HP dropped to `0` on this hit.
    pub killed: bool,
    /// Hitstop ticks requested (`0` if not applied).
    pub hitstop_ticks: u32,
}

/// Deterministic basis-point damage resolver honoring i-frames and mitigation.
#[must_use]
pub fn apply_damage_bp(
    current_hp_bp: i64,
    max_hp_bp: i64,
    current_invuln_ticks: u32,
    spec: &DamageSpec,
) -> DamageResult {
    let clamped_hp = current_hp_bp.clamp(0, max_hp_bp.max(0));
    if current_invuln_ticks > 0 || spec.raw_damage_bp <= 0 || clamped_hp == 0 {
        return DamageResult {
            applied: false,
            damage_dealt_bp: 0,
            new_hp_bp: clamped_hp,
            new_invuln_ticks: current_invuln_ticks,
            killed: false,
            hitstop_ticks: 0,
        };
    }

    let scaled = (spec.raw_damage_bp as i128)
        .saturating_mul(spec.attacker_mult_bp.max(0) as i128)
        .saturating_div(MULT_SCALE_BP as i128)
        .saturating_mul(spec.defender_taken_mult_bp.max(0) as i128)
        .saturating_div(MULT_SCALE_BP as i128);
    let mitigated = (scaled as i64).saturating_sub(spec.flat_armor_bp.max(0));
    let final_dmg = mitigated.max(spec.min_damage_bp.max(0));
    let new_hp = (clamped_hp - final_dmg).max(0);
    let killed = new_hp == 0;

    DamageResult {
        applied: true,
        damage_dealt_bp: final_dmg,
        new_hp_bp: new_hp,
        new_invuln_ticks: current_invuln_ticks.max(spec.grant_invuln_ticks),
        killed,
        hitstop_ticks: spec.hitstop_ticks,
    }
}

/// Authoritative hitstop freeze-frame tracker (`postcard`-compatible).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HitstopState {
    /// Remaining frozen ticks.
    pub remaining_ticks: u32,
}

impl HitstopState {
    /// Triggers hitstop for at least `ticks` ticks (takes max with remaining).
    pub fn trigger(&mut self, ticks: u32) {
        self.remaining_ticks = self.remaining_ticks.max(ticks);
    }

    /// Consumes one hitstop tick and returns `true` if the simulation should freeze this tick.
    pub fn tick_down(&mut self) -> bool {
        if self.remaining_ticks > 0 {
            self.remaining_ticks -= 1;
            true
        } else {
            false
        }
    }

    /// Returns `true` when hitstop is currently active.
    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.remaining_ticks > 0
    }
}

/// Static projectile behavior configuration.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectileConfig {
    /// Initial lifetime in simulation ticks.
    pub ttl_ticks: u32,
    /// Number of wall bounces permitted before expiring.
    pub max_bounces: u8,
    /// Restitution factor applied on wall bounce (`0.0..=1.0+`).
    pub bounce_restitution: f32,
    /// Number of entity hits permitted before expiring.
    pub max_pierce: u8,
    /// Damage dealt per hit in `_bp`.
    pub damage_bp: i64,
}

impl ProjectileConfig {
    /// Validates projectile config fields.
    pub fn validate(&self) -> Result<(), GameplayError> {
        ensure_non_negative(self.bounce_restitution, "projectile.bounce_restitution")?;
        if self.damage_bp < 0 {
            return Err(GameplayError::InvalidConfig {
                field: "projectile.damage_bp".to_string(),
                reason: "must be >= 0".to_string(),
            });
        }
        Ok(())
    }
}

/// Active projectile runtime state (`postcard`-compatible).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectileState {
    /// Entity that spawned this projectile.
    pub owner: EntityId,
    /// Current world position.
    pub position: Vec2,
    /// Current linear velocity.
    pub velocity: Vec2,
    /// Remaining lifetime in ticks.
    pub ttl_ticks: u32,
    /// Remaining wall bounces.
    pub bounces_left: u8,
    /// Remaining piercing entity hits.
    pub pierce_left: u8,
    /// Damage dealt per hit in `_bp`.
    pub damage_bp: i64,
    /// Already-hit entities so piercing projectiles do not double-hit every tick.
    pub hit_entities: BTreeSet<EntityId>,
}

impl ProjectileState {
    /// Creates a new active projectile from `cfg`.
    #[must_use]
    pub fn new(owner: EntityId, position: Vec2, velocity: Vec2, cfg: &ProjectileConfig) -> Self {
        Self {
            owner,
            position: position.canonicalized(),
            velocity: velocity.canonicalized(),
            ttl_ticks: cfg.ttl_ticks,
            bounces_left: cfg.max_bounces,
            pierce_left: cfg.max_pierce,
            damage_bp: cfg.damage_bp,
            hit_entities: BTreeSet::new(),
        }
    }

    /// Normalizes signed zeros.
    pub fn canonicalize(&mut self) {
        self.position = self.position.canonicalized();
        self.velocity = self.velocity.canonicalized();
    }
}

/// Event outcome from stepping a projectile or notifying it of a collision.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum ProjectileStepOutcome {
    /// Projectile remains alive.
    Alive,
    /// Projectile bounced off a solid surface.
    Bounced,
    /// Projectile pierced an entity and remains alive.
    Pierced,
    /// Projectile should be despawned (TTL expired, out of bounces, or out of pierce).
    Expired,
}

/// Advances projectile position and decrements TTL by one fixed tick.
pub fn step_projectile(proj: &mut ProjectileState, dt_secs: f32) -> ProjectileStepOutcome {
    if proj.ttl_ticks == 0 {
        return ProjectileStepOutcome::Expired;
    }
    let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
        dt_secs
    } else {
        DT_SECS
    };
    proj.position = Vec2::new(
        proj.position.x + proj.velocity.x * dt,
        proj.position.y + proj.velocity.y * dt,
    )
    .canonicalized();
    proj.ttl_ticks = proj.ttl_ticks.saturating_sub(1);
    if proj.ttl_ticks == 0 {
        ProjectileStepOutcome::Expired
    } else {
        ProjectileStepOutcome::Alive
    }
}

/// Handles a solid wall collision on a projectile (bounces if `bounces_left > 0`, else expires).
pub fn projectile_on_wall_hit(
    proj: &mut ProjectileState,
    normal: Vec2,
    restitution: f32,
) -> ProjectileStepOutcome {
    if proj.bounces_left == 0 {
        return ProjectileStepOutcome::Expired;
    }
    let Some(n) = normal.try_normalize() else {
        return ProjectileStepOutcome::Expired;
    };
    let rest = if restitution.is_finite() && restitution >= 0.0 {
        restitution
    } else {
        1.0
    };
    let vn = proj.velocity.dot(n);
    if vn < 0.0 {
        let scale = (1.0 + rest) * vn;
        proj.velocity =
            Vec2::new(proj.velocity.x - scale * n.x, proj.velocity.y - scale * n.y).canonicalized();
    }
    proj.bounces_left = proj.bounces_left.saturating_sub(1);
    ProjectileStepOutcome::Bounced
}

/// Handles hitting a vulnerable entity (records hit, consumes pierce or expires).
///
/// Returns `(outcome, should_apply_damage)`.
pub fn projectile_on_entity_hit(
    proj: &mut ProjectileState,
    target: EntityId,
) -> (ProjectileStepOutcome, bool) {
    if target == proj.owner || proj.hit_entities.contains(&target) {
        return (ProjectileStepOutcome::Alive, false);
    }
    proj.hit_entities.insert(target);
    if proj.pierce_left > 0 {
        proj.pierce_left -= 1;
        (ProjectileStepOutcome::Pierced, true)
    } else {
        (ProjectileStepOutcome::Expired, true)
    }
}
