//! Native-only deterministic `wasmtime` Tier-2 script host (`ADR-0003`).
//!
//! Instantiates modules cleanly per tick (zero hidden mutable guest globals across
//! ticks or rewinds), applies all ADR-0003 §1 deterministic `Config` settings and
//! `StoreLimits`, and enforces every [`HostGuard`] invariant with **zero `unsafe` code**
//! using an owned `'static` [`OwnedScriptWorld`] snapshot inside `wasmtime::Store`.

use std::collections::BTreeSet;

use aetheria_ecs::EntityId;
use aetheria_math::{StateHash, Tick, Vec2, canonicalize_f32};
use wasmtime::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
};

use crate::guard::HostGuard;
use crate::types::{
    OwnedScriptWorld, ScriptCapability, ScriptError, ScriptHost, ScriptIntent, ScriptLimits,
    ScriptModuleMeta, ScriptTickOutput, ScriptViolation, ScriptWorldView,
};
use crate::wasmtime_config::WasmtimeHostConfig;

/// Wasm import module namespace matching the canonical host boundary.
pub const HOST_MODULE_NAME: &str = "aetheria_host";

/// Builds a deterministic [`wasmtime::Engine`] from [`WasmtimeHostConfig`].
///
/// Enforces ADR-0003 §1 settings:
/// - `cranelift_nan_canonicalization(true)`
/// - `relaxed_simd_deterministic(true)`
/// - `consume_fuel(true)`
/// - `epoch_interruption(false)`
/// - `memory_init_cow(false)`
/// - `wasm_threads` compiled out (feature omitted)
pub fn build_deterministic_engine(spec: &WasmtimeHostConfig) -> Result<Engine, ScriptError> {
    if !spec.is_deterministic() {
        return Err(ScriptError::ValidationFailed(
            "WasmtimeHostConfig violates ADR-0003 determinism requirements".to_string(),
        ));
    }

    let mut cfg = Config::new();
    cfg.cranelift_nan_canonicalization(spec.cranelift_nan_canonicalization);
    cfg.relaxed_simd_deterministic(spec.relaxed_simd_deterministic);
    cfg.consume_fuel(spec.consume_fuel);
    cfg.epoch_interruption(spec.epoch_interruption);
    cfg.memory_init_cow(spec.memory_init_cow);

    Engine::new(&cfg)
        .map_err(|e| ScriptError::ValidationFailed(format!("wasmtime Engine init: {e}")))
}

/// Builds canonical [`wasmtime::StoreLimits`] from [`ScriptLimits`] (16 MiB cap by default).
#[must_use]
pub fn default_store_limits(limits: &ScriptLimits) -> StoreLimits {
    StoreLimitsBuilder::new()
        .memory_size(limits.max_linear_memory_bytes)
        .table_elements(limits.max_table_elements as usize)
        .instances(limits.max_instances as usize)
        .memories(limits.max_memories as usize)
        .tables(limits.max_tables as usize)
        .trap_on_grow_failure(false)
        .build()
}

struct OwnedHostState {
    meta: ScriptModuleMeta,
    script_limits: ScriptLimits,
    world: OwnedScriptWorld,
    tick: Tick,
    fuel_budget: u64,
    host_fuel_used: u64,
    events_emitted: u32,
    pending_intents: Vec<ScriptIntent>,
    violations: Vec<ScriptViolation>,
    store_limits: StoreLimits,
    first_error: Option<ScriptError>,
}

impl OwnedHostState {
    fn fail(&mut self, err: ScriptError) -> wasmtime::Error {
        let msg = err.to_string();
        if self.first_error.is_none() {
            self.first_error = Some(err);
        }
        wasmtime::Error::msg(msg)
    }

    fn require_capability(&mut self, capability: ScriptCapability) -> Result<(), wasmtime::Error> {
        if self.meta.has_capability(capability) {
            return Ok(());
        }
        let err = ScriptError::CapabilityDenied {
            module_id: self.meta.module_id.clone(),
            capability,
        };
        Err(self.fail(err))
    }

    fn validate_f32(&mut self, value: f32, field: &str) -> Result<f32, wasmtime::Error> {
        if !value.is_finite() {
            let err = ScriptError::InvalidFloat {
                field: field.to_string(),
                value_bits: value.to_bits(),
            };
            self.violations.push(ScriptViolation {
                rule_id: "script_invalid_float".to_string(),
                module_id: self.meta.module_id.clone(),
                tick: self.tick,
                fuel_consumed: self.host_fuel_used,
                detail: err.to_string(),
            });
            return Err(self.fail(err));
        }
        Ok(canonicalize_f32(value))
    }

