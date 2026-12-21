//! Capability-gated, float-validated, atomic host boundary guard (ADR-0003 §2–§3).

use crate::types::{
    ScriptCapability, ScriptError, ScriptIntent, ScriptLimits, ScriptModuleMeta, ScriptTickOutput,
    ScriptViolation, ScriptWorldView,
};
use aetheria_ecs::EntityId;
use aetheria_math::{Tick, Vec2, canonicalize_f32};

/// Mediates every host import call made by a script module during a single tick.
///
/// Enforces:
/// - Allowlisted capability checks (`ERR_CAPABILITY_DENIED`)
/// - Finite float checks and `-0.0 -> +0.0` normalization (`script_invalid_float`)
/// - `query-radius` ceiling clamping (`<= max_query_results`) and ascending `EntityId` order
/// - Event byte and count caps (`max_event_bytes`, `max_events_per_tick`)
/// - Synchronous fuel metering (`script_fuel_exhausted`)
/// - Atomic per-tick intent discard on trap, fuel exhaustion, or error
pub struct HostGuard<'a> {
    meta: &'a ScriptModuleMeta,
    limits: &'a ScriptLimits,
    world: &'a mut dyn ScriptWorldView,
    tick: Tick,
    fuel_budget: u64,
    fuel_consumed: u64,
    events_emitted: u32,
    pending_intents: Vec<ScriptIntent>,
    violations: Vec<ScriptViolation>,
}

impl<'a> HostGuard<'a> {
    /// Creates a new [`HostGuard`] for executing `meta` at `tick`.
    #[must_use]
    pub fn new(
        meta: &'a ScriptModuleMeta,
        limits: &'a ScriptLimits,
        world: &'a mut dyn ScriptWorldView,
        tick: Tick,
    ) -> Self {
        let fuel_budget = if meta.fuel_per_tick == 0 {
            limits.default_fuel_per_tick
        } else {
            meta.fuel_per_tick
        };
        Self {
            meta,
            limits,
            world,
            tick,
            fuel_budget,
            fuel_consumed: 0,
            events_emitted: 0,
            pending_intents: Vec::new(),
            violations: Vec::new(),
        }
    }

    /// Returns fuel consumed so far in this tick.
    #[must_use]
    pub const fn fuel_consumed(&self) -> u64 {
        self.fuel_consumed
    }

    /// Returns the active per-tick fuel budget.
    #[must_use]
    pub const fn fuel_budget(&self) -> u64 {
        self.fuel_budget
    }

    /// Synchronizes reported fuel usage with an external VM meter (e.g., Wasmtime).
    pub fn sync_fuel_consumed(&mut self, consumed: u64) {
        self.fuel_consumed = self.fuel_consumed.max(consumed);
    }

    /// Borrows this guard's active [`ScriptModuleMeta`].
    #[must_use]
    pub const fn meta(&self) -> &ScriptModuleMeta {
        self.meta
    }

    /// Borrows this guard's active [`ScriptLimits`].
    #[must_use]
    pub const fn limits(&self) -> &ScriptLimits {
        self.limits
    }

    /// Exports an owned `'static` snapshot of the attached [`ScriptWorldView`].
    #[must_use]
    pub fn snapshot_world(&self) -> crate::types::OwnedScriptWorld {
        self.world.to_owned_snapshot()
    }

    /// Merges intents, violations, and fuel accounting collected inside a sandboxed VM run.
    pub fn merge_vm_outcome(
        &mut self,
        intents: Vec<ScriptIntent>,
        violations: Vec<ScriptViolation>,
        fuel_consumed: u64,
    ) {
        self.pending_intents.extend(intents);
        self.violations.extend(violations);
        self.fuel_consumed = self.fuel_consumed.max(fuel_consumed);
    }

    /// Accounts `amount` fuel units, aborting with `script_fuel_exhausted` if exceeded.
    pub fn consume_fuel(&mut self, amount: u64) -> Result<(), ScriptError> {
        let next = self.fuel_consumed.saturating_add(amount);
        if next > self.fuel_budget {
            self.fuel_consumed = next;
            let err = ScriptError::FuelExhausted {
                module_id: self.meta.module_id.clone(),
                tick: self.tick,
                fuel_budget: self.fuel_budget,
                fuel_consumed: next,
            };
            self.record_violation("script_fuel_exhausted", err.to_string());
            return Err(err);
        }
        self.fuel_consumed = next;
        Ok(())
    }

    fn require_capability(&self, capability: ScriptCapability) -> Result<(), ScriptError> {
        if self.meta.has_capability(capability) {
            return Ok(());
        }
        Err(ScriptError::CapabilityDenied {
            module_id: self.meta.module_id.clone(),
            capability,
        })
    }

    fn validate_f32(&mut self, value: f32, field: &str) -> Result<f32, ScriptError> {
        if !value.is_finite() {
            let err = ScriptError::InvalidFloat {
                field: field.to_string(),
                value_bits: value.to_bits(),
            };
            self.record_violation("script_invalid_float", err.to_string());
            return Err(err);
        }
        Ok(canonicalize_f32(value))
    }

    fn validate_vec2(&mut self, v: Vec2, field: &str) -> Result<Vec2, ScriptError> {
        let x = self.validate_f32(v.x, &format!("{field}.x"))?;
        let y = self.validate_f32(v.y, &format!("{field}.y"))?;
        Ok(Vec2::new(x, y))
    }

