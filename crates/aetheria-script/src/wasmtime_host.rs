//! Native-only deterministic `wasmtime` Tier-2 script host (`ADR-0003`, `ADR-0010`).
//!
//! Instantiates modules cleanly per tick (zero hidden mutable guest globals across
//! ticks or rewinds), applies all ADR-0003 §1 deterministic `Config` settings and
//! `StoreLimits`, and routes **every** `@0.1.0` and `@0.2.0` host import directly
//! through the unified [`ScriptHostCore`] / [`ScriptHostApi`] validation layer with
//! **zero `unsafe` code**.

use std::collections::BTreeSet;

use aetheria_ecs::EntityId;
use aetheria_math::{StateHash, Tick, Vec2};
use wasmtime::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
};

use crate::guard::HostGuard;
use crate::host_api::ScriptHostCore;
use crate::types::{
    OwnedScriptWorld, ScriptAabb, ScriptCapability, ScriptError, ScriptHost, ScriptHostApi,
    ScriptLimits, ScriptModuleMeta, ScriptTickOutput, ScriptWorldView,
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
    core: ScriptHostCore,
    world: OwnedScriptWorld,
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

    fn map_script_err<T>(&mut self, res: Result<T, ScriptError>) -> Result<T, wasmtime::Error> {
        match res {
            Ok(val) => Ok(val),
            Err(err) => Err(self.fail(err)),
        }
    }
}