    fn validate_vec2(&mut self, v: Vec2, field: &str) -> Result<Vec2, wasmtime::Error> {
        let x = self.validate_f32(v.x, &format!("{field}.x"))?;
        let y = self.validate_f32(v.y, &format!("{field}.y"))?;
        Ok(Vec2::new(x, y))
    }

    fn charge_host_fuel(&mut self, amount: u64) -> Result<(), wasmtime::Error> {
        let next = self.host_fuel_used.saturating_add(amount);
        if next > self.fuel_budget {
            self.host_fuel_used = next;
            let err = ScriptError::FuelExhausted {
                module_id: self.meta.module_id.clone(),
                tick: self.tick,
                fuel_budget: self.fuel_budget,
                fuel_consumed: next,
            };
            self.violations.push(ScriptViolation {
                rule_id: "script_fuel_exhausted".to_string(),
                module_id: self.meta.module_id.clone(),
                tick: self.tick,
                fuel_consumed: next,
                detail: err.to_string(),
            });
            return Err(self.fail(err));
        }
        self.host_fuel_used = next;
        Ok(())
    }
}

/// Sandboxed, stateless-per-tick Tier-2 WebAssembly host implementing [`ScriptHost`].
pub struct WasmtimeScriptHost {
    meta: ScriptModuleMeta,
    engine: Engine,
    module: Module,
    config: WasmtimeHostConfig,
}

impl WasmtimeScriptHost {
    /// Compiles `wasm_bytes` into a sandboxed [`WasmtimeScriptHost`], computing `blake3_hash`
    /// automatically from `wasm_bytes`.
    pub fn from_wasm_bytes(
        module_id: impl Into<String>,
        wasm_bytes: &[u8],
        capabilities: BTreeSet<ScriptCapability>,
        fuel_per_tick: u64,
        config: WasmtimeHostConfig,
    ) -> Result<Self, ScriptError> {
        let engine = build_deterministic_engine(&config)?;
        let module = Module::from_binary(&engine, wasm_bytes)
            .map_err(|e| ScriptError::ValidationFailed(format!("invalid wasm module: {e}")))?;
        let digest = blake3::hash(wasm_bytes);
        let meta = ScriptModuleMeta {
            module_id: module_id.into(),
            blake3_hash: StateHash::from_bytes(*digest.as_bytes()),
            fuel_per_tick: if fuel_per_tick == 0 {
                config.limits.default_fuel_per_tick
            } else {
                fuel_per_tick
            },
            capabilities,
        };
        Ok(Self {
            meta,
            engine,
            module,
            config,
        })
    }

    /// Creates a [`WasmtimeScriptHost`] reusing a shared compiled [`Engine`].
    pub fn from_module(
        meta: ScriptModuleMeta,
        engine: Engine,
        module: Module,
        config: WasmtimeHostConfig,
    ) -> Self {
        Self {
            meta,
            engine,
            module,
            config,
        }
    }

    /// Returns the active [`WasmtimeHostConfig`].
    #[must_use]
    pub const fn config(&self) -> &WasmtimeHostConfig {
        &self.config
    }

    /// Executes one tick directly against an owned [`OwnedScriptWorld`] snapshot.
    pub fn execute_tick_owned(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        world: OwnedScriptWorld,
    ) -> ScriptTickOutput {
        let fuel_budget = if self.meta.fuel_per_tick == 0 {
            self.config.limits.default_fuel_per_tick
        } else {
            self.meta.fuel_per_tick
        };
        let (res, intents, violations, fuel_consumed) =
            self.run_inner(tick, dt_ticks, world, fuel_budget);

        match res {
            Ok(()) => ScriptTickOutput {
                module_id: self.meta.module_id.clone(),
                intents,
                violations,
                fuel_consumed,
            },
            Err(err) => {
                let mut final_violations = violations;
                let rule_id = match err {
                    ScriptError::FuelExhausted { .. } => "script_fuel_exhausted",
                    ScriptError::InvalidFloat { .. } => "script_invalid_float",
                    _ => "script_trapped",
                };
                if !final_violations.iter().any(|v| v.rule_id == rule_id) {
                    final_violations.push(ScriptViolation {
                        rule_id: rule_id.to_string(),
                        module_id: self.meta.module_id.clone(),
                        tick,
                        fuel_consumed,
                        detail: err.to_string(),
                    });
                }
                ScriptTickOutput {
                    module_id: self.meta.module_id.clone(),
                    intents: Vec::new(),
                    violations: final_violations,
                    fuel_consumed,
                }
            }
        }
    }

