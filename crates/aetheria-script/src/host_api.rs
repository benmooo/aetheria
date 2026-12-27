//! Unified capability-gated validation and canonical intent-queuing engine shared by
//! [`crate::HostGuard`], [`crate::StaticPluginHost`], and `WasmtimeScriptHost` (ADR-0010 §3–§4).

use crate::host_kv::{exec_kv_get, exec_kv_set};
use crate::kv_store::ScriptKvStore;
use crate::query_bridge::{exec_query_raycast, exec_query_shapecast, exec_read_bus_events};
use crate::types::{
    QueuedScriptIntent, ScriptAabb, ScriptBusEvent, ScriptCapability, ScriptCastShape, ScriptError,
    ScriptHostApi, ScriptInputState, ScriptIntent, ScriptLimits, ScriptModuleMeta,
    ScriptRaycastHit, ScriptShapeCastHit, ScriptTickOutput, ScriptViolation, ScriptWorldView,
    sort_canonical_intents,
};
use aetheria_ecs::EntityId;
use aetheria_ecs::schema::{canonicalize_json, merge_and_validate_patch};
use aetheria_math::{Tick, Vec2, canonicalize_f32};
use serde_json::{Map, Value};

/// Owned validation, metering, and canonical intent-queuing state for a single module
/// invocation (`on_load` or `on_tick`).
///
/// Storing owned metadata enables zero-`unsafe` reuse inside both borrowed [`crate::HostGuard`]
/// and `'static` `wasmtime::Store<T>` instances.
#[derive(Clone, Debug)]
pub struct ScriptHostCore {
    meta: ScriptModuleMeta,
    limits: ScriptLimits,
    tick: Tick,
    fuel_budget: u64,
    fuel_consumed: u64,
    events_emitted: u32,
    cues_emitted: u32,
    ui_signals_emitted: u32,
    patches_emitted: u32,
    next_invocation_order: u32,
    pending_intents: Vec<QueuedScriptIntent>,
    violations: Vec<ScriptViolation>,
    kv_store: ScriptKvStore,
}

impl ScriptHostCore {
    /// Creates a new [`ScriptHostCore`] for executing `meta` at `tick`.
    #[must_use]
    pub fn new(meta: ScriptModuleMeta, limits: ScriptLimits, tick: Tick) -> Self {
        let fuel_budget = if meta.fuel_per_tick == 0 {
            limits.default_fuel_per_tick
        } else {
            meta.fuel_per_tick
        };
        Self {
            meta,
            limits,
            tick,
            fuel_budget,
            fuel_consumed: 0,
            events_emitted: 0,
            cues_emitted: 0,
            ui_signals_emitted: 0,
            patches_emitted: 0,
            next_invocation_order: 0,
            pending_intents: Vec::new(),
            violations: Vec::new(),
            kv_store: ScriptKvStore::new(),
        }
    }

    /// Borrows the bounded [`ScriptKvStore`] attached to this host core.
    #[must_use]
    pub const fn kv_store(&self) -> &ScriptKvStore {
        &self.kv_store
    }

    /// Mutably borrows the bounded [`ScriptKvStore`] attached to this host core.
    pub fn kv_store_mut(&mut self) -> &mut ScriptKvStore {
        &mut self.kv_store
    }

    /// Borrows this core's [`ScriptModuleMeta`].
    #[must_use]
    pub const fn meta(&self) -> &ScriptModuleMeta {
        &self.meta
    }

    /// Borrows this core's [`ScriptLimits`].
    #[must_use]
    pub const fn limits(&self) -> &ScriptLimits {
        &self.limits
    }

    /// Returns the tick currently being executed.
    #[must_use]
    pub const fn tick(&self) -> Tick {
        self.tick
    }

    /// Returns fuel consumed so far in this invocation.
    #[must_use]
    pub const fn fuel_consumed(&self) -> u64 {
        self.fuel_consumed
    }

    /// Returns the active fuel budget.
    #[must_use]
    pub const fn fuel_budget(&self) -> u64 {
        self.fuel_budget
    }