type InitStoreError = Box<(ScriptError, ScriptTickOutput)>;
type InitStoreResult = Result<(Store<OwnedHostState>, wasmtime::Instance), InitStoreError>;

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
        Self::from_wasm_bytes_with_priority(
            module_id,
            wasm_bytes,
            capabilities,
            fuel_per_tick,
            0,
            config,
        )
    }

    /// Compiles `wasm_bytes` with an explicit canonical `script_priority`.
    pub fn from_wasm_bytes_with_priority(
        module_id: impl Into<String>,
        wasm_bytes: &[u8],
        capabilities: BTreeSet<ScriptCapability>,
        fuel_per_tick: u64,
        script_priority: i32,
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
            script_priority,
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

    /// Executes optional `on_load` directly against an owned [`OwnedScriptWorld`] snapshot.
    pub fn execute_load_owned(
        &mut self,
        level_id: &str,
        world: OwnedScriptWorld,
    ) -> ScriptTickOutput {
        let (res, out) = self.run_load_inner(level_id, world, self.meta.fuel_per_tick);
        if res.is_ok() {
            out
        } else {
            ScriptTickOutput {
                intents: Vec::new(),
                queued_intents: Vec::new(),
                ..out
            }
        }
    }

    /// Convenience helper executing optional `on_load` through a fresh [`HostGuard`].
    pub fn execute_load(
        &mut self,
        level_id: &str,
        world: &mut dyn ScriptWorldView,
    ) -> ScriptTickOutput {
        let meta = self.meta.clone();
        let limits = self.config.limits.clone();
        let mut guard = HostGuard::new(&meta, &limits, world, Tick::ZERO);
        let res = self.on_load(level_id, &mut guard);
        guard.finish(res)
    }

    /// Executes one tick directly against an owned [`OwnedScriptWorld`] snapshot.
    pub fn execute_tick_owned(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        world: OwnedScriptWorld,
    ) -> ScriptTickOutput {
        let (res, out) = self.run_tick_inner(tick, dt_ticks, world, self.meta.fuel_per_tick);
        if res.is_ok() {
            out
        } else {
            ScriptTickOutput {
                intents: Vec::new(),
                queued_intents: Vec::new(),
                ..out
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

    fn init_store(&self, tick: Tick, world: OwnedScriptWorld, fuel_budget: u64) -> InitStoreResult {
        let mut meta = self.meta.clone();
        let effective_budget = if fuel_budget == 0 {
            self.config.limits.default_fuel_per_tick
        } else {
            fuel_budget
        };
        meta.fuel_per_tick = effective_budget;

        let state = OwnedHostState {
            core: ScriptHostCore::new(meta.clone(), self.config.limits.clone(), tick),
            world,
            store_limits: default_store_limits(&self.config.limits),
            first_error: None,
        };

        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.store_limits);
        if let Err(e) = store.set_fuel(effective_budget) {
            let err = ScriptError::Trapped {
                module_id: meta.module_id,
                tick,
                reason: format!("set_fuel failed: {e}"),
            };
            let out = store.into_data().core.finish(Err(err.clone()));
            return Err(Box::new((err, out)));
        }

        let mut linker = Linker::new(&self.engine);
        if let Err(err) = register_host_imports(&mut linker) {
            let out = store.into_data().core.finish(Err(err.clone()));
            return Err(Box::new((err, out)));
        }

        match linker.instantiate(&mut store, &self.module) {
            Ok(inst) => Ok((store, inst)),
            Err(err) => {
                let classified = classify_wasm_error(&mut store, effective_budget, err);
                let out = store.into_data().core.finish(Err(classified.clone()));
                Err(Box::new((classified, out)))
            }
        }
    }

    fn run_load_inner(
        &self,
        level_id: &str,
        world: OwnedScriptWorld,
        fuel_budget: u64,
    ) -> (Result<(), ScriptError>, ScriptTickOutput) {
        let effective_budget = if fuel_budget == 0 {
            self.config.limits.default_fuel_per_tick
        } else {
            fuel_budget
        };
        let (mut store, instance) = match self.init_store(Tick::ZERO, world, effective_budget) {
            Ok(pair) => pair,
            Err(boxed) => {
                let (err, out) = *boxed;
                return (Err(err), out);
            }
        };

        // `@0.1.0` modules do not export `on_load`; treat absence as a clean no-op.
        let Some(export) = instance.get_export(&mut store, "on_load") else {
            let out = store.into_data().core.finish(Ok(()));
            return (Ok(()), out);
        };
        let Some(func) = export.into_func() else {
            let err = ScriptError::Trapped {
                module_id: self.meta.module_id.clone(),
                tick: Tick::ZERO,
                reason: "export `on_load` is not a function".to_string(),
            };
            let out = store.into_data().core.finish(Err(err.clone()));
            return (Err(err), out);
        };

        let call_outcome = if let Ok(on_load_str) = func.typed::<(i32, i32), i32>(&store) {
            let bytes = level_id.as_bytes();
            let ptr_res: Result<i32, ScriptError> = if let Ok(alloc) =
                instance.get_typed_func::<i32, i32>(&mut store, "alloc")
            {
                let len_i32 = i32::try_from(bytes.len()).unwrap_or(i32::MAX);
                match alloc.call(&mut store, len_i32) {
                    Ok(ptr) if ptr >= 0 => {
                        let mem = match instance.get_memory(&mut store, "memory") {
                            Some(m) => Ok(m),
                            None => Err(ScriptError::Trapped {
                                module_id: self.meta.module_id.clone(),
                                tick: Tick::ZERO,
                                reason: "guest module does not export linear `memory`".to_string(),
                            }),
                        };
                        match mem {
                            Ok(m) => {
                                let start = ptr as usize;
                                let end = start.checked_add(bytes.len());
                                let data = m.data_mut(&mut store);
                                match end.and_then(|e| data.get_mut(start..e)) {
                                    Some(dest) => {
                                        dest.copy_from_slice(bytes);
                                        Ok(ptr)
                                    }
                                    None => Err(ScriptError::Trapped {
                                        module_id: self.meta.module_id.clone(),
                                        tick: Tick::ZERO,
                                        reason: "guest `alloc` returned out-of-bounds pointer"
                                            .to_string(),
                                    }),
                                }
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Ok(ptr) => Err(ScriptError::Trapped {
                        module_id: self.meta.module_id.clone(),
                        tick: Tick::ZERO,
                        reason: format!("guest `alloc` failed with {ptr}"),
                    }),
                    Err(e) => Err(classify_wasm_error(&mut store, effective_budget, e)),
                }
            } else if bytes.is_empty() {
                Ok(0)
            } else {
                Err(ScriptError::Trapped {
                    module_id: self.meta.module_id.clone(),
                    tick: Tick::ZERO,
                    reason:
                        "guest `on_load(i32, i32) -> i32` requires exported `alloc(i32) -> i32`"
                            .to_string(),
                })
            };

            match ptr_res {
                Ok(ptr) => {
                    let len_i32 = i32::try_from(bytes.len()).unwrap_or(i32::MAX);
                    match on_load_str.call(&mut store, (ptr, len_i32)) {
                        Ok(0) => Ok(()),
                        Ok(status) => Err(ScriptError::Trapped {
                            module_id: self.meta.module_id.clone(),
                            tick: Tick::ZERO,
                            reason: format!("guest `on_load` returned non-zero status {status}"),
                        }),
                        Err(e) => Err(classify_wasm_error(&mut store, effective_budget, e)),
                    }
                }
                Err(err) => Err(err),
            }
        } else if let Ok(on_load_unit) = func.typed::<(), i32>(&store) {
            match on_load_unit.call(&mut store, ()) {
                Ok(0) => Ok(()),
                Ok(status) => Err(ScriptError::Trapped {
                    module_id: self.meta.module_id.clone(),
                    tick: Tick::ZERO,
                    reason: format!("guest `on_load` returned non-zero status {status}"),
                }),
                Err(e) => Err(classify_wasm_error(&mut store, effective_budget, e)),
            }
        } else {
            Err(ScriptError::Trapped {
                module_id: self.meta.module_id.clone(),
                tick: Tick::ZERO,
                reason: "export `on_load` must be `(i32, i32) -> i32` or `() -> i32`".to_string(),
            })
        };

        let remaining = store.get_fuel().unwrap_or(0);
        let wasm_fuel_used = effective_budget.saturating_sub(remaining);
        let mut data = store.into_data();
        data.core.sync_fuel_consumed(wasm_fuel_used);
        let out = data.core.finish(call_outcome.clone());
        (call_outcome, out)
    }

    fn run_tick_inner(
        &self,
        tick: Tick,
        dt_ticks: u32,
        world: OwnedScriptWorld,
        fuel_budget: u64,
    ) -> (Result<(), ScriptError>, ScriptTickOutput) {
        let effective_budget = if fuel_budget == 0 {
            self.config.limits.default_fuel_per_tick
        } else {
            fuel_budget
        };
        let (mut store, instance) = match self.init_store(tick, world, effective_budget) {
            Ok(pair) => pair,
            Err(boxed) => {
                let (err, out) = *boxed;
                return (Err(err), out);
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
                let out = store.into_data().core.finish(Err(err.clone()));
                return (Err(err), out);
            }
        };

        let call_res = on_tick_fn.call(&mut store, (tick.as_u64(), dt_ticks));

        let remaining = store.get_fuel().unwrap_or(0);
        let wasm_fuel_used = effective_budget.saturating_sub(remaining);

        let outcome = match call_res {
            Ok(0) => Ok(()),
            Ok(status) => Err(ScriptError::Trapped {
                module_id: self.meta.module_id.clone(),
                tick,
                reason: format!("guest `on_tick` returned non-zero status {status}"),
            }),
            Err(err) => Err(classify_wasm_error(&mut store, effective_budget, err)),
        };

        let mut data = store.into_data();
        data.core.sync_fuel_consumed(wasm_fuel_used);
        let out = data.core.finish(outcome.clone());
        (outcome, out)
    }
}

impl ScriptHost for WasmtimeScriptHost {
    fn meta(&self) -> &ScriptModuleMeta {
        &self.meta
    }

    fn on_load(&mut self, level_id: &str, guard: &mut HostGuard<'_>) -> Result<(), ScriptError> {
        let world_snapshot = guard.snapshot_world();
        let fuel_budget = guard.fuel_budget();
        let (res, out) = self.run_load_inner(level_id, world_snapshot, fuel_budget);
        guard.merge_vm_outcome(out.queued_intents, out.violations, out.fuel_consumed);
        res
    }

    fn on_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        guard: &mut HostGuard<'_>,
    ) -> Result<(), ScriptError> {
        let world_snapshot = guard.snapshot_world();
        let fuel_budget = guard.fuel_budget();
        let (res, out) = self.run_tick_inner(tick, dt_ticks, world_snapshot, fuel_budget);
        guard.merge_vm_outcome(out.queued_intents, out.violations, out.fuel_consumed);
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
    let module_id = store.data().core.meta().module_id.clone();
    let tick = store.data().core.tick();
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
            let module_id = caller.data().core.meta().module_id.clone();
            let tick = caller.data().core.tick();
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
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest string pointer overflow".to_string(),
        })
    })?;
    let data = mem.data(&*caller);
    let mem_len = data.len();
    let Some(slice) = data.get(start..end) else {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        return Err(caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: format!("guest string read [{start}..{end}) out of bounds (len={mem_len})"),
        }));
    };
    let copied = slice.to_vec();
    String::from_utf8(copied).map_err(|_| {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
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
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest write pointer overflow".to_string(),
        })
    })?;
    let data = mem.data_mut(&mut *caller);
    let Some(dest) = data.get_mut(start..end) else {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        return Err(caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest memory write out of bounds".to_string(),
        }));
    };
    dest.copy_from_slice(bytes);
    Ok(())
}

