use std::collections::BTreeSet;

use aetheria_math::{StateHash, Tick};
use wasmtime::{Engine, Linker, Module, Store, Trap};

use crate::guard::HostGuard;
use crate::host_api::ScriptHostCore;
use crate::types::{
    OwnedScriptWorld, ScriptCapability, ScriptError, ScriptHost, ScriptModuleMeta,
    ScriptTickOutput, ScriptWorldView,
};
use crate::wasmtime_config::WasmtimeHostConfig;

use super::imports::register_host_imports;
use super::{OwnedHostState, build_deterministic_engine, default_store_limits};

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