    /// Synchronizes reported fuel usage with an external VM meter (e.g., Wasmtime).
    pub fn sync_fuel_consumed(&mut self, consumed: u64) {
        self.fuel_consumed = self.fuel_consumed.max(consumed);
    }

    /// Merges intents, violations, and fuel accounting collected inside a sandboxed VM run.
    pub fn merge_vm_outcome(
        &mut self,
        queued_intents: Vec<QueuedScriptIntent>,
        violations: Vec<ScriptViolation>,
        fuel_consumed: u64,
    ) {
        self.pending_intents.extend(queued_intents);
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

    /// Binds this core to `world`, yielding a [`ScriptHostApi`] session.
    pub fn session<'a>(&'a mut self, world: &'a mut dyn ScriptWorldView) -> ScriptApiSession<'a> {
        ScriptApiSession { core: self, world }
    }

    /// Records a deterministic violation directly.
    pub fn record_violation(&mut self, rule_id: &str, detail: String) {
        self.violations.push(ScriptViolation {
            rule_id: rule_id.to_string(),
            module_id: self.meta.module_id.clone(),
            tick: self.tick,
            fuel_consumed: self.fuel_consumed,
            detail,
        });
    }

    pub(crate) fn require_capability(
        &self,
        capability: ScriptCapability,
    ) -> Result<(), ScriptError> {
        if self.meta.has_capability(capability) {
            return Ok(());
        }
        Err(ScriptError::CapabilityDenied {
            module_id: self.meta.module_id.clone(),
            capability,
        })
    }

    pub(crate) fn validate_f32(&mut self, value: f32, field: &str) -> Result<f32, ScriptError> {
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

    pub(crate) fn validate_vec2(&mut self, v: Vec2, field: &str) -> Result<Vec2, ScriptError> {
        let x = self.validate_f32(v.x, &format!("{field}.x"))?;
        let y = self.validate_f32(v.y, &format!("{field}.y"))?;
        Ok(Vec2::new(x, y))
    }

    fn validate_aabb(
        &mut self,
        bounds: ScriptAabb,
        field: &str,
    ) -> Result<ScriptAabb, ScriptError> {
        let min_x = self.validate_f32(bounds.min_x, &format!("{field}.min_x"))?;
        let min_y = self.validate_f32(bounds.min_y, &format!("{field}.min_y"))?;
        let max_x = self.validate_f32(bounds.max_x, &format!("{field}.max_x"))?;
        let max_y = self.validate_f32(bounds.max_y, &format!("{field}.max_y"))?;
        if min_x > max_x || min_y > max_y {
            return Err(ScriptError::ValidationFailed(format!(
                "{field} has inverted bounds ({min_x},{min_y})..({max_x},{max_y})"
            )));
        }
        Ok(ScriptAabb::new(min_x, min_y, max_x, max_y))
    }

    fn validate_json_size(&self, payload: &str) -> Result<(), ScriptError> {
        if payload.len() > self.limits.max_event_bytes {
            return Err(ScriptError::PayloadTooLarge {
                actual_bytes: payload.len(),
                max_bytes: self.limits.max_event_bytes,
            });
        }
        Ok(())
    }

    fn push_intent(&mut self, intent: ScriptIntent) {
        let invocation_order = self.next_invocation_order;
        self.next_invocation_order = self.next_invocation_order.saturating_add(1);
        let entity_id = intent.target_entity().unwrap_or(EntityId::INVALID);
        self.pending_intents.push(QueuedScriptIntent {
            script_priority: self.meta.script_priority,
            invocation_order,
            entity_id,
            intent,
        });
    }

    /// Finalizes the invocation atomically, returning canonical sorted intents on `Ok`
    /// or discarding **all** pending intents and recording the violation on `Err`.
    #[must_use]
    pub fn finish(mut self, result: Result<(), ScriptError>) -> ScriptTickOutput {
        let (intents, queued_intents) = match result {
            Ok(()) => {
                sort_canonical_intents(&mut self.pending_intents);
                let flat = self
                    .pending_intents
                    .iter()
                    .map(|q| q.intent.clone())
                    .collect();
                (flat, self.pending_intents)
            }
            Err(err) => {
                self.pending_intents.clear();
                let rule_id = match err {
                    ScriptError::FuelExhausted { .. } => "script_fuel_exhausted",
                    ScriptError::InvalidFloat { .. } => "script_invalid_float",
                    _ => "script_trapped",
                };
                if !self.violations.iter().any(|v| v.rule_id == rule_id) {
                    self.record_violation(rule_id, err.to_string());
                }
                (Vec::new(), Vec::new())
            }
        };

        ScriptTickOutput {
            module_id: self.meta.module_id,
            intents,
            queued_intents,
            violations: self.violations,
            fuel_consumed: self.fuel_consumed,
        }
    }
}

/// Ephemeral adapter implementing [`ScriptHostApi`] over a [`ScriptHostCore`] and
/// [`ScriptWorldView`].
pub struct ScriptApiSession<'a> {
    core: &'a mut ScriptHostCore,
    world: &'a mut dyn ScriptWorldView,
}

impl ScriptHostApi for ScriptApiSession<'_> {
    fn get_pos(&mut self, id: EntityId) -> Result<Option<Vec2>, ScriptError> {
        self.core.require_capability(ScriptCapability::ReadWorld)?;
        self.core.consume_fuel(1)?;
        Ok(self.world.get_pos(id).map(Vec2::canonicalized))
    }

