//! Capability-gated, float-validated, atomic host boundary guard (ADR-0003 §2–§3, ADR-0010 §3).
//!
//! Delegates every host call directly to [`ScriptHostCore`] / [`ScriptHostApi`] so
//! `StaticPluginHost`, `HostGuard`, and `WasmtimeScriptHost` share a single validation
//! and canonical intent-queuing code path.

use crate::host_api::ScriptHostCore;
use crate::types::{
    OwnedScriptWorld, QueuedScriptIntent, ScriptAabb, ScriptBusEvent, ScriptCastShape, ScriptError,
    ScriptHostApi, ScriptInputState, ScriptLimits, ScriptModuleMeta, ScriptRaycastHit,
    ScriptShapeCastHit, ScriptTickOutput, ScriptViolation, ScriptWorldView,
};
use aetheria_ecs::EntityId;
use aetheria_math::{Tick, Vec2};

/// Mediates every host import call made by a script module during a single tick or `on_load`.
pub struct HostGuard<'a> {
    core: ScriptHostCore,
    world: &'a mut dyn ScriptWorldView,
}

impl<'a> HostGuard<'a> {
    /// Creates a new [`HostGuard`] for executing `meta` at `tick`.
    #[must_use]
    pub fn new(
        meta: &ScriptModuleMeta,
        limits: &ScriptLimits,
        world: &'a mut dyn ScriptWorldView,
        tick: Tick,
    ) -> Self {
        Self {
            core: ScriptHostCore::new(meta.clone(), limits.clone(), tick),
            world,
        }
    }

    /// Returns fuel consumed so far in this tick.
    #[must_use]
    pub const fn fuel_consumed(&self) -> u64 {
        self.core.fuel_consumed()
    }

    /// Returns the active per-tick fuel budget.
    #[must_use]
    pub const fn fuel_budget(&self) -> u64 {
        self.core.fuel_budget()
    }

    /// Synchronizes reported fuel usage with an external VM meter (e.g., Wasmtime).
    pub fn sync_fuel_consumed(&mut self, consumed: u64) {
        self.core.sync_fuel_consumed(consumed);
    }

    /// Borrows this guard's active [`ScriptModuleMeta`].
    #[must_use]
    pub const fn meta(&self) -> &ScriptModuleMeta {
        self.core.meta()
    }

    /// Borrows this guard's active [`ScriptLimits`].
    #[must_use]
    pub const fn limits(&self) -> &ScriptLimits {
        self.core.limits()
    }

    /// Exports an owned `'static` snapshot of the attached [`ScriptWorldView`].
    #[must_use]
    pub fn snapshot_world(&self) -> OwnedScriptWorld {
        self.world.to_owned_snapshot()
    }

    /// Merges canonical intents, violations, and fuel accounting collected inside a sandboxed VM run.
    pub fn merge_vm_outcome(
        &mut self,
        queued_intents: Vec<QueuedScriptIntent>,
        violations: Vec<ScriptViolation>,
        fuel_consumed: u64,
    ) {
        self.core
            .merge_vm_outcome(queued_intents, violations, fuel_consumed);
    }

    /// Accounts `amount` fuel units, aborting with `script_fuel_exhausted` if exceeded.
    pub fn consume_fuel(&mut self, amount: u64) -> Result<(), ScriptError> {
        self.core.consume_fuel(amount)
    }

    /// Reads an entity's position (`ReadWorld` capability).
    pub fn get_pos(&mut self, id: EntityId) -> Result<Option<Vec2>, ScriptError> {
        ScriptHostApi::get_pos(self, id)
    }

    /// Reads an entity's HP in basis points (`ReadWorld` capability).
    pub fn get_hp_bp(&mut self, id: EntityId) -> Result<Option<i64>, ScriptError> {
        ScriptHostApi::get_hp_bp(self, id)
    }

    /// Reads a player's quantized input snapshot (`ReadWorld` capability).
    pub fn get_input(&mut self, player_id: u8) -> Result<Option<ScriptInputState>, ScriptError> {
        ScriptHostApi::get_input(self, player_id)
    }

