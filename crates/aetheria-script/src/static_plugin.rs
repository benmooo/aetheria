//! Zero-overhead host adapter for statically linked [`StaticGuestPlugin`] guest scripts
//! (ADR-0010 §4). Executes through the exact same [`crate::ScriptHostApi`] validation and
//! canonical intent-queuing layer as `WasmtimeScriptHost`.

use std::collections::BTreeSet;

use aetheria_math::{StateHash, Tick};

use crate::guard::HostGuard;
use crate::types::{
    ScriptCapability, ScriptError, ScriptHost, ScriptLimits, ScriptModuleMeta, ScriptTickOutput,
    ScriptWorldView, StaticGuestPlugin,
};

/// Host wrapper executing a [`StaticGuestPlugin`] through [`HostGuard`] / [`crate::ScriptHostApi`].
pub struct StaticPluginHost {
    meta: ScriptModuleMeta,
    limits: ScriptLimits,
    plugin: Box<dyn StaticGuestPlugin>,
}

impl StaticPluginHost {
    /// Creates a [`StaticPluginHost`] deriving `module_id` from `plugin.id()` and a
    /// deterministic domain-separated `BLAKE3` hash over the plugin identifier.
    #[must_use]
    pub fn new(
        plugin: Box<dyn StaticGuestPlugin>,
        capabilities: BTreeSet<ScriptCapability>,
        fuel_per_tick: u64,
        limits: ScriptLimits,
    ) -> Self {
        let id = plugin.id();
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"aetheria:static-plugin:v1:");
        hasher.update(id.as_bytes());
        let digest = hasher.finalize();
        let meta = ScriptModuleMeta {
            module_id: id.to_string(),
            blake3_hash: StateHash::from_bytes(*digest.as_bytes()),
            fuel_per_tick: if fuel_per_tick == 0 {
                limits.default_fuel_per_tick
            } else {
                fuel_per_tick
            },
            script_priority: 0,
            capabilities,
        };
        Self {
            meta,
            limits,
            plugin,
        }
    }

    /// Creates a [`StaticPluginHost`] with explicit [`ScriptModuleMeta`] (including custom
    /// `script_priority` or content hash).
    #[must_use]
    pub fn with_meta(
        meta: ScriptModuleMeta,
        limits: ScriptLimits,
        plugin: Box<dyn StaticGuestPlugin>,
    ) -> Self {
        Self {
            meta,
            limits,
            plugin,
        }
    }

    /// Borrows this host's active [`ScriptLimits`].
    #[must_use]
    pub const fn limits(&self) -> &ScriptLimits {
        &self.limits
    }

    /// Executes `on_load` end-to-end through a fresh [`HostGuard`].
    pub fn execute_load(
        &mut self,
        level_id: &str,
        world: &mut dyn ScriptWorldView,
    ) -> ScriptTickOutput {
        let meta = self.meta.clone();
        let limits = self.limits.clone();
        let mut guard = HostGuard::new(&meta, &limits, world, Tick::ZERO);
        let res = self.on_load(level_id, &mut guard);
        guard.finish(res)
    }

    /// Executes one deterministic tick end-to-end through a fresh [`HostGuard`].
    pub fn execute_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        world: &mut dyn ScriptWorldView,
    ) -> ScriptTickOutput {
        let meta = self.meta.clone();
        let limits = self.limits.clone();
        let mut guard = HostGuard::new(&meta, &limits, world, tick);
        let res = self.on_tick(tick, dt_ticks, &mut guard);
        guard.finish(res)
    }
}

impl ScriptHost for StaticPluginHost {
    fn meta(&self) -> &ScriptModuleMeta {
        &self.meta
    }

    fn on_load(&mut self, level_id: &str, guard: &mut HostGuard<'_>) -> Result<(), ScriptError> {
        self.plugin.on_load(guard, level_id)
    }

    fn on_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        guard: &mut HostGuard<'_>,
    ) -> Result<(), ScriptError> {
        self.plugin.on_tick(guard, tick.as_u64(), dt_ticks)
    }
}
