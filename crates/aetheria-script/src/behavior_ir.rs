//! Tier-1 declarative Behavior IR and zero-VM deterministic evaluator (ADR-0003 §1).
//!
//! Strictly `postcard`-compatible (externally tagged enums, flat structs, zero `flatten`).

use crate::types::{ScriptError, ScriptIntent, ScriptLimits};
use aetheria_ecs::EntityId;
use aetheria_math::{StateHash, Tick, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Event or timer trigger activating a [`BehaviorRule`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Trigger {
    /// Fires on the tick an entity spawns.
    OnSpawn,
    /// Fires when the entity receives damage/hit.
    OnHit,
    /// Fires when the named cooldown slot finishes.
    OnCooldownReady(String),
    /// Fires when the entity enters the named room.
    OnEnterRoom(String),
    /// Fires periodically when `(tick - offset_ticks) % interval_ticks == 0`.
    OnTickInterval {
        /// Tick period (must be `>= 1`).
        interval_ticks: u32,
        /// Phase offset in ticks.
        offset_ticks: u32,
    },
    /// Fires upon entering the named FSM state.
    OnStateEnter(String),
}

/// Pure, bounded boolean predicate evaluated against an entity's tick context.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Predicate {
    /// Unconditionally true.
    Always,
    /// True when `hp_bp * 100 < max_hp_bp * threshold_pct`.
    HpPctLt(u16),
    /// True when `hp_bp <= threshold_bp`.
    HpBpLe(i64),
    /// True when `distance_to_target <= max_distance`.
    DistanceLe(f32),
    /// True when the entity carries the given tag.
    HasTag(String),
    /// True when the entity owns the given key item.
    HasKey(String),
    /// True when the entity's FSM state matches `state`.
    StateIs(String),
    /// Logical conjunction (all sub-predicates true).
    All(Vec<Predicate>),
    /// Logical disjunction (at least one sub-predicate true).
    Any(Vec<Predicate>),
    /// Logical negation.
    Not(Box<Predicate>),
}

/// Bounded side-effect intent emitted when a [`BehaviorRule`] fires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Action {
    /// Spawns a projectile owned by the evaluating entity.
    SpawnProjectile {
        /// Projectile prefab ID.
        prefab: String,
        /// Projectile speed (finite, signed-zero normalized).
        speed: f32,
        /// Damage in basis points.
        damage_bp: i64,
    },
    /// Applies a timed status effect to the evaluating entity.
    ApplyStatus {
        /// Status identifier.
        kind: String,
        /// Duration in discrete ticks.
        duration_ticks: u32,
        /// Effect potency in basis points.
        potency_bp: i64,
    },
    /// Modifies a basis-point stat on the evaluating entity.
    ModifyStatBp {
        /// Stat identifier.
        stat: String,
        /// Signed basis-point delta.
        delta_bp: i64,
    },
    /// Emits a non-authoritative presentation cue.
    EmitCue {
        /// Cue identifier.
        cue_id: String,
    },
    /// Emits an authoritative event.
    EmitEvent {
        /// Event kind string.
        kind: String,
        /// UTF-8 JSON payload.
        payload_json: String,
    },
    /// Transitions the evaluating entity's FSM state.
    TransitionState {
        /// Destination state name.
        state: String,
    },
    /// Sets a named cooldown slot on the evaluating entity.
    SetCooldown {
        /// Cooldown slot name.
        slot: String,
        /// Duration in ticks.
        ticks: u32,
    },
    /// Applies a physics impulse to the evaluating entity.
    ApplyImpulse {
        /// X impulse (finite, signed-zero normalized).
        dx: f32,
        /// Y impulse (finite, signed-zero normalized).
        dy: f32,
    },
}

