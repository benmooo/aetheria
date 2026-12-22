//! Deterministic status effects: timed buffs/debuffs, periodic DoT/HoT ticks,
//! basis-point (`_bp`) stat modifiers, and explicit stacking policies.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::combat_core::MULT_SCALE_BP;
use crate::error::GameplayError;

/// Configuration defaults for status effects processing.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusEffectsConfig {
    /// Hard cap on distinct active status instances per entity.
    pub max_effects_per_entity: usize,
    /// Minimum multiplier clamp (`_bp`) for multiplicative stats (prevents zero/negative speeds).
    pub min_stat_mult_bp: i64,
    /// Maximum multiplier clamp (`_bp`) for multiplicative stats.
    pub max_stat_mult_bp: i64,
}

impl Default for StatusEffectsConfig {
    fn default() -> Self {
        Self {
            max_effects_per_entity: 32,
            min_stat_mult_bp: 1_000,
            max_stat_mult_bp: 40_000,
        }
    }
}

impl StatusEffectsConfig {
    /// Validates status effect bounds.
    pub fn validate(&self) -> Result<(), GameplayError> {
        if self.max_effects_per_entity == 0 {
            return Err(GameplayError::InvalidConfig {
                field: "status_effects.max_effects_per_entity".to_string(),
                reason: "must be > 0".to_string(),
            });
        }
        if self.min_stat_mult_bp < 0 || self.min_stat_mult_bp > self.max_stat_mult_bp {
            return Err(GameplayError::InvalidConfig {
                field: "status_effects.min_stat_mult_bp".to_string(),
                reason: "must satisfy 0 <= min <= max".to_string(),
            });
        }
        Ok(())
    }
}

/// Policy controlling how re-applying an existing status ID behaves.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum StackRule {
    /// Keep existing stacks and reset remaining duration to the new duration.
    Refresh,
    /// Extend remaining duration additively up to `max_duration_ticks`.
    ExtendDuration {
        /// Maximum cumulative duration in ticks.
        max_duration_ticks: u32,
    },
    /// Increment stack count up to `max_stacks` and refresh duration.
    Stack {
        /// Maximum stack count (`>= 1`).
        max_stacks: u8,
    },
    /// Replace the existing instance unconditionally.
    Replace,
    /// Ignore the new application while an instance is already active.
    Ignore,
}

/// Stat affected by a status modifier (all deltas are integer basis points `_bp`).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum StatModifierKind {
    /// Multiplicative delta to movement speed (`+2000` = `+20%`).
    MoveSpeedMultBp,
    /// Multiplicative delta to outgoing damage (`+2500` = `+25%`).
    DamageDealtMultBp,
    /// Multiplicative delta to incoming damage (`-2000` = `-20%`).
    DamageTakenMultBp,
    /// Additive flat armor mitigation in `_bp`.
    FlatArmorBp,
    /// Multiplicative delta to jump velocity (`+1500` = `+15%`).
    JumpMultBp,
    /// Multiplicative delta to gravity scale (`-3000` = `-30%`).
    GravityMultBp,
}

/// Declarative definition of a status effect.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusEffectDef {
    /// Stable status identifier (e.g., `"poison"`, `"haste"`, `"regen"`).
    pub id: String,
    /// Base duration in simulation ticks.
    pub duration_ticks: u32,
    /// Periodic tick interval for DoT/HoT (`0` disables periodic HP delta).
    pub interval_ticks: u32,
    /// HP change per periodic tick per stack in `_bp` (negative = DoT, positive = HoT).
    pub hp_delta_per_tick_bp: i64,
    /// Stacking behavior when re-applied.
    pub stack_rule: StackRule,
    /// Stat modifiers applied per stack (in `_bp`).
    pub modifiers: BTreeMap<StatModifierKind, i64>,
}