    fn record_violation(&mut self, rule_id: &str, detail: String) {
        self.violations.push(ScriptViolation {
            rule_id: rule_id.to_string(),
            module_id: self.meta.module_id.clone(),
            tick: self.tick,
            fuel_consumed: self.fuel_consumed,
            detail,
        });
    }

    /// Reads an entity's position (`ReadWorld` capability).
    pub fn get_pos(&mut self, id: EntityId) -> Result<Option<Vec2>, ScriptError> {
        self.require_capability(ScriptCapability::ReadWorld)?;
        self.consume_fuel(1)?;
        Ok(self.world.get_pos(id).map(Vec2::canonicalized))
    }

    /// Reads an entity's HP in basis points (`ReadWorld` capability).
    pub fn get_hp_bp(&mut self, id: EntityId) -> Result<Option<i64>, ScriptError> {
        self.require_capability(ScriptCapability::ReadWorld)?;
        self.consume_fuel(1)?;
        Ok(self.world.get_hp_bp(id))
    }

    /// Executes a bounded radius query (`ReadWorld` capability).
    ///
    /// Clamps `max_results` to [`ScriptLimits::max_query_results`] and guarantees
    /// ascending [`EntityId`] order.
    pub fn query_radius(
        &mut self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        self.require_capability(ScriptCapability::ReadWorld)?;
        self.consume_fuel(4)?;
        let norm_center = self.validate_vec2(center, "query_radius.center")?;
        let norm_radius = self.validate_f32(radius, "query_radius.radius")?;
        if norm_radius < 0.0 {
            return Err(ScriptError::ValidationFailed(
                "query_radius radius must be non-negative".to_string(),
            ));
        }
        let clamped_max = max_results.min(self.limits.max_query_results);
        let mut results = self
            .world
            .query_radius(norm_center, norm_radius, tag, clamped_max);
        results.sort_unstable();
        results.truncate(clamped_max as usize);
        Ok(results)
    }

    /// Queues an `apply-impulse` intent (`ApplyImpulse` capability).
    pub fn apply_impulse(&mut self, id: EntityId, dx: f32, dy: f32) -> Result<(), ScriptError> {
        self.require_capability(ScriptCapability::ApplyImpulse)?;
        self.consume_fuel(2)?;
        let norm_dx = self.validate_f32(dx, "apply_impulse.dx")?;
        let norm_dy = self.validate_f32(dy, "apply_impulse.dy")?;
        self.pending_intents.push(ScriptIntent::ApplyImpulse {
            entity: id,
            dx: norm_dx,
            dy: norm_dy,
        });
        Ok(())
    }

    /// Queues a `spawn-prefab` intent (`SpawnPrefab` capability).
    pub fn spawn_prefab(&mut self, prefab: &str, pos: Vec2) -> Result<(), ScriptError> {
        self.require_capability(ScriptCapability::SpawnPrefab)?;
        self.consume_fuel(4)?;
        let norm_pos = self.validate_vec2(pos, "spawn_prefab.pos")?;
        self.pending_intents.push(ScriptIntent::SpawnPrefab {
            prefab: prefab.to_string(),
            pos: norm_pos,
        });
        Ok(())
    }

    /// Queues an `emit-event` intent (`EmitEvent` capability).
    pub fn emit_event(&mut self, kind: &str, payload_json: &str) -> Result<(), ScriptError> {
        self.require_capability(ScriptCapability::EmitEvent)?;
        self.consume_fuel(2)?;
        if payload_json.len() > self.limits.max_event_bytes {
            return Err(ScriptError::PayloadTooLarge {
                actual_bytes: payload_json.len(),
                max_bytes: self.limits.max_event_bytes,
            });
        }
        if self.events_emitted >= self.limits.max_events_per_tick {
            return Err(ScriptError::EventCapExceeded {
                max_events: self.limits.max_events_per_tick,
            });
        }
        self.events_emitted = self.events_emitted.saturating_add(1);
        self.pending_intents.push(ScriptIntent::EmitEvent {
            kind: kind.to_string(),
            payload_json: payload_json.to_string(),
        });
        Ok(())
    }

    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)` (`Rng` capability).
    pub fn rng_next_u32(&mut self, stream: u32) -> Result<u32, ScriptError> {
        self.require_capability(ScriptCapability::Rng)?;
        self.consume_fuel(1)?;
        Ok(self.world.rng_next_u32(stream))
    }

    /// Finalizes the tick execution atomically.
    ///
    /// On any `Err`, **all** queued mutation intents from this tick are discarded so
    /// no partial mutations leak into the simulation world.
    #[must_use]
    pub fn finish(mut self, result: Result<(), ScriptError>) -> ScriptTickOutput {
        let intents = match result {
            Ok(()) => self.pending_intents,
            Err(err) => {
                // Atomically discard all pending intents from the failing tick.
                self.pending_intents.clear();
                let rule_id = match err {
                    ScriptError::FuelExhausted { .. } => "script_fuel_exhausted",
                    ScriptError::InvalidFloat { .. } => "script_invalid_float",
                    _ => "script_trapped",
                };
                if !self.violations.iter().any(|v| v.rule_id == rule_id) {
                    self.record_violation(rule_id, err.to_string());
                }
                Vec::new()
            }
        };

        ScriptTickOutput {
            module_id: self.meta.module_id.clone(),
            intents,
            violations: self.violations,
            fuel_consumed: self.fuel_consumed,
        }
    }
}