/// A single declarative rule pairing a trigger, predicate, and bounded action list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BehaviorRule {
    /// Human-readable rule identifier.
    pub id: String,
    /// Deterministic evaluation priority (lower runs first).
    pub priority: i32,
    /// Trigger condition.
    pub trigger: Trigger,
    /// Pure guard predicate.
    pub predicate: Predicate,
    /// Bounded ordered list of actions to emit when triggered and guard holds.
    pub actions: Vec<Action>,
}

/// Unvalidated authoring representation of a Tier-1 Behavior IR program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BehaviorProgram {
    /// Stable program identifier.
    pub program_id: String,
    /// Rules belonging to this program.
    pub rules: Vec<BehaviorRule>,
}

/// Validated, float-normalized, priority-sorted Tier-1 Behavior IR program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledBehaviorProgram {
    /// Stable program identifier.
    pub program_id: String,
    /// `(original_rule_index, canonicalized_rule)` sorted by `(priority, original_rule_index)`.
    pub rules: Vec<(u32, BehaviorRule)>,
    /// Canonical `BLAKE3` digest over the compiled program's `postcard` encoding.
    pub state_hash: StateHash,
}

impl BehaviorProgram {
    /// Validates bounds, trigger intervals, finite floats (normalizing `-0.0 -> +0.0`),
    /// sorts rules deterministically by `(priority, rule_index)`, and computes `state_hash`.
    pub fn compile_and_validate(
        &self,
        limits: &ScriptLimits,
    ) -> Result<CompiledBehaviorProgram, ScriptError> {
        if self.rules.len() > limits.max_rules_per_program {
            return Err(ScriptError::ValidationFailed(format!(
                "program `{}` has {} rules (max {})",
                self.program_id,
                self.rules.len(),
                limits.max_rules_per_program
            )));
        }

        let mut indexed: Vec<(u32, BehaviorRule)> = Vec::with_capacity(self.rules.len());
        for (i, rule) in self.rules.iter().enumerate() {
            let rule_index = u32::try_from(i).map_err(|_| {
                ScriptError::ValidationFailed("rule index overflows u32".to_string())
            })?;

            if let Trigger::OnTickInterval { interval_ticks, .. } = rule.trigger
                && interval_ticks == 0
            {
                return Err(ScriptError::ValidationFailed(format!(
                    "rule `{}` has interval_ticks == 0",
                    rule.id
                )));
            }

            if rule.actions.len() > limits.max_actions_per_rule {
                return Err(ScriptError::ValidationFailed(format!(
                    "rule `{}` has {} actions (max {})",
                    rule.id,
                    rule.actions.len(),
                    limits.max_actions_per_rule
                )));
            }

            let mut canonical = rule.clone();
            validate_and_normalize_predicate(&mut canonical.predicate, 0, limits)?;
            for action in &mut canonical.actions {
                validate_and_normalize_action(action, limits)?;
            }
            indexed.push((rule_index, canonical));
        }

        indexed.sort_by(|(idx_a, ra), (idx_b, rb)| {
            ra.priority.cmp(&rb.priority).then_with(|| idx_a.cmp(idx_b))
        });

        let payload = postcard::to_allocvec(&(&self.program_id, &indexed))
            .map_err(|e| ScriptError::Postcard(e.to_string()))?;
        let digest = blake3::hash(&payload);
        let state_hash = StateHash::from_bytes(*digest.as_bytes());

        Ok(CompiledBehaviorProgram {
            program_id: self.program_id.clone(),
            rules: indexed,
            state_hash,
        })
    }
}

fn check_and_norm_f32(value: f32, field: &str) -> Result<f32, ScriptError> {
    if !value.is_finite() {
        return Err(ScriptError::InvalidFloat {
            field: field.to_string(),
            value_bits: value.to_bits(),
        });
    }
    Ok(canonicalize_f32(value))
}

