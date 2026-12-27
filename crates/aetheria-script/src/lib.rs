//! Two-tier scripting runtime: portable Tier-1 Behavior IR, unified
//! `aetheria:sim@0.2.0` [`ScriptHostApi`] validation & canonical intent queuing,
//! zero-overhead [`StaticGuestPlugin`] / [`StaticPluginHost`], and native-only
//! Tier-2 `wasmtime`/WIT host boundary gated behind the `wasmtime-host` Cargo feature.

pub mod behavior_ir;
pub mod guard;
pub mod host_api;
mod host_kv;
pub mod kv_store;
pub mod query_bridge;
pub mod registry;
pub mod static_plugin;
pub mod types;
pub mod wasmtime_config;
#[cfg(feature = "wasmtime-host")]
pub mod wasmtime_host;

pub use behavior_ir::{
    Action, BehaviorContext, BehaviorEntityContext, BehaviorProgram, BehaviorRule, BehaviorVm,
    CompiledBehaviorProgram, Predicate, Trigger,
};
pub use guard::HostGuard;
pub use host_api::{ScriptApiSession, ScriptHostCore};
pub use kv_store::{
    KV_CANONICAL_MAGIC, MAX_KV_ENTRIES, MAX_KV_KEY_BYTES, MAX_KV_TOTAL_BYTES, MAX_KV_VALUE_BYTES,
    ScriptKvError, ScriptKvStore,
};
pub use query_bridge::ScriptQueryBridge;
pub use registry::ScriptRegistry;
pub use static_plugin::StaticPluginHost;
pub use types::{
    DEFAULT_FUEL_PER_TICK, DEFAULT_MAX_CUES_PER_TICK, DEFAULT_MAX_EVENT_BYTES,
    DEFAULT_MAX_EVENTS_PER_TICK, DEFAULT_MAX_LINEAR_MEMORY_BYTES, DEFAULT_MAX_PATCHES_PER_TICK,
    DEFAULT_MAX_QUERY_RESULTS, DEFAULT_MAX_UI_SIGNALS_PER_TICK, OwnedScriptWorld,
    QueuedScriptIntent, ScriptAabb, ScriptBusEvent, ScriptCapability, ScriptCastShape,
    ScriptComponentSchema, ScriptError, ScriptHost, ScriptHostApi, ScriptInputState, ScriptIntent,
    ScriptLimits, ScriptModuleMeta, ScriptRaycastHit, ScriptShapeCastHit, ScriptTickOutput,
    ScriptViolation, ScriptWorldView, StaticGuestPlugin, sort_canonical_intents,
};
pub use wasmtime_config::WasmtimeHostConfig;
#[cfg(feature = "wasmtime-host")]
pub use wasmtime_host::{
    HOST_MODULE_NAME, WasmtimeScriptHost, build_deterministic_engine, default_store_limits,
};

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