    /// Convenience helper executing one tick end-to-end through a fresh [`HostGuard`].
    pub fn execute_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        world: &mut dyn ScriptWorldView,
    ) -> ScriptTickOutput {
        let meta = self.meta.clone();
        let limits = self.config.limits.clone();
        let mut guard = HostGuard::new(&meta, &limits, world, tick);
        let res = self.on_tick(tick, dt_ticks, &mut guard);
        guard.finish(res)
    }

    fn run_inner(
        &self,
        tick: Tick,
        dt_ticks: u32,
        world: OwnedScriptWorld,
        fuel_budget: u64,
    ) -> (
        Result<(), ScriptError>,
        Vec<ScriptIntent>,
        Vec<ScriptViolation>,
        u64,
    ) {
        let state = OwnedHostState {
            meta: self.meta.clone(),
            script_limits: self.config.limits.clone(),
            world,
            tick,
            fuel_budget,
            host_fuel_used: 0,
            events_emitted: 0,
            pending_intents: Vec::new(),
            violations: Vec::new(),
            store_limits: default_store_limits(&self.config.limits),
            first_error: None,
        };

        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.store_limits);
        if let Err(e) = store.set_fuel(fuel_budget) {
            let err = ScriptError::Trapped {
                module_id: self.meta.module_id.clone(),
                tick,
                reason: format!("set_fuel failed: {e}"),
            };
            return (Err(err), Vec::new(), Vec::new(), 0);
        }

        let mut linker = Linker::new(&self.engine);
        if let Err(err) = register_host_imports(&mut linker) {
            return (Err(err), Vec::new(), Vec::new(), 0);
        }

        let instance = match linker.instantiate(&mut store, &self.module) {
            Ok(inst) => inst,
            Err(err) => {
                let classified = classify_wasm_error(&mut store, fuel_budget, err);
                let data = store.into_data();
                return (
                    Err(classified),
                    Vec::new(),
                    data.violations,
                    data.host_fuel_used,
                );
            }
        };

        let on_tick_fn = match instance.get_typed_func::<(u64, u32), i32>(&mut store, "on_tick") {
            Ok(f) => f,
            Err(e) => {
                let err = ScriptError::Trapped {
                    module_id: self.meta.module_id.clone(),
                    tick,
                    reason: format!("missing or ill-typed export `on_tick(u64, u32) -> i32`: {e}"),
                };
                let data = store.into_data();
                return (Err(err), Vec::new(), data.violations, data.host_fuel_used);
            }
        };

        let call_res = on_tick_fn.call(&mut store, (tick.as_u64(), dt_ticks));

        let remaining = store.get_fuel().unwrap_or(0);
        let wasm_fuel_used = fuel_budget.saturating_sub(remaining);

        let outcome = match call_res {
            Ok(0) => Ok(()),
            Ok(status) => Err(ScriptError::Trapped {
                module_id: self.meta.module_id.clone(),
                tick,
                reason: format!("guest `on_tick` returned non-zero status {status}"),
            }),
            Err(err) => Err(classify_wasm_error(&mut store, fuel_budget, err)),
        };

        let data = store.into_data();
        let total_fuel = data.host_fuel_used.max(wasm_fuel_used);
        match outcome {
            Ok(()) => (Ok(()), data.pending_intents, data.violations, total_fuel),
            Err(err) => (Err(err), Vec::new(), data.violations, total_fuel),
        }
    }
}

impl ScriptHost for WasmtimeScriptHost {
    fn meta(&self) -> &ScriptModuleMeta {
        &self.meta
    }

    fn on_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        guard: &mut HostGuard<'_>,
    ) -> Result<(), ScriptError> {
        let world_snapshot = guard.snapshot_world();
        let fuel_budget = guard.fuel_budget();
        let (res, intents, violations, fuel_consumed) =
            self.run_inner(tick, dt_ticks, world_snapshot, fuel_budget);
        guard.merge_vm_outcome(intents, violations, fuel_consumed);
        res
    }
}

