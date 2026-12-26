//! Native-only deterministic `wasmtime` Tier-2 script host (`ADR-0003`, `ADR-0010`).
//!
//! Instantiates modules cleanly per tick (zero hidden mutable guest globals across
//! ticks or rewinds), applies all ADR-0003 §1 deterministic `Config` settings and
//! `StoreLimits`, and routes **every** `@0.1.0` and `@0.2.0` host import directly
//! through the unified [`ScriptHostCore`] / [`ScriptHostApi`] validation layer with
//! **zero `unsafe` code**.

mod guest_mem;
mod host;
mod imports;

use wasmtime::{Config, Engine, StoreLimits, StoreLimitsBuilder};

use crate::host_api::ScriptHostCore;
#[allow(unused_imports)]
use crate::types::ScriptHostApi;
use crate::types::{OwnedScriptWorld, ScriptError, ScriptLimits};
use crate::wasmtime_config::WasmtimeHostConfig;

pub use host::WasmtimeScriptHost;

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

pub(super) struct OwnedHostState {
    pub(super) core: ScriptHostCore,
    pub(super) world: OwnedScriptWorld,
    pub(super) store_limits: StoreLimits,
    pub(super) first_error: Option<ScriptError>,
}

impl OwnedHostState {
    pub(super) fn fail(&mut self, err: ScriptError) -> wasmtime::Error {
        let msg = err.to_string();
        if self.first_error.is_none() {
            self.first_error = Some(err);
        }
        wasmtime::Error::msg(msg)
    }

    pub(super) fn map_script_err<T>(
        &mut self,
        res: Result<T, ScriptError>,
    ) -> Result<T, wasmtime::Error> {
        match res {
            Ok(val) => Ok(val),
            Err(err) => Err(self.fail(err)),
        }
    }
}