/// Active runtime status instance (`postcard`-compatible).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusInstance {
    /// Status identifier.
    pub id: String,
    /// Optional inflicting entity.
    pub source: Option<EntityId>,
    /// Remaining duration in simulation ticks.
    pub remaining_ticks: u32,
    /// Elapsed ticks since last periodic pulse.
    pub elapsed_ticks: u32,
    /// Periodic interval (`0` = no DoT/HoT).
    pub interval_ticks: u32,
    /// Per-stack HP delta emitted on each periodic interval (`< 0` DoT, `> 0` HoT).
    pub hp_delta_per_tick_bp: i64,
    /// Active stack count (`>= 1`).
    pub stacks: u8,
    /// Per-stack stat modifiers (`_bp`).
    pub modifiers: BTreeMap<StatModifierKind, i64>,
}

/// Per-entity collection of active statuses keyed canonically by status ID.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusContainer {
    /// Active status effects sorted deterministically by `id`.
    pub active: BTreeMap<String, StatusInstance>,
}

/// Aggregated stat modifiers evaluated from a [`StatusContainer`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatModifiers {
    /// Move speed multiplier in `_bp` (`10_000` = `1.0x`).
    pub move_speed_mult_bp: i64,
    /// Outgoing damage multiplier in `_bp` (`10_000` = `1.0x`).
    pub damage_dealt_mult_bp: i64,
    /// Incoming damage multiplier in `_bp` (`10_000` = `1.0x`).
    pub damage_taken_mult_bp: i64,
    /// Flat armor mitigation in `_bp`.
    pub flat_armor_bp: i64,
    /// Jump velocity multiplier in `_bp` (`10_000` = `1.0x`).
    pub jump_mult_bp: i64,
    /// Gravity multiplier in `_bp` (`10_000` = `1.0x`).
    pub gravity_mult_bp: i64,
}

impl Default for StatModifiers {
    fn default() -> Self {
        Self {
            move_speed_mult_bp: MULT_SCALE_BP,
            damage_dealt_mult_bp: MULT_SCALE_BP,
            damage_taken_mult_bp: MULT_SCALE_BP,
            flat_armor_bp: 0,
            jump_mult_bp: MULT_SCALE_BP,
            gravity_mult_bp: MULT_SCALE_BP,
        }
    }
}

/// Output emitted by [`tick_statuses`].
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusTickReport {
    /// Net HP delta across all periodic DoT/HoT pulses this tick (`_bp`).
    pub net_hp_delta_bp: i64,
    /// IDs of status effects that expired and were removed this tick (sorted).
    pub expired: Vec<String>,
    /// IDs of status effects that pulsed a DoT/HoT this tick (sorted).
    pub pulsed: Vec<String>,
}

/// Applies or stacks a status effect on `container` following `def.stack_rule`.
///
/// Returns `true` if the container was modified.
pub fn apply_status(
    cfg: &StatusEffectsConfig,
    container: &mut StatusContainer,
    def: &StatusEffectDef,
    source: Option<EntityId>,
) -> bool {
    if def.duration_ticks == 0 {
        return false;
    }
    if let Some(existing) = container.active.get_mut(&def.id) {
        match def.stack_rule {
            StackRule::Ignore => false,
            StackRule::Refresh => {
                existing.remaining_ticks = existing.remaining_ticks.max(def.duration_ticks);
                existing.source = source;
                true
            }
            StackRule::ExtendDuration { max_duration_ticks } => {
                existing.remaining_ticks = existing
                    .remaining_ticks
                    .saturating_add(def.duration_ticks)
                    .min(max_duration_ticks);
                existing.source = source;
                true
            }
            StackRule::Stack { max_stacks } => {
                let cap = max_stacks.max(1);
                existing.stacks = existing.stacks.saturating_add(1).min(cap);
                existing.remaining_ticks = existing.remaining_ticks.max(def.duration_ticks);
                existing.source = source;
                true
            }
            StackRule::Replace => {
                *existing = new_instance(def, source);
                true
            }
        }
    } else if container.active.len() < cfg.max_effects_per_entity {
        container
            .active
            .insert(def.id.clone(), new_instance(def, source));
        true
    } else {
        false
    }
}