fn validate_and_normalize_predicate(
    pred: &mut Predicate,
    depth: usize,
    limits: &ScriptLimits,
) -> Result<(), ScriptError> {
    if depth > limits.max_predicate_depth {
        return Err(ScriptError::ValidationFailed(format!(
            "predicate depth {depth} exceeds max {}",
            limits.max_predicate_depth
        )));
    }
    match pred {
        Predicate::Always
        | Predicate::HpBpLe(_)
        | Predicate::HasTag(_)
        | Predicate::HasKey(_)
        | Predicate::StateIs(_) => Ok(()),
        Predicate::HpPctLt(pct) => {
            if *pct > 100 {
                return Err(ScriptError::ValidationFailed(format!(
                    "HpPctLt threshold {pct} exceeds 100"
                )));
            }
            Ok(())
        }
        Predicate::DistanceLe(dist) => {
            let norm = check_and_norm_f32(*dist, "predicate.distance_le")?;
            if norm < 0.0 {
                return Err(ScriptError::ValidationFailed(format!(
                    "DistanceLe threshold {norm} must be non-negative"
                )));
            }
            *dist = norm;
            Ok(())
        }
        Predicate::All(items) | Predicate::Any(items) => {
            for item in items {
                validate_and_normalize_predicate(item, depth + 1, limits)?;
            }
            Ok(())
        }
        Predicate::Not(inner) => validate_and_normalize_predicate(inner, depth + 1, limits),
    }
}

fn validate_and_normalize_action(
    action: &mut Action,
    limits: &ScriptLimits,
) -> Result<(), ScriptError> {
    match action {
        Action::SpawnProjectile { speed, .. } => {
            *speed = check_and_norm_f32(*speed, "action.spawn_projectile.speed")?;
            Ok(())
        }
        Action::ApplyImpulse { dx, dy } => {
            *dx = check_and_norm_f32(*dx, "action.apply_impulse.dx")?;
            *dy = check_and_norm_f32(*dy, "action.apply_impulse.dy")?;
            Ok(())
        }
        Action::EmitEvent { payload_json, .. } => {
            if payload_json.len() > limits.max_event_bytes {
                return Err(ScriptError::PayloadTooLarge {
                    actual_bytes: payload_json.len(),
                    max_bytes: limits.max_event_bytes,
                });
            }
            Ok(())
        }
        Action::ApplyStatus { .. }
        | Action::ModifyStatBp { .. }
        | Action::EmitCue { .. }
        | Action::TransitionState { .. }
        | Action::SetCooldown { .. } => Ok(()),
    }
}

/// Read-only per-entity snapshot passed to [`BehaviorVm::evaluate`].
#[derive(Clone, Debug, PartialEq)]
pub struct BehaviorEntityContext {
    /// Entity handle.
    pub entity_id: EntityId,
    /// Current HP in basis points.
    pub hp_bp: i64,
    /// Maximum HP in basis points.
    pub max_hp_bp: i64,
    /// Distance to current target (finite world units).
    pub distance_to_target: f32,
    /// Active tags on this entity.
    pub tags: BTreeSet<String>,
    /// Key items owned by this entity.
    pub keys: BTreeSet<String>,
    /// Current FSM state label.
    pub state: String,
    /// Discrete triggers that occurred for this entity on the current tick.
    pub fired_triggers: Vec<Trigger>,
}

/// Tick evaluation context for [`BehaviorVm::evaluate`].
#[derive(Clone, Debug)]
pub struct BehaviorContext<'a> {
    /// Current simulation tick.
    pub tick: Tick,
    /// Entities eligible for rule evaluation.
    pub entities: &'a [BehaviorEntityContext],
}

/// Stateless, zero-VM evaluator for [`CompiledBehaviorProgram`].
pub struct BehaviorVm;