    fn get_hp_bp(&mut self, id: EntityId) -> Result<Option<i64>, ScriptError> {
        self.core.require_capability(ScriptCapability::ReadWorld)?;
        self.core.consume_fuel(1)?;
        Ok(self.world.get_hp_bp(id))
    }

    fn get_input(&mut self, player_id: u8) -> Result<Option<ScriptInputState>, ScriptError> {
        self.core.require_capability(ScriptCapability::ReadWorld)?;
        self.core.consume_fuel(1)?;
        Ok(self.world.get_input(player_id))
    }

    fn get_component_json(
        &mut self,
        id: EntityId,
        component: &str,
    ) -> Result<Option<String>, ScriptError> {
        self.core.require_capability(ScriptCapability::ReadWorld)?;
        self.core.consume_fuel(2)?;
        Ok(self.world.get_component_json(id, component))
    }

    fn query_radius(
        &mut self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        self.core.require_capability(ScriptCapability::ReadWorld)?;
        self.core.consume_fuel(4)?;
        let norm_center = self.core.validate_vec2(center, "query_radius.center")?;
        let norm_radius = self.core.validate_f32(radius, "query_radius.radius")?;
        if norm_radius < 0.0 {
            return Err(ScriptError::ValidationFailed(
                "query_radius radius must be non-negative".to_string(),
            ));
        }
        let clamped_max = max_results.min(self.core.limits.max_query_results);
        let mut results = self
            .world
            .query_radius(norm_center, norm_radius, tag, clamped_max);
        results.sort_unstable();
        results.truncate(clamped_max as usize);
        Ok(results)
    }

    fn query_aabb(
        &mut self,
        bounds: ScriptAabb,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        self.core.require_capability(ScriptCapability::ReadWorld)?;
        self.core.consume_fuel(4)?;
        let norm_bounds = self.core.validate_aabb(bounds, "query_aabb.bounds")?;
        let clamped_max = max_results.min(self.core.limits.max_query_results);
        let mut results = self.world.query_aabb(norm_bounds, tag, clamped_max);
        results.sort_unstable();
        results.truncate(clamped_max as usize);
        Ok(results)
    }

    fn query_tag(&mut self, tag: &str, max_results: u32) -> Result<Vec<EntityId>, ScriptError> {
        self.core.require_capability(ScriptCapability::ReadWorld)?;
        self.core.consume_fuel(4)?;
        let clamped_max = max_results.min(self.core.limits.max_query_results);
        let mut results = self.world.query_tag(tag, clamped_max);
        results.sort_unstable();
        results.truncate(clamped_max as usize);
        Ok(results)
    }

