use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{ComponentMeta, EntityId};
use aetheria_math::{Tick, Vec2, canonicalize_f32};
use serde::{Deserialize, Serialize};

use crate::guard::HostGuard;

use super::queries::{expand_cast_shape, raycast_shape};
use super::{
    ScriptAabb, ScriptBusEvent, ScriptCastShape, ScriptComponentSchema, ScriptError,
    ScriptInputState, ScriptModuleMeta, ScriptRaycastHit, ScriptShapeCastHit,
};

/// Owned, `'static` snapshot of [`ScriptWorldView`] enabling zero-`unsafe`
/// execution inside `wasmtime::Store<T: 'static>`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnedScriptWorld {
    /// World-space entity positions keyed by canonical [`EntityId`].
    pub positions: BTreeMap<EntityId, Vec2>,
    /// Entity HP values in basis points keyed by canonical [`EntityId`].
    pub hp_bp: BTreeMap<EntityId, i64>,
    /// Entity tag sets keyed by canonical [`EntityId`].
    pub tags: BTreeMap<EntityId, BTreeSet<String>>,
    /// Per-player quantized input snapshots keyed by `player_id`.
    #[serde(default)]
    pub inputs: BTreeMap<u8, ScriptInputState>,
    /// Canonical JSON component values keyed by `(EntityId, component_name)`.
    #[serde(default)]
    pub components: BTreeMap<EntityId, BTreeMap<String, String>>,
    /// Registered component schemas keyed by canonical component name.
    #[serde(default)]
    pub component_schemas: BTreeMap<String, ScriptComponentSchema>,
    /// Optional collider shapes keyed by canonical [`EntityId`] for analytical ray/shape casts.
    #[serde(default)]
    pub colliders: BTreeMap<EntityId, ScriptCastShape>,
    /// Optional retained event bus records exposed via `read_bus_events`.
    #[serde(default)]
    pub bus_events: Vec<ScriptBusEvent>,
    /// Deterministic base seed for `RngSubsystem::Script` draws.
    pub rng_seed: u64,
    /// Per-stream draw counters for reproducible sequential RNG draws.
    pub rng_counters: BTreeMap<u32, u32>,
}

impl OwnedScriptWorld {
    /// Inserts or updates a registered component schema from ECS [`ComponentMeta`].
    pub fn register_component_meta(&mut self, meta: &ComponentMeta, read_only: bool) {
        self.component_schemas.insert(
            meta.canonical_name.to_string(),
            ScriptComponentSchema::from_meta(meta, read_only),
        );
    }

    /// Sets a canonical JSON component value on `id`.
    pub fn set_component_json(
        &mut self,
        id: EntityId,
        component: impl Into<String>,
        value_json: impl Into<String>,
    ) {
        self.components
            .entry(id)
            .or_default()
            .insert(component.into(), value_json.into());
    }

    /// Attaches a collider shape on `id` for deterministic `query_raycast` / `query_shapecast`.
    pub fn set_collider(&mut self, id: EntityId, shape: ScriptCastShape) {
        self.colliders.insert(id, shape);
    }

    /// Appends a deterministic event bus record exposed via `read_bus_events`.
    pub fn push_bus_event(&mut self, event: ScriptBusEvent) {
        self.bus_events.push(event);
    }
}

impl ScriptWorldView for OwnedScriptWorld {
    fn get_pos(&self, id: EntityId) -> Option<Vec2> {
        self.positions.get(&id).copied().map(Vec2::canonicalized)
    }

    fn get_hp_bp(&self, id: EntityId) -> Option<i64> {
        self.hp_bp.get(&id).copied()
    }

    fn get_input(&self, player_id: u8) -> Option<ScriptInputState> {
        self.inputs.get(&player_id).copied()
    }

    fn get_component_json(&self, id: EntityId, component: &str) -> Option<String> {
        self.components
            .get(&id)
            .and_then(|map| map.get(component))
            .cloned()
    }

    fn component_schema(&self, component: &str) -> Option<ScriptComponentSchema> {
        self.component_schemas.get(component).cloned()
    }