impl BehaviorVm {
    /// Evaluates `program` over `ctx` deterministically.
    ///
    /// Emitted intents are ordered canonically by `(rule_priority, rule_index, entity_id)`.
    #[must_use]
    pub fn evaluate(
        program: &CompiledBehaviorProgram,
        ctx: &BehaviorContext<'_>,
    ) -> Vec<ScriptIntent> {
        let mut sorted_entities: Vec<&BehaviorEntityContext> = ctx.entities.iter().collect();
        sorted_entities.sort_by_key(|e| e.entity_id);

        let mut intents = Vec::new();
        // `program.rules` is already sorted by `(priority, original_rule_index)`.
        for (_rule_index, rule) in &program.rules {
            for entity in &sorted_entities {
                if !trigger_matches(&rule.trigger, entity, ctx.tick) {
                    continue;
                }
                if !predicate_matches(&rule.predicate, entity) {
                    continue;
                }
                for action in &rule.actions {
                    intents.push(action_to_intent(entity.entity_id, action));
                }
            }
        }
        intents
    }
}

fn trigger_matches(trigger: &Trigger, entity: &BehaviorEntityContext, tick: Tick) -> bool {
    match trigger {
        Trigger::OnTickInterval {
            interval_ticks,
            offset_ticks,
        } => {
            if *interval_ticks == 0 {
                return false;
            }
            let t = tick.as_u64();
            let offset = u64::from(*offset_ticks);
            let interval = u64::from(*interval_ticks);
            t >= offset && (t - offset).is_multiple_of(interval)
        }
        other => entity.fired_triggers.iter().any(|t| t == other),
    }
}

fn predicate_matches(predicate: &Predicate, entity: &BehaviorEntityContext) -> bool {
    match predicate {
        Predicate::Always => true,
        Predicate::HpPctLt(pct) => {
            if entity.max_hp_bp <= 0 {
                return false;
            }
            i128::from(entity.hp_bp) * 100 < i128::from(entity.max_hp_bp) * i128::from(*pct)
        }
        Predicate::HpBpLe(limit) => entity.hp_bp <= *limit,
        Predicate::DistanceLe(max_dist) => {
            entity.distance_to_target.is_finite() && entity.distance_to_target <= *max_dist
        }
        Predicate::HasTag(tag) => entity.tags.contains(tag),
        Predicate::HasKey(key) => entity.keys.contains(key),
        Predicate::StateIs(state) => entity.state == *state,
        Predicate::All(items) => items.iter().all(|p| predicate_matches(p, entity)),
        Predicate::Any(items) => items.iter().any(|p| predicate_matches(p, entity)),
        Predicate::Not(inner) => !predicate_matches(inner, entity),
    }
}

fn action_to_intent(entity: EntityId, action: &Action) -> ScriptIntent {
    match action {
        Action::SpawnProjectile {
            prefab,
            speed,
            damage_bp,
        } => ScriptIntent::SpawnProjectile {
            source: entity,
            prefab: prefab.clone(),
            speed: canonicalize_f32(*speed),
            damage_bp: *damage_bp,
        },
        Action::ApplyStatus {
            kind,
            duration_ticks,
            potency_bp,
        } => ScriptIntent::ApplyStatus {
            target: entity,
            kind: kind.clone(),
            duration_ticks: *duration_ticks,
            potency_bp: *potency_bp,
        },
        Action::ModifyStatBp { stat, delta_bp } => ScriptIntent::ModifyStatBp {
            target: entity,
            stat: stat.clone(),
            delta_bp: *delta_bp,
        },
        Action::EmitCue { cue_id } => ScriptIntent::EmitCue {
            entity,
            cue_id: cue_id.clone(),
        },
        Action::EmitEvent { kind, payload_json } => ScriptIntent::EmitEvent {
            kind: kind.clone(),
            payload_json: payload_json.clone(),
        },
        Action::TransitionState { state } => ScriptIntent::TransitionState {
            entity,
            state: state.clone(),
        },
        Action::SetCooldown { slot, ticks } => ScriptIntent::SetCooldown {
            entity,
            slot: slot.clone(),
            ticks: *ticks,
        },
        Action::ApplyImpulse { dx, dy } => ScriptIntent::ApplyImpulse {
            entity,
            dx: canonicalize_f32(*dx),
            dy: canonicalize_f32(*dy),
        },
    }
}