    /// Reads a component's canonical JSON string (`ReadWorld` capability).
    pub fn get_component_json(
        &mut self,
        id: EntityId,
        component: &str,
    ) -> Result<Option<String>, ScriptError> {
        ScriptHostApi::get_component_json(self, id, component)
    }

    /// Executes a bounded radius query (`ReadWorld` capability).
    pub fn query_radius(
        &mut self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        ScriptHostApi::query_radius(self, center, radius, tag, max_results)
    }

    /// Executes a bounded AABB query (`ReadWorld` capability).
    pub fn query_aabb(
        &mut self,
        bounds: ScriptAabb,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        ScriptHostApi::query_aabb(self, bounds, tag, max_results)
    }

    /// Executes a bounded tag query (`ReadWorld` capability).
    pub fn query_tag(&mut self, tag: &str, max_results: u32) -> Result<Vec<EntityId>, ScriptError> {
        ScriptHostApi::query_tag(self, tag, max_results)
    }

    /// Executes a bounded read-only raycast query (`ReadWorld` capability).
    pub fn query_raycast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptRaycastHit>, ScriptError> {
        ScriptHostApi::query_raycast(self, origin, dir, max_distance, tag, max_results)
    }

    /// Executes a bounded read-only swept shape-cast query (`ReadWorld` capability).
    pub fn query_shapecast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        shape: ScriptCastShape,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptShapeCastHit>, ScriptError> {
        ScriptHostApi::query_shapecast(self, origin, dir, shape, max_distance, tag, max_results)
    }

    /// Reads bounded event bus records matching `kind` with `seq >= since_seq` (`ReadWorld`).
    pub fn read_bus_events(
        &mut self,
        kind: &str,
        since_seq: u64,
        max_results: u32,
    ) -> Result<Vec<ScriptBusEvent>, ScriptError> {
        ScriptHostApi::read_bus_events(self, kind, since_seq, max_results)
    }

    /// Queues an `apply-impulse` intent (`ApplyImpulse` capability).
    pub fn apply_impulse(&mut self, id: EntityId, dx: f32, dy: f32) -> Result<(), ScriptError> {
        ScriptHostApi::apply_impulse(self, id, dx, dy)
    }

    /// Queues a `spawn-prefab` intent (`SpawnPrefab` capability).
    pub fn spawn_prefab(
        &mut self,
        prefab: &str,
        pos: Vec2,
    ) -> Result<Option<EntityId>, ScriptError> {
        ScriptHostApi::spawn_prefab(self, prefab, pos)
    }

    /// Queues a `despawn` intent (`Despawn` capability).
    pub fn despawn(&mut self, id: EntityId) -> Result<(), ScriptError> {
        ScriptHostApi::despawn(self, id)
    }

    /// Validates and queues a `patch-component-json` intent (`MutateWorld` capability).
    pub fn patch_component_json(
        &mut self,
        id: EntityId,
        component: &str,
        patch_json: &str,
    ) -> Result<(), ScriptError> {
        ScriptHostApi::patch_component_json(self, id, component, patch_json)
    }

    /// Queues a `request-level-transition` intent (`LevelFlow` capability).
    pub fn request_level_transition(
        &mut self,
        level_id: &str,
        entry_spawn: &str,
    ) -> Result<(), ScriptError> {
        ScriptHostApi::request_level_transition(self, level_id, entry_spawn)
    }

    /// Queues an `emit-event` intent (`EmitEvent` capability).
    pub fn emit_event(&mut self, kind: &str, payload_json: &str) -> Result<(), ScriptError> {
        ScriptHostApi::emit_event(self, kind, payload_json)
    }

    /// Queues an `emit-cue` positional cue intent (`EmitCue` capability).
    pub fn emit_cue(&mut self, cue_id: &str, pos: Vec2, intensity: f32) -> Result<(), ScriptError> {
        ScriptHostApi::emit_cue(self, cue_id, pos, intensity)
    }