fn classify_wasm_error(
    store: &mut Store<OwnedHostState>,
    fuel_budget: u64,
    err: wasmtime::Error,
) -> ScriptError {
    if let Some(first) = store.data_mut().first_error.take() {
        return first;
    }
    let module_id = store.data().meta.module_id.clone();
    let tick = store.data().tick;
    if err.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
        let consumed = fuel_budget.saturating_sub(store.get_fuel().unwrap_or(0));
        return ScriptError::FuelExhausted {
            module_id,
            tick,
            fuel_budget,
            fuel_consumed: consumed,
        };
    }
    ScriptError::Trapped {
        module_id,
        tick,
        reason: err.to_string(),
    }
}

fn get_guest_memory(caller: &mut Caller<'_, OwnedHostState>) -> Result<Memory, wasmtime::Error> {
    match caller.get_export("memory") {
        Some(wasmtime::Extern::Memory(mem)) => Ok(mem),
        _ => {
            let module_id = caller.data().meta.module_id.clone();
            let tick = caller.data().tick;
            Err(caller.data_mut().fail(ScriptError::Trapped {
                module_id,
                tick,
                reason: "guest module does not export linear `memory`".to_string(),
            }))
        }
    }
}

fn read_guest_str(
    caller: &mut Caller<'_, OwnedHostState>,
    ptr: u32,
    len: u32,
) -> Result<String, wasmtime::Error> {
    let mem = get_guest_memory(caller)?;
    let start = ptr as usize;
    let count = len as usize;
    let end = start.checked_add(count).ok_or_else(|| {
        let module_id = caller.data().meta.module_id.clone();
        let tick = caller.data().tick;
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest string pointer overflow".to_string(),
        })
    })?;
    let data = mem.data(&*caller);
    let mem_len = data.len();
    let Some(slice) = data.get(start..end) else {
        let module_id = caller.data().meta.module_id.clone();
        let tick = caller.data().tick;
        return Err(caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: format!("guest string read [{start}..{end}) out of bounds (len={mem_len})"),
        }));
    };
    let copied = slice.to_vec();
    String::from_utf8(copied).map_err(|_| {
        let module_id = caller.data().meta.module_id.clone();
        let tick = caller.data().tick;
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest string is not valid UTF-8".to_string(),
        })
    })
}

fn write_guest_bytes(
    caller: &mut Caller<'_, OwnedHostState>,
    ptr: u32,
    bytes: &[u8],
) -> Result<(), wasmtime::Error> {
    let mem = get_guest_memory(caller)?;
    let start = ptr as usize;
    let end = start.checked_add(bytes.len()).ok_or_else(|| {
        let module_id = caller.data().meta.module_id.clone();
        let tick = caller.data().tick;
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest write pointer overflow".to_string(),
        })
    })?;
    let data = mem.data_mut(&mut *caller);
    let Some(dest) = data.get_mut(start..end) else {
        let module_id = caller.data().meta.module_id.clone();
        let tick = caller.data().tick;
        return Err(caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest memory write out of bounds".to_string(),
        }));
    };
    dest.copy_from_slice(bytes);
    Ok(())
}