    fn query_raycast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptRaycastHit>, ScriptError> {
        exec_query_raycast(
            self.core,
            self.world,
            origin,
            dir,
            max_distance,
            tag,
            max_results,
        )
    }

    fn query_shapecast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        shape: ScriptCastShape,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptShapeCastHit>, ScriptError> {
        exec_query_shapecast(
            self.core,
            self.world,
            origin,
            dir,
            shape,
            max_distance,
            tag,
            max_results,
        )
    }

    fn read_bus_events(
        &mut self,
        kind: &str,
        since_seq: u64,
        max_results: u32,
    ) -> Result<Vec<ScriptBusEvent>, ScriptError> {
        exec_read_bus_events(self.core, self.world, kind, since_seq, max_results)
    }

    fn spawn_prefab(&mut self, prefab: &str, pos: Vec2) -> Result<Option<EntityId>, ScriptError> {
        self.core
            .require_capability(ScriptCapability::SpawnPrefab)?;
        self.core.consume_fuel(4)?;
        let norm_pos = self.core.validate_vec2(pos, "spawn_prefab.pos")?;
        self.core.push_intent(ScriptIntent::SpawnPrefab {
            prefab: prefab.to_string(),
            pos: norm_pos,
        });
        Ok(None)
    }

    fn despawn(&mut self, id: EntityId) -> Result<(), ScriptError> {
        self.core.require_capability(ScriptCapability::Despawn)?;
        self.core.consume_fuel(2)?;
        self.core.push_intent(ScriptIntent::Despawn { entity: id });
        Ok(())
    }

    fn patch_component_json(
        &mut self,
        id: EntityId,
        component: &str,
        patch_json: &str,
    ) -> Result<(), ScriptError> {
        self.core
            .require_capability(ScriptCapability::MutateWorld)?;
        self.core.consume_fuel(4)?;
        self.core.validate_json_size(patch_json)?;
        if self.core.patches_emitted >= self.core.limits.max_patches_per_tick {
            return Err(ScriptError::PatchCapExceeded {
                max_patches: self.core.limits.max_patches_per_tick,
            });
        }

        let Some(schema) = self.world.component_schema(component) else {
            return Err(ScriptError::ValidationFailed(format!(
                "component `{component}` is not registered"
            )));
        };
        if schema.read_only {
            return Err(ScriptError::ValidationFailed(format!(
                "component `{component}` is read-only"
            )));
        }

        let patch_val: Value = serde_json::from_str(patch_json).map_err(|e| {
            ScriptError::ValidationFailed(format!("invalid patch JSON for `{component}`: {e}"))
        })?;
        let current_val: Value = match self.world.get_component_json(id, component) {
            Some(raw) => serde_json::from_str(&raw).map_err(|e| {
                ScriptError::ValidationFailed(format!(
                    "corrupt existing JSON for `{component}` on {id}: {e}"
                ))
            })?,
            None => Value::Object(Map::new()),
        };

        merge_and_validate_patch(&current_val, &patch_val, &schema.json_schema, component)
            .map_err(|e| ScriptError::ValidationFailed(e.to_string()))?;

        let canonical_patch = canonicalize_json(&patch_val);
        let encoded = serde_json::to_string(&canonical_patch)
            .map_err(|e| ScriptError::ValidationFailed(format!("canonical patch encode: {e}")))?;

        self.core.patches_emitted = self.core.patches_emitted.saturating_add(1);
        self.core.push_intent(ScriptIntent::PatchComponentJson {
            entity: id,
            component: component.to_string(),
            patch_json: encoded,
        });
        Ok(())
    }

    fn apply_impulse(&mut self, id: EntityId, dx: f32, dy: f32) -> Result<(), ScriptError> {
        self.core
            .require_capability(ScriptCapability::ApplyImpulse)?;
        self.core.consume_fuel(2)?;
        let norm_dx = self.core.validate_f32(dx, "apply_impulse.dx")?;
        let norm_dy = self.core.validate_f32(dy, "apply_impulse.dy")?;
        self.core.push_intent(ScriptIntent::ApplyImpulse {
            entity: id,
            dx: norm_dx,
            dy: norm_dy,
        });
        Ok(())
    }

