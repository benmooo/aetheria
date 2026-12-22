//! `ScriptRegistry` with atomic tick-boundary hot reload, canonical priority execution,
//! and replay hash export.

use crate::guard::HostGuard;
use crate::types::{
    QueuedScriptIntent, ScriptError, ScriptHost, ScriptLimits, ScriptModuleMeta, ScriptTickOutput,
    ScriptWorldView, sort_canonical_intents,
};
use aetheria_math::{StateHash, Tick};
use std::collections::BTreeMap;

/// Manages active and staged Tier-2 script modules with deterministic execution order
/// and atomic tick-boundary hot-reload rollback (ADR-0003 §3, ADR-0010 §3).
#[derive(Default)]
pub struct ScriptRegistry {
    active: BTreeMap<String, Box<dyn ScriptHost>>,
    staged: BTreeMap<String, Box<dyn ScriptHost>>,
}

impl ScriptRegistry {
    /// Creates an empty [`ScriptRegistry`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: BTreeMap::new(),
            staged: BTreeMap::new(),
        }
    }

    /// Registers a module directly into the active map (replacing any prior module with the same ID).
    pub fn register(&mut self, host: Box<dyn ScriptHost>) {
        let id = host.meta().module_id.clone();
        self.active.insert(id, host);
    }

    /// Returns the number of active modules.
    #[must_use]
    pub fn active_len(&self) -> usize {
        self.active.len()
    }

    /// Returns `true` when no active modules are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// Returns metadata for an active module by ID.
    #[must_use]
    pub fn get_meta(&self, module_id: &str) -> Option<&ScriptModuleMeta> {
        self.active.get(module_id).map(|h| h.meta())
    }

    /// Places a candidate module version into the staging slot without disrupting the active instance.
    pub fn stage_reload(&mut self, host: Box<dyn ScriptHost>) {
        let id = host.meta().module_id.clone();
        self.staged.insert(id, host);
    }

    /// Discards a staged module reload candidate.
    pub fn discard_staged(&mut self, module_id: &str) -> bool {
        self.staged.remove(module_id).is_some()
    }

    /// Atomically swaps a staged module into the active slot after optional dry-run validation.
    ///
    /// If dry-run validation fails (trap, fuel exhaustion, invalid float, capability denial),
    /// the staged module is dropped and the previously active working module is retained untouched.
    pub fn commit_reload(
        &mut self,
        module_id: &str,
        dry_run: Option<(&mut dyn ScriptWorldView, Tick, u32)>,
        limits: &ScriptLimits,
    ) -> Result<(), ScriptError> {
        let mut candidate = self
            .staged
            .remove(module_id)
            .ok_or_else(|| ScriptError::ModuleNotFound(module_id.to_string()))?;

        if let Some((scratch_world, tick, dt_ticks)) = dry_run {
            let meta = candidate.meta().clone();
            let mut guard = HostGuard::new(&meta, limits, scratch_world, tick);
            let run_res = candidate.on_tick(tick, dt_ticks, &mut guard);
            let output = guard.finish(run_res.clone());
            run_res?;
            if let Some(violation) = output.violations.first() {
                return Err(ScriptError::Trapped {
                    module_id: module_id.to_string(),
                    tick,
                    reason: violation.detail.clone(),
                });
            }
        }

        self.active.insert(module_id.to_string(), candidate);
        Ok(())
    }

    fn sorted_active_keys(&self) -> Vec<String> {
        let mut keys: Vec<(i32, String)> = self
            .active
            .iter()
            .map(|(id, host)| (host.meta().script_priority, id.clone()))
            .collect();
        keys.sort();
        keys.into_iter().map(|(_, id)| id).collect()
    }

    /// Runs `on_load` for every active module in canonical `(script_priority, module_id)` order.
    pub fn run_all_loads(
        &mut self,
        level_id: &str,
        world: &mut dyn ScriptWorldView,
        limits: &ScriptLimits,
    ) -> Vec<ScriptTickOutput> {
        let keys = self.sorted_active_keys();
        let mut outputs = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(host) = self.active.get_mut(&key) {
                let meta = host.meta().clone();
                let mut guard = HostGuard::new(&meta, limits, world, Tick::ZERO);
                let res = host.on_load(level_id, &mut guard);
                outputs.push(guard.finish(res));
            }
        }
        outputs
    }

    /// Runs every active module once in canonical `(script_priority, module_id)` order.
    ///
    /// Failures are isolated per module atomically (failing module emits zero intents
    /// and a canonical [`crate::ScriptViolation`]).
    pub fn run_all_ticks(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        world: &mut dyn ScriptWorldView,
        limits: &ScriptLimits,
    ) -> Vec<ScriptTickOutput> {
        let keys = self.sorted_active_keys();
        let mut outputs = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(host) = self.active.get_mut(&key) {
                let meta = host.meta().clone();
                let mut guard = HostGuard::new(&meta, limits, world, tick);
                let res = host.on_tick(tick, dt_ticks, &mut guard);
                outputs.push(guard.finish(res));
            }
        }
        outputs
    }

    /// Collects and sorts all queued intents across module outputs in canonical ADR-0010 §3 order:
    /// `(script_priority, invocation_order, EntityId)`.
    #[must_use]
    pub fn collect_sorted_intents(outputs: &[ScriptTickOutput]) -> Vec<QueuedScriptIntent> {
        let mut merged: Vec<QueuedScriptIntent> = outputs
            .iter()
            .flat_map(|o| o.queued_intents.iter().cloned())
            .collect();
        sort_canonical_intents(&mut merged);
        merged
    }

    /// Exports `{ module_id: blake3_hash }` sorted ascending for `.replay.json` logs.
    #[must_use]
    pub fn script_hashes(&self) -> BTreeMap<String, StateHash> {
        self.active
            .iter()
            .map(|(id, host)| (id.clone(), host.meta().blake3_hash))
            .collect()
    }
}
