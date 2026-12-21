//! Exact deterministic `wasmtime::Config` specification (ADR-0003 §1).
//!
//! Keeps `aetheria-script` compiling cleanly on `wasm32-unknown-unknown` without
//! pulling native `wasmtime` until the Horizon 2 backend is enabled.

use crate::types::ScriptLimits;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Declarative mirror of the canonical deterministic `wasmtime::Config` settings in ADR-0003 §1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WasmtimeHostConfig {
    /// Enable the WebAssembly Component Model (WIT).
    pub wasm_component_model: bool,
    /// Canonicalize `f32`/`f64`/`v128` NaN payloads across CPU architectures.
    pub cranelift_nan_canonicalization: bool,
    /// Force deterministic semantics for WebAssembly Relaxed SIMD.
    pub relaxed_simd_deterministic: bool,
    /// Disable threads / shared linear memory to prevent race non-determinism.
    pub wasm_threads: bool,
    /// Enable synchronous instruction fuel metering.
    pub consume_fuel: bool,
    /// Disable asynchronous wall-clock epoch interruption.
    pub epoch_interruption: bool,
    /// Disable OS-dependent copy-on-write memory initialization.
    pub memory_init_cow: bool,
    /// Sandbox memory/table/instance/event limits.
    pub limits: ScriptLimits,
}

impl Default for WasmtimeHostConfig {
    fn default() -> Self {
        Self::deterministic()
    }
}

impl WasmtimeHostConfig {
    /// Returns the canonical ADR-0003 §1 deterministic configuration.
    #[must_use]
    pub fn deterministic() -> Self {
        Self {
            wasm_component_model: true,
            cranelift_nan_canonicalization: true,
            relaxed_simd_deterministic: true,
            wasm_threads: false,
            consume_fuel: true,
            epoch_interruption: false,
            memory_init_cow: false,
            limits: ScriptLimits::default(),
        }
    }

    /// Validates that no determinism-breaking option has been toggled off/on.
    #[must_use]
    pub const fn is_deterministic(&self) -> bool {
        self.cranelift_nan_canonicalization
            && self.relaxed_simd_deterministic
            && !self.wasm_threads
            && self.consume_fuel
            && !self.epoch_interruption
            && !self.memory_init_cow
    }
}

/// Native-only feature-gated backend marker ready for Horizon 2 `wasmtime` integration.
#[cfg(feature = "wasmtime-host")]
pub mod native_backend {
    use super::WasmtimeHostConfig;

    /// Returns the canonical deterministic configuration used when initializing `wasmtime::Engine`.
    #[must_use]
    pub fn default_engine_spec() -> WasmtimeHostConfig {
        WasmtimeHostConfig::deterministic()
    }
}