    fn request_level_transition(
        &mut self,
        level_id: &str,
        entry_spawn: &str,
    ) -> Result<(), ScriptError> {
        self.core.require_capability(ScriptCapability::LevelFlow)?;
        self.core.consume_fuel(4)?;
        if level_id.is_empty() {
            return Err(ScriptError::ValidationFailed(
                "request_level_transition level_id must be non-empty".to_string(),
            ));
        }
        self.core.push_intent(ScriptIntent::RequestLevelTransition {
            level_id: level_id.to_string(),
            entry_spawn: entry_spawn.to_string(),
        });
        Ok(())
    }

    fn emit_event(&mut self, kind: &str, payload_json: &str) -> Result<(), ScriptError> {
        self.core.require_capability(ScriptCapability::EmitEvent)?;
        self.core.consume_fuel(2)?;
        self.core.validate_json_size(payload_json)?;
        if self.core.events_emitted >= self.core.limits.max_events_per_tick {
            return Err(ScriptError::EventCapExceeded {
                max_events: self.core.limits.max_events_per_tick,
            });
        }
        self.core.events_emitted = self.core.events_emitted.saturating_add(1);
        self.core.push_intent(ScriptIntent::EmitEvent {
            kind: kind.to_string(),
            payload_json: payload_json.to_string(),
        });
        Ok(())
    }

    fn emit_cue(&mut self, cue_id: &str, pos: Vec2, intensity: f32) -> Result<(), ScriptError> {
        self.core.require_capability(ScriptCapability::EmitCue)?;
        self.core.consume_fuel(2)?;
        if self.core.cues_emitted >= self.core.limits.max_cues_per_tick {
            return Err(ScriptError::CueCapExceeded {
                max_cues: self.core.limits.max_cues_per_tick,
            });
        }
        let norm_pos = self.core.validate_vec2(pos, "emit_cue.pos")?;
        let norm_intensity = self.core.validate_f32(intensity, "emit_cue.intensity")?;
        self.core.cues_emitted = self.core.cues_emitted.saturating_add(1);
        self.core.push_intent(ScriptIntent::EmitCueAt {
            cue_id: cue_id.to_string(),
            pos: norm_pos,
            intensity: norm_intensity,
        });
        Ok(())
    }

    fn emit_ui_signal(&mut self, key: &str, value_json: &str) -> Result<(), ScriptError> {
        self.core
            .require_capability(ScriptCapability::EmitUiSignal)?;
        self.core.consume_fuel(2)?;
        self.core.validate_json_size(value_json)?;
        if self.core.ui_signals_emitted >= self.core.limits.max_ui_signals_per_tick {
            return Err(ScriptError::UiSignalCapExceeded {
                max_signals: self.core.limits.max_ui_signals_per_tick,
            });
        }
        let parsed: Value = serde_json::from_str(value_json).map_err(|e| {
            ScriptError::ValidationFailed(format!("invalid UI signal JSON for `{key}`: {e}"))
        })?;
        let canonical = canonicalize_json(&parsed);
        let encoded = serde_json::to_string(&canonical).map_err(|e| {
            ScriptError::ValidationFailed(format!("canonical UI signal encode: {e}"))
        })?;
        self.core.ui_signals_emitted = self.core.ui_signals_emitted.saturating_add(1);
        self.core.push_intent(ScriptIntent::EmitUiSignal {
            key: key.to_string(),
            value_json: encoded,
        });
        Ok(())
    }

    fn rng_next_u32(&mut self, stream: u32) -> Result<u32, ScriptError> {
        self.core.require_capability(ScriptCapability::Rng)?;
        self.core.consume_fuel(1)?;
        Ok(self.world.rng_next_u32(stream))
    }

    fn kv_get(&mut self, key: &str) -> Result<Option<Vec<u8>>, ScriptError> {
        exec_kv_get(self.core, key)
    }

    fn kv_set(&mut self, key: &str, value: &[u8]) -> Result<(), ScriptError> {
        exec_kv_set(self.core, key, value)
    }
}