fn write_entity_ids(
    caller: &mut Caller<'_, OwnedHostState>,
    out_ptr: u32,
    ids: &[EntityId],
) -> Result<i32, wasmtime::Error> {
    if !ids.is_empty() {
        let mut buf = Vec::with_capacity(ids.len() * 8);
        for id in ids {
            buf.extend_from_slice(&id.index.to_le_bytes());
            buf.extend_from_slice(&id.r#gen.to_le_bytes());
        }
        write_guest_bytes(caller, out_ptr, &buf)?;
    }
    Ok(i32::try_from(ids.len()).unwrap_or(i32::MAX))
}

fn register_host_imports(linker: &mut Linker<OwnedHostState>) -> Result<(), ScriptError> {
    let map_err = |e: wasmtime::Error| ScriptError::ValidationFailed(format!("linker error: {e}"));

    // =========================================================================
    // aetheria:sim@0.1.0 imports (preserved for full backward compatibility)
    // =========================================================================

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
                let res = s
                    .core
                    .session(&mut s.world)
                    .get_pos(EntityId::new(index, generation));
                if let Some(pos) = s.map_script_err(res)? {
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
                let res = s
                    .core
                    .session(&mut s.world)
                    .get_hp_bp(EntityId::new(index, generation));
                Ok(s.map_script_err(res)?.unwrap_or(i64::MIN))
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
                    let res = s.core.session(&mut s.world).query_radius(
                        Vec2::new(cx, cy),
                        radius,
                        &tag,
                        max_results,
                    );
                    s.map_script_err(res)?
                };
                write_entity_ids(&mut caller, out_ptr, &ids)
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
                let res = s.core.session(&mut s.world).apply_impulse(
                    EntityId::new(index, generation),
                    dx,
                    dy,
                );
                s.map_script_err(res)?;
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
                let res = s
                    .core
                    .session(&mut s.world)
                    .spawn_prefab(&prefab, Vec2::new(x, y));
                s.map_script_err(res)?;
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
                let res = s.core.session(&mut s.world).emit_event(&kind, &payload);
                s.map_script_err(res)?;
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
                let res = s.core.session(&mut s.world).rng_next_u32(stream);
                s.map_script_err(res)
            },
        )
        .map_err(map_err)?;

    // =========================================================================
    // aetheria:sim@0.2.0 imports (ADR-0010 §3)
    // =========================================================================

    // get_input(player_id: u32, out_ptr: u32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_input",
            |mut caller: Caller<'_, OwnedHostState>,
             player_id: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let pid = u8::try_from(player_id).map_err(|_| {
                    caller
                        .data_mut()
                        .fail(ScriptError::ValidationFailed(format!(
                            "get_input player_id {player_id} exceeds u8::MAX"
                        )))
                })?;
                let s = caller.data_mut();
                let res = s.core.session(&mut s.world).get_input(pid);
                if let Some(input) = s.map_script_err(res)? {
                    let mut buf = [0u8; 12];
                    buf[0] = input.player_id;
                    buf[1] = input.move_x as u8;
                    buf[2] = input.move_y as u8;
                    buf[3] = 0;
                    buf[4..6].copy_from_slice(&input.aim_x.to_le_bytes());
                    buf[6..8].copy_from_slice(&input.aim_y.to_le_bytes());
                    buf[8..12].copy_from_slice(&input.action_bits.to_le_bytes());
                    write_guest_bytes(&mut caller, out_ptr, &buf)?;
                    Ok(1)
                } else {
                    Ok(0)
                }
            },
        )
        .map_err(map_err)?;

    // get_component_json(index, gen, comp_ptr, comp_len, out_ptr, out_cap) -> i32
    // Returns `-1` when absent, `-2` when `out_cap` is too small, or bytes written.
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_component_json",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             comp_ptr: u32,
             comp_len: u32,
             out_ptr: u32,
             out_cap: u32|
             -> Result<i32, wasmtime::Error> {
                let component = read_guest_str(&mut caller, comp_ptr, comp_len)?;
                let maybe_json = {
                    let s = caller.data_mut();
                    let res = s
                        .core
                        .session(&mut s.world)
                        .get_component_json(EntityId::new(index, generation), &component);
                    s.map_script_err(res)?
                };
                let Some(json) = maybe_json else {
                    return Ok(-1);
                };
                let bytes = json.as_bytes();
                if bytes.len() > out_cap as usize {
                    return Ok(-2);
                }
                write_guest_bytes(&mut caller, out_ptr, bytes)?;
                Ok(i32::try_from(bytes.len()).unwrap_or(i32::MAX))
            },
        )
        .map_err(map_err)?;

    // query_aabb(min_x, min_y, max_x, max_y, tag_ptr, tag_len, max_results, out_ptr) -> i32
    #[allow(clippy::too_many_arguments)]
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_aabb",
            |mut caller: Caller<'_, OwnedHostState>,
             min_x: f32,
             min_y: f32,
             max_x: f32,
             max_y: f32,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let ids = {
                    let s = caller.data_mut();
                    let res = s.core.session(&mut s.world).query_aabb(
                        ScriptAabb::new(min_x, min_y, max_x, max_y),
                        &tag,
                        max_results,
                    );
                    s.map_script_err(res)?
                };
                write_entity_ids(&mut caller, out_ptr, &ids)
            },
        )
        .map_err(map_err)?;

    // query_tag(tag_ptr, tag_len, max_results, out_ptr) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_tag",
            |mut caller: Caller<'_, OwnedHostState>,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let ids = {
                    let s = caller.data_mut();
                    let res = s.core.session(&mut s.world).query_tag(&tag, max_results);
                    s.map_script_err(res)?
                };
                write_entity_ids(&mut caller, out_ptr, &ids)
            },
        )
        .map_err(map_err)?;

    // despawn(index: u32, gen: u32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "despawn",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32|
             -> Result<i32, wasmtime::Error> {
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .despawn(EntityId::new(index, generation));
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // patch_component_json(index, gen, comp_ptr, comp_len, patch_ptr, patch_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "patch_component_json",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             comp_ptr: u32,
             comp_len: u32,
             patch_ptr: u32,
             patch_len: u32|
             -> Result<i32, wasmtime::Error> {
                let component = read_guest_str(&mut caller, comp_ptr, comp_len)?;
                let patch_json = read_guest_str(&mut caller, patch_ptr, patch_len)?;
                let s = caller.data_mut();
                let res = s.core.session(&mut s.world).patch_component_json(
                    EntityId::new(index, generation),
                    &component,
                    &patch_json,
                );
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // request_level_transition(level_ptr, level_len, spawn_ptr, spawn_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "request_level_transition",
            |mut caller: Caller<'_, OwnedHostState>,
             level_ptr: u32,
             level_len: u32,
             spawn_ptr: u32,
             spawn_len: u32|
             -> Result<i32, wasmtime::Error> {
                let level_id = read_guest_str(&mut caller, level_ptr, level_len)?;
                let entry_spawn = read_guest_str(&mut caller, spawn_ptr, spawn_len)?;
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .request_level_transition(&level_id, &entry_spawn);
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // emit_cue(cue_ptr, cue_len, x: f32, y: f32, intensity: f32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "emit_cue",
            |mut caller: Caller<'_, OwnedHostState>,
             cue_ptr: u32,
             cue_len: u32,
             x: f32,
             y: f32,
             intensity: f32|
             -> Result<i32, wasmtime::Error> {
                let cue_id = read_guest_str(&mut caller, cue_ptr, cue_len)?;
                let s = caller.data_mut();
                let res =
                    s.core
                        .session(&mut s.world)
                        .emit_cue(&cue_id, Vec2::new(x, y), intensity);
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // emit_ui_signal(key_ptr, key_len, val_ptr, val_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "emit_ui_signal",
            |mut caller: Caller<'_, OwnedHostState>,
             key_ptr: u32,
             key_len: u32,
             val_ptr: u32,
             val_len: u32|
             -> Result<i32, wasmtime::Error> {
                let key = read_guest_str(&mut caller, key_ptr, key_len)?;
                let value_json = read_guest_str(&mut caller, val_ptr, val_len)?;
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .emit_ui_signal(&key, &value_json);
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    Ok(())
}