    /// Queues an `emit-ui-signal` intent (`EmitUiSignal` capability).
    pub fn emit_ui_signal(&mut self, key: &str, value_json: &str) -> Result<(), ScriptError> {
        ScriptHostApi::emit_ui_signal(self, key, value_json)
    }

    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)` (`Rng` capability).
    pub fn rng_next_u32(&mut self, stream: u32) -> Result<u32, ScriptError> {
        ScriptHostApi::rng_next_u32(self, stream)
    }

    /// Finalizes the tick execution atomically.
    ///
    /// On any `Err`, **all** queued mutation intents from this tick are discarded so
    /// no partial mutations leak into the simulation world.
    #[must_use]
    pub fn finish(self, result: Result<(), ScriptError>) -> ScriptTickOutput {
        self.core.finish(result)
    }
}

impl ScriptHostApi for HostGuard<'_> {
    fn get_pos(&mut self, id: EntityId) -> Result<Option<Vec2>, ScriptError> {
        self.core.session(self.world).get_pos(id)
    }

    fn get_hp_bp(&mut self, id: EntityId) -> Result<Option<i64>, ScriptError> {
        self.core.session(self.world).get_hp_bp(id)
    }

    fn get_input(&mut self, player_id: u8) -> Result<Option<ScriptInputState>, ScriptError> {
        self.core.session(self.world).get_input(player_id)
    }

    fn get_component_json(
        &mut self,
        id: EntityId,
        component: &str,
    ) -> Result<Option<String>, ScriptError> {
        self.core
            .session(self.world)
            .get_component_json(id, component)
    }

    fn query_radius(
        &mut self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        self.core
            .session(self.world)
            .query_radius(center, radius, tag, max_results)
    }

    fn query_aabb(
        &mut self,
        bounds: ScriptAabb,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        self.core
            .session(self.world)
            .query_aabb(bounds, tag, max_results)
    }

    fn query_tag(&mut self, tag: &str, max_results: u32) -> Result<Vec<EntityId>, ScriptError> {
        self.core.session(self.world).query_tag(tag, max_results)
    }

    fn query_raycast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptRaycastHit>, ScriptError> {
        self.core
            .session(self.world)
            .query_raycast(origin, dir, max_distance, tag, max_results)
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
        self.core.session(self.world).query_shapecast(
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
        self.core
            .session(self.world)
            .read_bus_events(kind, since_seq, max_results)
    }

    fn spawn_prefab(&mut self, prefab: &str, pos: Vec2) -> Result<Option<EntityId>, ScriptError> {
        self.core.session(self.world).spawn_prefab(prefab, pos)
    }

    fn despawn(&mut self, id: EntityId) -> Result<(), ScriptError> {
        self.core.session(self.world).despawn(id)
    }

    fn patch_component_json(
        &mut self,
        id: EntityId,
        component: &str,
        patch_json: &str,
    ) -> Result<(), ScriptError> {
        self.core
            .session(self.world)
            .patch_component_json(id, component, patch_json)
    }

    fn apply_impulse(&mut self, id: EntityId, dx: f32, dy: f32) -> Result<(), ScriptError> {
        self.core.session(self.world).apply_impulse(id, dx, dy)
    }

    fn request_level_transition(
        &mut self,
        level_id: &str,
        entry_spawn: &str,
    ) -> Result<(), ScriptError> {
        self.core
            .session(self.world)
            .request_level_transition(level_id, entry_spawn)
    }

    fn emit_event(&mut self, kind: &str, payload_json: &str) -> Result<(), ScriptError> {
        self.core.session(self.world).emit_event(kind, payload_json)
    }

    fn emit_cue(&mut self, cue_id: &str, pos: Vec2, intensity: f32) -> Result<(), ScriptError> {
        self.core
            .session(self.world)
            .emit_cue(cue_id, pos, intensity)
    }

    fn emit_ui_signal(&mut self, key: &str, value_json: &str) -> Result<(), ScriptError> {
        self.core
            .session(self.world)
            .emit_ui_signal(key, value_json)
    }

    fn rng_next_u32(&mut self, stream: u32) -> Result<u32, ScriptError> {
        self.core.session(self.world).rng_next_u32(stream)
    }
}
