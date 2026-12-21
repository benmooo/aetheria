//! Two-tier scripting runtime: portable Tier-1 Behavior IR and native-only
//! Tier-2 `wasmtime`/WIT host boundary gated behind the `wasmtime-host` Cargo feature.

pub mod behavior_ir;
pub mod guard;
pub mod registry;
pub mod types;
pub mod wasmtime_config;

pub use behavior_ir::{
    Action, BehaviorContext, BehaviorEntityContext, BehaviorProgram, BehaviorRule, BehaviorVm,
    CompiledBehaviorProgram, Predicate, Trigger,
};
pub use guard::HostGuard;
pub use registry::ScriptRegistry;
pub use types::{
    DEFAULT_FUEL_PER_TICK, DEFAULT_MAX_EVENT_BYTES, DEFAULT_MAX_EVENTS_PER_TICK,
    DEFAULT_MAX_LINEAR_MEMORY_BYTES, DEFAULT_MAX_QUERY_RESULTS, ScriptCapability, ScriptError,
    ScriptHost, ScriptIntent, ScriptLimits, ScriptModuleMeta, ScriptTickOutput, ScriptViolation,
    ScriptWorldView,
};
pub use wasmtime_config::WasmtimeHostConfig;

/// Returns this crate's canonical workspace name.
#[must_use]
pub const fn crate_name() -> &'static str {
    "aetheria-script"
}

/// Returns whether the native `wasmtime-host` feature is enabled in this build.
#[must_use]
pub const fn has_wasmtime_host() -> bool {
    cfg!(feature = "wasmtime-host")
}

#[cfg(test)]
mod tests;
