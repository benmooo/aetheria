//! Lightweight, opt-in, `wasm32`-compatible flamegraph profiler (ADR-0012 §4.2).
//!
//! Collects timing spans across:
//! - The 7 canonical simulation tick phases (`InputIngest` → `HashAndCheckpoint`)
//! - `aetheria-render` DAG passes
//! - `aetheria-audio` mixer callbacks
//! - `RollbackSession` resimulation depth (both spans and counter events)
//!
//! Exports **Chrome Trace Event Format** (`*.trace.json`, compatible with Perfetto
//! and `speedscope`) plus a deterministic JSON percentile summary
//! (`p50`/`p95`/`p99`/`max` microseconds per phase).
//!
//! Uses an injected monotonic microsecond clock closure rather than
//! `std::time::Instant` so `aetheria-sim` remains `wasm32`-compatible and obeys
//! workspace `clippy.toml` determinism bans. Zero overhead when disabled.

mod recorder;
#[cfg(test)]
mod tests;
mod types;

pub use recorder::Profiler;
pub use types::{
    CANONICAL_TICK_PHASES, ChromeTrace, ChromeTraceEvent, DEFAULT_TRACE_PID, PhasePercentiles,
    ProfileCategory, ProfileCounter, ProfileSpan, ProfileSummary, percentile_sorted_us,
    tick_phase_name,
};