    fn query_radius(
        &self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Vec<EntityId> {
        let r_sq = radius * radius;
        let mut hits = Vec::new();
        // `self.positions` is a `BTreeMap`, so iteration is strictly ascending by `EntityId`.
        for (&id, &pos) in &self.positions {
            if !tag.is_empty() && !self.tags.get(&id).is_some_and(|set| set.contains(tag)) {
                continue;
            }
            let dx = pos.x - center.x;
            let dy = pos.y - center.y;
            if dx * dx + dy * dy <= r_sq {
                hits.push(id);
                if hits.len() >= max_results as usize {
                    break;
                }
            }
        }
        hits
    }

    fn query_aabb(&self, bounds: ScriptAabb, tag: &str, max_results: u32) -> Vec<EntityId> {
        let mut hits = Vec::new();
        for (&id, &pos) in &self.positions {
            if !tag.is_empty() && !self.tags.get(&id).is_some_and(|set| set.contains(tag)) {
                continue;
            }
            if bounds.contains(pos) {
                hits.push(id);
                if hits.len() >= max_results as usize {
                    break;
                }
            }
        }
        hits
    }

    fn query_tag(&self, tag: &str, max_results: u32) -> Vec<EntityId> {
        let mut hits = Vec::new();
        for (&id, set) in &self.tags {
            if tag.is_empty() || set.contains(tag) {
                hits.push(id);
                if hits.len() >= max_results as usize {
                    break;
                }
            }
        }
        hits
    }

    fn query_raycast(
        &self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Vec<ScriptRaycastHit> {
        let Some(norm_dir) = dir.try_normalize() else {
            return Vec::new();
        };
        let mut hits = Vec::new();
        for (&id, &col) in &self.colliders {
            if !tag.is_empty() && !self.tags.get(&id).is_some_and(|s| s.contains(tag)) {
                continue;
            }
            let Some(&center) = self.positions.get(&id) else {
                continue;
            };
            if let Some((distance, point, normal)) =
                raycast_shape(origin, norm_dir, max_distance, center, col)
            {
                hits.push(ScriptRaycastHit {
                    entity: id,
                    distance,
                    point,
                    normal,
                    is_sensor: false,
                });
            }
        }
        hits.sort_by_key(|h| (canonicalize_f32(h.distance).to_bits(), h.entity));
        hits.truncate(max_results as usize);
        hits
    }

    fn query_shapecast(
        &self,
        origin: Vec2,
        dir: Vec2,
        shape: ScriptCastShape,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Vec<ScriptShapeCastHit> {
        let Some(norm_dir) = dir.try_normalize() else {
            return Vec::new();
        };
        let mut hits = Vec::new();
        for (&id, &col) in &self.colliders {
            if !tag.is_empty() && !self.tags.get(&id).is_some_and(|s| s.contains(tag)) {
                continue;
            }
            let Some(&center) = self.positions.get(&id) else {
                continue;
            };
            let expanded = expand_cast_shape(col, shape);
            if let Some((distance, point, normal)) =
                raycast_shape(origin, norm_dir, max_distance, center, expanded)
            {
                hits.push(ScriptShapeCastHit {
                    entity: id,
                    distance,
                    point,
                    normal,
                    is_sensor: false,
                });
            }
        }
        hits.sort_by_key(|h| (canonicalize_f32(h.distance).to_bits(), h.entity));
        hits.truncate(max_results as usize);
        hits
    }

    fn read_bus_events(&self, kind: &str, since_seq: u64, max_results: u32) -> Vec<ScriptBusEvent> {
        let mut out: Vec<ScriptBusEvent> = self
            .bus_events
            .iter()
            .filter(|ev| ev.seq >= since_seq && (kind.is_empty() || ev.kind == kind))
            .cloned()
            .collect();
        out.sort_by(|a, b| (a.tick, a.seq, &a.kind).cmp(&(b.tick, b.seq, &b.kind)));
        out.truncate(max_results as usize);
        out
    }

    fn rng_next_u32(&mut self, stream: u32) -> u32 {
        let counter = self.rng_counters.entry(stream).or_insert(0);
        let draw = *counter;
        *counter = counter.wrapping_add(1);
        let mut rng = aetheria_math::RngStream::new(
            self.rng_seed,
            aetheria_math::RngSubsystem::Script(stream),
            Tick::new(u64::from(draw)),
        );
        rng.next_u32()
    }

    fn to_owned_snapshot(&self) -> OwnedScriptWorld {
        self.clone()
    }
}

/// Read-only world query and RNG interface exposed to scripts via [`HostGuard`] and [`ScriptHostApi`].
///
/// Covers both `aetheria:sim@0.1.0` (ADR-0003 §2) and `aetheria:sim@0.2.0` (ADR-0010 §3).
pub trait ScriptWorldView {
    /// Returns the world-space position of `id`, if alive and positioned.
    fn get_pos(&self, id: EntityId) -> Option<Vec2>;

    /// Returns current HP in basis points for `id`, if alive and possessing health.
    fn get_hp_bp(&self, id: EntityId) -> Option<i64>;

    /// Returns quantized input state for `player_id` (`aetheria:sim@0.2.0`).
    fn get_input(&self, _player_id: u8) -> Option<ScriptInputState> {
        None
    }

    /// Returns canonical JSON for `component` on `id` (`aetheria:sim@0.2.0`).
    fn get_component_json(&self, _id: EntityId, _component: &str) -> Option<String> {
        None
    }

    /// Returns schema metadata for `component` to validate `patch-component-json`.
    fn component_schema(&self, _component: &str) -> Option<ScriptComponentSchema> {
        None
    }

    /// Returns entities within `radius` of `center` matching `tag`, capped at `max_results`.
    fn query_radius(&self, center: Vec2, radius: f32, tag: &str, max_results: u32)
    -> Vec<EntityId>;

    /// Returns entities inside `bounds` matching `tag`, capped at `max_results`.
    fn query_aabb(&self, _bounds: ScriptAabb, _tag: &str, _max_results: u32) -> Vec<EntityId> {
        Vec::new()
    }

    /// Returns entities carrying `tag`, capped at `max_results`.
    fn query_tag(&self, _tag: &str, _max_results: u32) -> Vec<EntityId> {
        Vec::new()
    }

    /// Casts a ray from `origin` along `dir` up to `max_distance`, returning hits sorted
    /// canonically by `(distance.to_bits(), entity)`.
    fn query_raycast(
        &self,
        _origin: Vec2,
        _dir: Vec2,
        _max_distance: f32,
        _tag: &str,
        _max_results: u32,
    ) -> Vec<ScriptRaycastHit> {
        Vec::new()
    }

    /// Sweeps `shape` from `origin` along `dir` up to `max_distance`, returning hits sorted
    /// canonically by `(distance.to_bits(), entity)`.
    fn query_shapecast(
        &self,
        _origin: Vec2,
        _dir: Vec2,
        _shape: ScriptCastShape,
        _max_distance: f32,
        _tag: &str,
        _max_results: u32,
    ) -> Vec<ScriptShapeCastHit> {
        Vec::new()
    }

    /// Reads retained bus events matching `kind` (empty = all kinds) with `seq >= since_seq`.
    fn read_bus_events(
        &self,
        _kind: &str,
        _since_seq: u64,
        _max_results: u32,
    ) -> Vec<ScriptBusEvent> {
        Vec::new()
    }

    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)`.
    fn rng_next_u32(&mut self, stream: u32) -> u32;

    /// Exports an owned `'static` snapshot for native `wasmtime` execution (zero `unsafe`).
    fn to_owned_snapshot(&self) -> OwnedScriptWorld {
        OwnedScriptWorld::default()
    }
}

/// Unified host validation & intent-queuing interface shared across `WasmtimeScriptHost`,
/// browser `WebAssembly.Instance` bridges, and [`StaticGuestPlugin`] (ADR-0010 §3–§4).
pub trait ScriptHostApi {
    // --- @0.1.0 backward-compatible read queries (`ReadWorld`) ---
    /// Reads an entity's world-space position (`ReadWorld`).
    fn get_pos(&mut self, id: EntityId) -> Result<Option<Vec2>, ScriptError>;

    /// Reads an entity's HP in basis points (`ReadWorld`).
    fn get_hp_bp(&mut self, id: EntityId) -> Result<Option<i64>, ScriptError>;

    // --- @0.2.0 read-only world & input queries (`ReadWorld`) ---
    /// Reads a player's quantized input state (`ReadWorld`).
    fn get_input(&mut self, player_id: u8) -> Result<Option<ScriptInputState>, ScriptError>;

    /// Reads a component's canonical JSON representation (`ReadWorld`).
    fn get_component_json(
        &mut self,
        id: EntityId,
        component: &str,
    ) -> Result<Option<String>, ScriptError>;

    /// Executes a bounded radius query (`ReadWorld`).
    fn query_radius(
        &mut self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError>;

    /// Executes a bounded AABB query (`ReadWorld`).
    fn query_aabb(
        &mut self,
        bounds: ScriptAabb,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError>;

    /// Executes a bounded tag query (`ReadWorld`).
    fn query_tag(&mut self, tag: &str, max_results: u32) -> Result<Vec<EntityId>, ScriptError>;

    /// Executes a bounded read-only raycast query (`ReadWorld`).
    fn query_raycast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptRaycastHit>, ScriptError>;

    /// Executes a bounded read-only swept shape-cast query (`ReadWorld`).
    fn query_shapecast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        shape: ScriptCastShape,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptShapeCastHit>, ScriptError>;

    /// Reads bounded event bus records matching `kind` with `seq >= since_seq` (`ReadWorld`).
    fn read_bus_events(
        &mut self,
        kind: &str,
        since_seq: u64,
        max_results: u32,
    ) -> Result<Vec<ScriptBusEvent>, ScriptError>;

    // --- @0.2.0 explicit mutation intents ---
    /// Queues a `spawn-prefab` intent (`SpawnPrefab`).
    fn spawn_prefab(&mut self, prefab: &str, pos: Vec2) -> Result<Option<EntityId>, ScriptError>;

    /// Queues a `despawn` intent (`Despawn`).
    fn despawn(&mut self, id: EntityId) -> Result<(), ScriptError>;

    /// Validates against the ECS component schema and queues a `patch-component-json` intent (`MutateWorld`).
    fn patch_component_json(
        &mut self,
        id: EntityId,
        component: &str,
        patch_json: &str,
    ) -> Result<(), ScriptError>;

    /// Queues an `apply-impulse` intent (`ApplyImpulse`).
    fn apply_impulse(&mut self, id: EntityId, dx: f32, dy: f32) -> Result<(), ScriptError>;

    /// Queues a `request-level-transition` intent (`LevelFlow`).
    fn request_level_transition(
        &mut self,
        level_id: &str,
        entry_spawn: &str,
    ) -> Result<(), ScriptError>;

    // --- Authoritative events & presentation/UI signals ---
    /// Queues an `emit-event` intent (`EmitEvent`).
    fn emit_event(&mut self, kind: &str, payload_json: &str) -> Result<(), ScriptError>;

    /// Queues an `emit-cue` presentation intent (`EmitCue`).
    fn emit_cue(&mut self, cue_id: &str, pos: Vec2, intensity: f32) -> Result<(), ScriptError>;

    /// Queues an `emit-ui-signal` intent (`EmitUiSignal`).
    fn emit_ui_signal(&mut self, key: &str, value_json: &str) -> Result<(), ScriptError>;

    // --- Deterministic subsystem PRNG ---
    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)` (`Rng`).
    fn rng_next_u32(&mut self, stream: u32) -> Result<u32, ScriptError>;

    // --- Bounded persistent script key-value store ---
    /// Reads a bounded script key-value entry (`ReadWorld`).
    fn kv_get(&mut self, _key: &str) -> Result<Option<Vec<u8>>, ScriptError> {
        Err(ScriptError::ValidationFailed(
            "kv_get unsupported".to_string(),
        ))
    }

    /// Writes a bounded script key-value entry (`MutateWorld`).
    fn kv_set(&mut self, _key: &str, _value: &[u8]) -> Result<(), ScriptError> {
        Err(ScriptError::ValidationFailed(
            "kv_set unsupported".to_string(),
        ))
    }
}

/// Zero-overhead statically linked guest script trait compiled directly into release binaries
/// (ADR-0010 §4). Executes through the exact same [`ScriptHostApi`] layer as `WasmtimeScriptHost`.
pub trait StaticGuestPlugin: Send + Sync {
    /// Stable plugin identifier matching `[scripts.<id>]` in `game.toml`.
    fn id(&self) -> &'static str;

    /// Invoked once when entering or loading `level_id`.
    fn on_load(&mut self, host: &mut dyn ScriptHostApi, level_id: &str) -> Result<(), ScriptError>;

    /// Invoked once per deterministic simulation tick.
    fn on_tick(
        &mut self,
        host: &mut dyn ScriptHostApi,
        tick: u64,
        dt_ticks: u32,
    ) -> Result<(), ScriptError>;
}

/// Narrow execution trait implemented by Tier-2 Wasmtime modules, [`crate::StaticPluginHost`],
/// and test/mock hosts.
pub trait ScriptHost: Send {
    /// Returns static module metadata (ID, hash, fuel budget, priority, capabilities).
    fn meta(&self) -> &ScriptModuleMeta;

    /// Optional `aetheria:sim@0.2.0` level-load hook. Defaults to a no-op for `@0.1.0` modules.
    fn on_load(&mut self, _level_id: &str, _guard: &mut HostGuard<'_>) -> Result<(), ScriptError> {
        Ok(())
    }

    /// Executes one deterministic simulation tick through the capability-gated `guard`.
    fn on_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        guard: &mut HostGuard<'_>,
    ) -> Result<(), ScriptError>;
}
