//! Typed [`GuestHost`] wrapper over [`aetheria_script::ScriptHostApi`] aligned with WIT
//! `aetheria:sim@0.2.0`, spatial/ray/shape queries, event bus reads, and bounded KV helpers.

use aetheria_ecs::EntityId;
use aetheria_math::Vec2;
use aetheria_script::{
    ScriptAabb, ScriptBusEvent, ScriptCastShape, ScriptError, ScriptHostApi, ScriptInputState,
    ScriptRaycastHit, ScriptShapeCastHit,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

/// Serialization or deserialization error surfaced when encoding/decoding typed guest payloads.
#[derive(Debug, Error)]
pub enum GuestCodecError {
    /// Failed to decode a JSON component or KV payload into the requested Rust type.
    #[error("guest SDK JSON decode failed for `{context}`: {source}")]
    JsonDecode {
        /// Component name, KV key, or payload context.
        context: String,
        /// Underlying `serde_json` error.
        #[source]
        source: serde_json::Error,
    },
    /// Failed to encode a Rust payload into canonical JSON.
    #[error("guest SDK JSON encode failed for `{context}`: {source}")]
    JsonEncode {
        /// Component name, KV key, or payload context.
        context: String,
        /// Underlying `serde_json` error.
        #[source]
        source: serde_json::Error,
    },
}

impl From<GuestCodecError> for ScriptError {
    fn from(err: GuestCodecError) -> Self {
        Self::ValidationFailed(err.to_string())
    }
}

/// Ergonomic, typed wrapper over `&mut dyn ScriptHostApi` exposed to [`crate::GuestPlugin`]
/// implementations.
pub struct GuestHost<'a> {
    api: &'a mut dyn ScriptHostApi,
}

impl<'a> GuestHost<'a> {
    /// Wraps an active [`ScriptHostApi`] session.
    pub fn new(api: &'a mut dyn ScriptHostApi) -> Self {
        Self { api }
    }

    /// Borrows the underlying raw [`ScriptHostApi`] boundary.
    pub fn raw_mut(&mut self) -> &mut dyn ScriptHostApi {
        self.api
    }

    /// Reads an entity's world-space position (`ReadWorld`).
    pub fn get_pos(&mut self, id: EntityId) -> Result<Option<Vec2>, ScriptError> {
        self.api.get_pos(id)
    }

    /// Reads an entity's HP in basis points (`ReadWorld`).
    pub fn get_hp_bp(&mut self, id: EntityId) -> Result<Option<i64>, ScriptError> {
        self.api.get_hp_bp(id)
    }

    /// Reads a player's quantized input snapshot (`ReadWorld`).
    pub fn get_input(&mut self, player_id: u8) -> Result<Option<ScriptInputState>, ScriptError> {
        self.api.get_input(player_id)
    }

    /// Reads a component's raw canonical JSON representation (`ReadWorld`).
    pub fn get_component_json(
        &mut self,
        id: EntityId,
        component: &str,
    ) -> Result<Option<String>, ScriptError> {
        self.api.get_component_json(id, component)
    }

    /// Reads and deserializes a typed ECS component from canonical JSON (`ReadWorld`).
    pub fn get_component<T: DeserializeOwned>(
        &mut self,
        id: EntityId,
        component: &str,
    ) -> Result<Option<T>, ScriptError> {
        let Some(raw) = self.api.get_component_json(id, component)? else {
            return Ok(None);
        };
        let parsed =
            serde_json::from_str::<T>(&raw).map_err(|source| GuestCodecError::JsonDecode {
                context: format!("component `{component}` on {id}"),
                source,
            })?;
        Ok(Some(parsed))
    }

    /// Serializes a typed patch and queues a schema-validated `patch-component-json` intent (`MutateWorld`).
    pub fn patch_component<T: Serialize>(
        &mut self,
        id: EntityId,
        component: &str,
        patch: &T,
    ) -> Result<(), ScriptError> {
        let encoded =
            serde_json::to_string(patch).map_err(|source| GuestCodecError::JsonEncode {
                context: format!("component `{component}` on {id}"),
                source,
            })?;
        self.api.patch_component_json(id, component, &encoded)
    }

    /// Validates and queues a raw `patch-component-json` intent (`MutateWorld`).
    pub fn patch_component_json(
        &mut self,
        id: EntityId,
        component: &str,
        patch_json: &str,
    ) -> Result<(), ScriptError> {
        self.api.patch_component_json(id, component, patch_json)
    }

    /// Reads a raw byte entry from the bounded script key-value store (`ReadWorld`).
    pub fn kv_get(&mut self, key: &str) -> Result<Option<Vec<u8>>, ScriptError> {
        self.api.kv_get(key)
    }

    /// Writes a raw byte entry into the bounded script key-value store (`MutateWorld`).
    pub fn kv_set(&mut self, key: &str, value: &[u8]) -> Result<(), ScriptError> {
        self.api.kv_set(key, value)
    }

    /// Reads and JSON-deserializes a typed value from the bounded script KV store (`ReadWorld`).
    pub fn kv_get_json<T: DeserializeOwned>(
        &mut self,
        key: &str,
    ) -> Result<Option<T>, ScriptError> {
        let Some(bytes) = self.api.kv_get(key)? else {
            return Ok(None);
        };
        let parsed =
            serde_json::from_slice::<T>(&bytes).map_err(|source| GuestCodecError::JsonDecode {
                context: format!("kv `{key}`"),
                source,
            })?;
        Ok(Some(parsed))
    }