fn register_host_imports(linker: &mut Linker<OwnedHostState>) -> Result<(), ScriptError> {
    let map_err = |e: wasmtime::Error| ScriptError::ValidationFailed(format!("linker error: {e}"));

    // get_pos(index: u32, gen: u32, out_ptr: u32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_pos",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let s = caller.data_mut();
                s.require_capability(ScriptCapability::ReadWorld)?;
                s.charge_host_fuel(1)?;
                let maybe_pos = s.world.get_pos(EntityId::new(index, generation));
                if let Some(pos) = maybe_pos {
                    let mut buf = [0u8; 8];
                    buf[0..4].copy_from_slice(&pos.x.to_le_bytes());
                    buf[4..8].copy_from_slice(&pos.y.to_le_bytes());
                    write_guest_bytes(&mut caller, out_ptr, &buf)?;
                    Ok(1)
                } else {
                    Ok(0)
                }
            },
        )
        .map_err(map_err)?;

    // get_hp_bp(index: u32, gen: u32) -> i64
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_hp_bp",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32|
             -> Result<i64, wasmtime::Error> {
                let s = caller.data_mut();
                s.require_capability(ScriptCapability::ReadWorld)?;
                s.charge_host_fuel(1)?;
                Ok(s.world
                    .get_hp_bp(EntityId::new(index, generation))
                    .unwrap_or(i64::MIN))
            },
        )
        .map_err(map_err)?;

    // query_radius(cx, cy, radius, tag_ptr, tag_len, max_results, out_ptr) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_radius",
            |mut caller: Caller<'_, OwnedHostState>,
             cx: f32,
             cy: f32,
             radius: f32,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let ids = {
                    let s = caller.data_mut();
                    s.require_capability(ScriptCapability::ReadWorld)?;
                    s.charge_host_fuel(4)?;
                    let center = s.validate_vec2(Vec2::new(cx, cy), "query_radius.center")?;
                    let norm_radius = s.validate_f32(radius, "query_radius.radius")?;
                    if norm_radius < 0.0 {
                        return Err(s.fail(ScriptError::ValidationFailed(
                            "query_radius radius must be non-negative".to_string(),
                        )));
                    }
                    let clamped = max_results.min(s.script_limits.max_query_results);
                    let mut found = s.world.query_radius(center, norm_radius, &tag, clamped);
                    found.sort_unstable();
                    found.truncate(clamped as usize);
                    found
                };
                let mut buf = Vec::with_capacity(ids.len() * 8);
                for id in &ids {
                    buf.extend_from_slice(&id.index.to_le_bytes());
                    buf.extend_from_slice(&id.r#gen.to_le_bytes());
                }
                if !buf.is_empty() {
                    write_guest_bytes(&mut caller, out_ptr, &buf)?;
                }
                Ok(i32::try_from(ids.len()).unwrap_or(i32::MAX))
            },
        )
        .map_err(map_err)?;

    // apply_impulse(index: u32, gen: u32, dx: f32, dy: f32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "apply_impulse",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             dx: f32,
             dy: f32|
             -> Result<i32, wasmtime::Error> {
                let s = caller.data_mut();
                s.require_capability(ScriptCapability::ApplyImpulse)?;
                s.charge_host_fuel(2)?;
                let norm_dx = s.validate_f32(dx, "apply_impulse.dx")?;
                let norm_dy = s.validate_f32(dy, "apply_impulse.dy")?;
                s.pending_intents.push(ScriptIntent::ApplyImpulse {
                    entity: EntityId::new(index, generation),
                    dx: norm_dx,
                    dy: norm_dy,
                });
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // spawn_prefab(prefab_ptr: u32, prefab_len: u32, x: f32, y: f32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "spawn_prefab",
            |mut caller: Caller<'_, OwnedHostState>,
             prefab_ptr: u32,
             prefab_len: u32,
             x: f32,
             y: f32|
             -> Result<i32, wasmtime::Error> {
                let prefab = read_guest_str(&mut caller, prefab_ptr, prefab_len)?;
                let s = caller.data_mut();
                s.require_capability(ScriptCapability::SpawnPrefab)?;
                s.charge_host_fuel(4)?;
                let pos = s.validate_vec2(Vec2::new(x, y), "spawn_prefab.pos")?;
                s.pending_intents
                    .push(ScriptIntent::SpawnPrefab { prefab, pos });
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // emit_event(kind_ptr, kind_len, payload_ptr, payload_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "emit_event",
            |mut caller: Caller<'_, OwnedHostState>,
             kind_ptr: u32,
             kind_len: u32,
             payload_ptr: u32,
             payload_len: u32|
             -> Result<i32, wasmtime::Error> {
                let kind = read_guest_str(&mut caller, kind_ptr, kind_len)?;
                let payload = read_guest_str(&mut caller, payload_ptr, payload_len)?;
                let s = caller.data_mut();
                s.require_capability(ScriptCapability::EmitEvent)?;
                s.charge_host_fuel(2)?;
                if payload.len() > s.script_limits.max_event_bytes {
                    let err = ScriptError::PayloadTooLarge {
                        actual_bytes: payload.len(),
                        max_bytes: s.script_limits.max_event_bytes,
                    };
                    return Err(s.fail(err));
                }
                if s.events_emitted >= s.script_limits.max_events_per_tick {
                    let err = ScriptError::EventCapExceeded {
                        max_events: s.script_limits.max_events_per_tick,
                    };
                    return Err(s.fail(err));
                }
                s.events_emitted = s.events_emitted.saturating_add(1);
                s.pending_intents.push(ScriptIntent::EmitEvent {
                    kind,
                    payload_json: payload,
                });
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // rng_next_u32(stream: u32) -> u32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "rng_next_u32",
            |mut caller: Caller<'_, OwnedHostState>, stream: u32| -> Result<u32, wasmtime::Error> {
                let s = caller.data_mut();
                s.require_capability(ScriptCapability::Rng)?;
                s.charge_host_fuel(1)?;
                Ok(s.world.rng_next_u32(stream))
            },
        )
        .map_err(map_err)?;

    Ok(())
}
