//! Opt-in deterministic profiler capture and Chrome Trace / summary export helpers.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aetheria_sim::Profiler;
use serde_json::json;

use crate::memory::with_state;

/// Enables opt-in `aetheria_sim::Profiler` collection on a world or net session handle.
///
/// Uses a deterministic monotonic counter clock (zero `std::time::Instant`, `wasm32`-safe)
/// and never affects simulation `BLAKE3` state hashes.
#[unsafe(no_mangle)]
pub extern "C" fn profiler_enable(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_mut_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        if let Some(profiler) = sim.profiler_mut() {
            profiler.set_enabled(true);
        } else {
            let clock = Arc::new(AtomicU64::new(0));
            let clock_ref = Arc::clone(&clock);
            sim.enable_profiler(Profiler::new(move || {
                clock_ref.fetch_add(1, Ordering::Relaxed)
            }));
        }
        let span_count = sim.profiler().map_or(0, |p| p.spans().len());
        let counter_count = sim.profiler().map_or(0, |p| p.counters().len());
        s.set_result_json(&json!({
            "ok": true,
            "handle": handle,
            "enabled": true,
            "span_count": span_count,
            "counter_count": counter_count,
        }))
    })
}

/// Disables opt-in `aetheria_sim::Profiler` collection on `handle` without discarding
/// previously captured spans.
#[unsafe(no_mangle)]
pub extern "C" fn profiler_disable(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_mut_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        if let Some(profiler) = sim.profiler_mut() {
            profiler.set_enabled(false);
        }
        let span_count = sim.profiler().map_or(0, |p| p.spans().len());
        let counter_count = sim.profiler().map_or(0, |p| p.counters().len());
        s.set_result_json(&json!({
            "ok": true,
            "handle": handle,
            "enabled": false,
            "span_count": span_count,
            "counter_count": counter_count,
        }))
    })
}

/// Exports captured profiler spans and counters as Chrome Trace Event Format JSON
/// (compatible with Perfetto and `speedscope`).
#[unsafe(no_mangle)]
pub extern "C" fn profiler_export_trace_json(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        let trace = sim.profiler().map_or_else(
            || Profiler::disabled().to_chrome_trace(),
            Profiler::to_chrome_trace,
        );
        match trace.to_json() {
            Ok(text) => s.set_result_bytes(text.into_bytes()),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Exports captured profiler spans as a deterministic JSON percentile summary
/// (`p50`/`p95`/`p99`/`max` microseconds per phase).
#[unsafe(no_mangle)]
pub extern "C" fn profiler_export_summary_json(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        let summary = sim
            .profiler()
            .map_or_else(|| Profiler::disabled().summary(), Profiler::summary);
        match summary.to_json() {
            Ok(text) => s.set_result_bytes(text.into_bytes()),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}