/// Removes an active status effect by ID (returns `true` if present).
pub fn cleanse_status(container: &mut StatusContainer, id: &str) -> bool {
    container.active.remove(id).is_some()
}

/// Advances all active status timers, emits periodic DoT/HoT deltas, and prunes expired effects.
pub fn tick_statuses(container: &mut StatusContainer) -> StatusTickReport {
    let mut report = StatusTickReport::default();
    let mut expired = Vec::new();

    for (id, inst) in &mut container.active {
        if inst.interval_ticks > 0 && inst.hp_delta_per_tick_bp != 0 {
            inst.elapsed_ticks = inst.elapsed_ticks.saturating_add(1);
            if inst.elapsed_ticks >= inst.interval_ticks {
                inst.elapsed_ticks = 0;
                let delta = inst.hp_delta_per_tick_bp.saturating_mul(inst.stacks as i64);
                report.net_hp_delta_bp = report.net_hp_delta_bp.saturating_add(delta);
                report.pulsed.push(id.clone());
            }
        }
        inst.remaining_ticks = inst.remaining_ticks.saturating_sub(1);
        if inst.remaining_ticks == 0 {
            expired.push(id.clone());
        }
    }

    for id in &expired {
        container.active.remove(id);
    }
    report.expired = expired;
    report
}

/// Evaluates aggregated [`StatModifiers`] from all active status instances.
#[must_use]
pub fn compute_stat_modifiers(
    cfg: &StatusEffectsConfig,
    container: &StatusContainer,
) -> StatModifiers {
    let mut out = StatModifiers::default();
    for inst in container.active.values() {
        let stacks = inst.stacks as i64;
        for (&kind, &delta_bp) in &inst.modifiers {
            let total = delta_bp.saturating_mul(stacks);
            match kind {
                StatModifierKind::MoveSpeedMultBp => {
                    out.move_speed_mult_bp = out.move_speed_mult_bp.saturating_add(total);
                }
                StatModifierKind::DamageDealtMultBp => {
                    out.damage_dealt_mult_bp = out.damage_dealt_mult_bp.saturating_add(total);
                }
                StatModifierKind::DamageTakenMultBp => {
                    out.damage_taken_mult_bp = out.damage_taken_mult_bp.saturating_add(total);
                }
                StatModifierKind::FlatArmorBp => {
                    out.flat_armor_bp = out.flat_armor_bp.saturating_add(total);
                }
                StatModifierKind::JumpMultBp => {
                    out.jump_mult_bp = out.jump_mult_bp.saturating_add(total);
                }
                StatModifierKind::GravityMultBp => {
                    out.gravity_mult_bp = out.gravity_mult_bp.saturating_add(total);
                }
            }
        }
    }
    let min_m = cfg.min_stat_mult_bp;
    let max_m = cfg.max_stat_mult_bp;
    out.move_speed_mult_bp = out.move_speed_mult_bp.clamp(min_m, max_m);
    out.damage_dealt_mult_bp = out.damage_dealt_mult_bp.clamp(min_m, max_m);
    out.damage_taken_mult_bp = out.damage_taken_mult_bp.clamp(min_m, max_m);
    out.jump_mult_bp = out.jump_mult_bp.clamp(min_m, max_m);
    out.gravity_mult_bp = out.gravity_mult_bp.clamp(min_m, max_m);
    out
}

fn new_instance(def: &StatusEffectDef, source: Option<EntityId>) -> StatusInstance {
    StatusInstance {
        id: def.id.clone(),
        source,
        remaining_ticks: def.duration_ticks,
        elapsed_ticks: 0,
        interval_ticks: def.interval_ticks,
        hp_delta_per_tick_bp: def.hp_delta_per_tick_bp,
        stacks: 1,
        modifiers: def.modifiers.clone(),
    }
}