    /// JSON-serializes and writes a typed value into the bounded script KV store (`MutateWorld`).
    pub fn kv_set_json<T: Serialize>(&mut self, key: &str, val: &T) -> Result<(), ScriptError> {
        let bytes = serde_json::to_vec(val).map_err(|source| GuestCodecError::JsonEncode {
            context: format!("kv `{key}`"),
            source,
        })?;
        self.api.kv_set(key, &bytes)
    }

    /// Executes a bounded radius query (`ReadWorld`).
    pub fn query_radius(
        &mut self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        self.api.query_radius(center, radius, tag, max_results)
    }

    /// Executes a bounded AABB query (`ReadWorld`).
    pub fn query_aabb(
        &mut self,
        bounds: ScriptAabb,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError> {
        self.api.query_aabb(bounds, tag, max_results)
    }

    /// Executes a bounded tag query (`ReadWorld`).
    pub fn query_tag(&mut self, tag: &str, max_results: u32) -> Result<Vec<EntityId>, ScriptError> {
        self.api.query_tag(tag, max_results)
    }

    /// Executes a bounded read-only raycast query (`ReadWorld`).
    pub fn query_raycast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptRaycastHit>, ScriptError> {
        self.api
            .query_raycast(origin, dir, max_distance, tag, max_results)
    }

    /// Executes a bounded read-only swept shape-cast query (`ReadWorld`).
    pub fn query_shapecast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        shape: ScriptCastShape,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptShapeCastHit>, ScriptError> {
        self.api
            .query_shapecast(origin, dir, shape, max_distance, tag, max_results)
    }

    /// Reads bounded event bus records matching `kind` with `seq >= since_seq` (`ReadWorld`).
    pub fn read_bus_events(
        &mut self,
        kind: &str,
        since_seq: u64,
        max_results: u32,
    ) -> Result<Vec<ScriptBusEvent>, ScriptError> {
        self.api.read_bus_events(kind, since_seq, max_results)
    }

    /// Queues a `spawn-prefab` intent (`SpawnPrefab`).
    pub fn spawn_prefab(
        &mut self,
        prefab: &str,
        pos: Vec2,
    ) -> Result<Option<EntityId>, ScriptError> {
        self.api.spawn_prefab(prefab, pos)
    }

    /// Queues a `despawn` intent (`Despawn`).
    pub fn despawn(&mut self, id: EntityId) -> Result<(), ScriptError> {
        self.api.despawn(id)
    }

    /// Queues an `apply-impulse` intent (`ApplyImpulse`).
    pub fn apply_impulse(&mut self, id: EntityId, dx: f32, dy: f32) -> Result<(), ScriptError> {
        self.api.apply_impulse(id, dx, dy)
    }

    /// Queues a `request-level-transition` intent (`LevelFlow`).
    pub fn request_level_transition(
        &mut self,
        level_id: &str,
        entry_spawn: &str,
    ) -> Result<(), ScriptError> {
        self.api.request_level_transition(level_id, entry_spawn)
    }

    /// Queues an `emit-event` intent with a raw JSON payload (`EmitEvent`).
    pub fn emit_event(&mut self, kind: &str, payload_json: &str) -> Result<(), ScriptError> {
        self.api.emit_event(kind, payload_json)
    }

    /// Serializes `payload` and queues an `emit-event` intent (`EmitEvent`).
    pub fn emit_event_json<T: Serialize>(
        &mut self,
        kind: &str,
        payload: &T,
    ) -> Result<(), ScriptError> {
        let encoded =
            serde_json::to_string(payload).map_err(|source| GuestCodecError::JsonEncode {
                context: format!("event `{kind}`"),
                source,
            })?;
        self.api.emit_event(kind, &encoded)
    }

    /// Queues an `emit-cue` presentation intent (`EmitCue`).
    pub fn emit_cue(&mut self, cue_id: &str, pos: Vec2, intensity: f32) -> Result<(), ScriptError> {
        self.api.emit_cue(cue_id, pos, intensity)
    }

    /// Queues an `emit-ui-signal` intent with a raw JSON payload (`EmitUiSignal`).
    pub fn emit_ui_signal(&mut self, key: &str, value_json: &str) -> Result<(), ScriptError> {
        self.api.emit_ui_signal(key, value_json)
    }

    /// Serializes `value` and queues an `emit-ui-signal` intent (`EmitUiSignal`).
    pub fn emit_ui_signal_json<T: Serialize>(
        &mut self,
        key: &str,
        value: &T,
    ) -> Result<(), ScriptError> {
        let encoded =
            serde_json::to_string(value).map_err(|source| GuestCodecError::JsonEncode {
                context: format!("ui_signal `{key}`"),
                source,
            })?;
        self.api.emit_ui_signal(key, &encoded)
    }

    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)` (`Rng`).
    pub fn rng_next_u32(&mut self, stream: u32) -> Result<u32, ScriptError> {
        self.api.rng_next_u32(stream)
    }
}
