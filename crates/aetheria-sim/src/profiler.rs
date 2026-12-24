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

use std::collections::BTreeMap;
use std::fmt;

use aetheria_math::Tick;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::events::TickPhase;

/// Canonical Chrome Trace process ID used for Aetheria captures.
pub const DEFAULT_TRACE_PID: u32 = 1;

/// High-level lane / category for recorded profiler spans and counters.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProfileCategory {
    /// Canonical 7-phase simulation tick spans.
    Sim,
    /// `aetheria-render` DAG pass spans.
    Render,
    /// `aetheria-audio` mixer callback spans.
    Audio,
    /// Rollback resimulation spans and depth counters.
    Rollback,
}

impl ProfileCategory {
    /// Returns the stable lowercase category tag used in trace JSON exports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sim => "sim",
            Self::Render => "render",
            Self::Audio => "audio",
            Self::Rollback => "rollback",
        }
    }

    /// Returns the deterministic virtual thread ID (`tid`) separating tracks in Perfetto.
    #[must_use]
    pub const fn thread_id(self) -> u32 {
        match self {
            Self::Sim => 1,
            Self::Render => 2,
            Self::Audio => 3,
            Self::Rollback => 4,
        }
    }
}

/// Returns the canonical span name for a [`TickPhase`].
#[must_use]
pub const fn tick_phase_name(phase: TickPhase) -> &'static str {
    match phase {
        TickPhase::InputIngest => "InputIngest",
        TickPhase::ScriptPreStep => "ScriptPreStep",
        TickPhase::GameplayIntent => "GameplayIntent",
        TickPhase::PhysicsStep => "PhysicsStep",
        TickPhase::CombatAndState => "CombatAndState",
        TickPhase::InvariantCheck => "InvariantCheck",
        TickPhase::HashAndCheckpoint => "HashAndCheckpoint",
    }
}

/// All 7 canonical simulation tick phases in execution order.
pub const CANONICAL_TICK_PHASES: [TickPhase; 7] = [
    TickPhase::InputIngest,
    TickPhase::ScriptPreStep,
    TickPhase::GameplayIntent,
    TickPhase::PhysicsStep,
    TickPhase::CombatAndState,
    TickPhase::InvariantCheck,
    TickPhase::HashAndCheckpoint,
];

/// Single recorded timing span in microseconds.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileSpan {
    /// Human-readable phase/pass/callback name (e.g., `"PhysicsStep"`, `"scene_hdr_pass"`).
    pub name: String,
    /// Track category separating sim, render, audio, and rollback lanes.
    pub category: ProfileCategory,
    /// Monotonic start timestamp in microseconds.
    pub start_us: u64,
    /// Span duration in microseconds (`end_us.saturating_sub(start_us)`).
    pub duration_us: u64,
    /// Optional simulation tick associated with this span.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick: Option<u64>,
    /// Optional render frame index associated with this span.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    /// Optional rollback resimulation depth associated with this span.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
}

/// Recorded counter sample (exported as Chrome Trace `"ph": "C"` events).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileCounter {
    /// Counter name (e.g., `"rollback_depth"`).
    pub name: String,
    /// Track category.
    pub category: ProfileCategory,
    /// Monotonic timestamp in microseconds.
    pub ts_us: u64,
    /// Sampled integer value.
    pub value: u64,
    /// Optional simulation tick associated with this sample.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick: Option<u64>,
}

/// Per-phase microsecond latency percentile summary.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PhasePercentiles {
    /// Phase, pass, or callback name.
    pub phase: String,
    /// Track category.
    pub category: ProfileCategory,
    /// Number of recorded samples for this phase.
    pub count: usize,
    /// Minimum duration in microseconds.
    pub min_us: u64,
    /// 50th percentile (median) duration in microseconds.
    pub p50_us: u64,
    /// 95th percentile duration in microseconds.
    pub p95_us: u64,
    /// 99th percentile duration in microseconds.
    pub p99_us: u64,
    /// Maximum duration in microseconds.
    pub max_us: u64,
    /// Sum of all sample durations in microseconds.
    pub total_us: u64,
}

/// Aggregated JSON percentile summary across all captured profiler spans.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileSummary {
    /// Total number of recorded spans included in this summary.
    pub total_spans: usize,
    /// Total number of recorded counter samples.
    pub total_counters: usize,
    /// Maximum rollback depth observed during the capture.
    pub max_rollback_depth: u32,
    /// Per-phase percentiles sorted canonically by `(category, phase)`.
    pub phases: Vec<PhasePercentiles>,
}

impl ProfileSummary {
    /// Looks up a phase summary entry by exact phase/pass name.
    #[must_use]
    pub fn phase(&self, name: &str) -> Option<&PhasePercentiles> {
        self.phases.iter().find(|p| p.phase == name)
    }

    /// Serializes this summary to compact JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Serializes this summary to pretty-printed JSON.
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

/// Single event entry following the Chrome Trace Event Format specification.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChromeTraceEvent {
    /// Event display name.
    pub name: String,
    /// Comma-separated category list (omitted for metadata events).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cat: Option<String>,
    /// Phase code (`"X"` = complete span, `"C"` = counter, `"M"` = metadata).
    pub ph: String,
    /// Start timestamp in microseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ts: Option<u64>,
    /// Duration in microseconds (present for `"X"` complete events).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dur: Option<u64>,
    /// Process ID.
    pub pid: u32,
    /// Thread ID.
    pub tid: u32,
    /// Structured metadata arguments (canonically sorted keys).
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub args: BTreeMap<String, serde_json::Value>,
}

/// Top-level Chrome Trace Event Format document compatible with Perfetto & `speedscope`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChromeTrace {
    /// Ordered trace event stream.
    pub trace_events: Vec<ChromeTraceEvent>,
    /// Display unit hint (`"us"`).
    pub display_time_unit: String,
}

impl ChromeTrace {
    /// Serializes the trace document to compact JSON (`*.trace.json`).
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Serializes the trace document to pretty-printed JSON (`*.trace.json`).
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

/// Computes the deterministic integer nearest-rank percentile of a pre-sorted slice.
///
/// Uses `ceil(pct / 100 * len) - 1` clamped to `[0, len - 1]`. Returns `0` when empty.
#[must_use]
pub fn percentile_sorted_us(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let n = sorted.len();
    let clamped_pct = pct.min(100);
    let rank = n.saturating_mul(clamped_pct).div_ceil(100);
    let idx = rank.saturating_sub(1).min(n - 1);
    sorted[idx]
}

/// Opt-in, zero-dependency, `wasm32`-compatible span collector.
///
/// Strictly excluded from simulation `BLAKE3` state hashes and snapshots.
pub struct Profiler {
    enabled: bool,
    clock: Box<dyn FnMut() -> u64 + Send>,
    spans: Vec<ProfileSpan>,
    counters: Vec<ProfileCounter>,
    max_rollback_depth: u32,
    max_spans: Option<usize>,
}

impl fmt::Debug for Profiler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Profiler")
            .field("enabled", &self.enabled)
            .field("span_count", &self.spans.len())
            .field("counter_count", &self.counters.len())
            .field("max_rollback_depth", &self.max_rollback_depth)
            .field("max_spans", &self.max_spans)
            .finish()
    }
}

impl Profiler {
    /// Creates an enabled [`Profiler`] driven by an injected monotonic microsecond clock.
    #[must_use]
    pub fn new(clock: impl FnMut() -> u64 + Send + 'static) -> Self {
        Self {
            enabled: true,
            clock: Box::new(clock),
            spans: Vec::new(),
            counters: Vec::new(),
            max_rollback_depth: 0,
            max_spans: None,
        }
    }

    /// Creates a disabled no-op [`Profiler`] whose clock always returns `0`.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            clock: Box::new(|| 0),
            spans: Vec::new(),
            counters: Vec::new(),
            max_rollback_depth: 0,
            max_spans: None,
        }
    }

    /// Sets an optional upper bound on retained spans (new spans beyond the cap are dropped).
    #[must_use]
    pub const fn with_max_spans(mut self, max_spans: Option<usize>) -> Self {
        self.max_spans = max_spans;
        self
    }

    /// Returns `true` when span/counter collection is active.
    #[inline]
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Toggles collection on or off without discarding already recorded spans.
    #[inline]
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Reads the injected monotonic microsecond clock.
    #[inline]
    pub fn now_us(&mut self) -> u64 {
        (self.clock)()
    }

    /// Returns all recorded spans in insertion order.
    #[must_use]
    pub fn spans(&self) -> &[ProfileSpan] {
        &self.spans
    }

    /// Returns all recorded counter samples in insertion order.
    #[must_use]
    pub fn counters(&self) -> &[ProfileCounter] {
        &self.counters
    }

    /// Returns the maximum rollback depth recorded so far.
    #[must_use]
    pub const fn max_rollback_depth(&self) -> u32 {
        self.max_rollback_depth
    }

    /// Clears all recorded spans, counters, and rollback-depth watermark.
    pub fn clear(&mut self) {
        self.spans.clear();
        self.counters.clear();
        self.max_rollback_depth = 0;
    }

    /// Pushes a pre-built span when enabled (respecting `max_spans`).
    pub fn push_span(&mut self, span: ProfileSpan) {
        if !self.enabled {
            return;
        }
        if let Some(depth) = span.depth
            && depth > self.max_rollback_depth
        {
            self.max_rollback_depth = depth;
        }
        if let Some(cap) = self.max_spans
            && self.spans.len() >= cap
        {
            return;
        }
        self.spans.push(span);
    }

    /// Records a span bounded by `[start_us, end_us]`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_span(
        &mut self,
        name: impl Into<String>,
        category: ProfileCategory,
        start_us: u64,
        end_us: u64,
        tick: Option<u64>,
        frame: Option<u64>,
        depth: Option<u32>,
    ) {
        if !self.enabled {
            return;
        }
        self.push_span(ProfileSpan {
            name: name.into(),
            category,
            start_us,
            duration_us: end_us.saturating_sub(start_us),
            tick,
            frame,
            depth,
        });
    }

    /// Executes `f` and records its elapsed duration using the injected clock.
    ///
    /// When disabled, invokes `f` directly without calling the clock or allocating.
    pub fn measure_span<R>(
        &mut self,
        name: impl Into<String>,
        category: ProfileCategory,
        tick: Option<u64>,
        frame: Option<u64>,
        depth: Option<u32>,
        f: impl FnOnce() -> R,
    ) -> R {
        if !self.enabled {
            return f();
        }
        let start = self.now_us();
        let result = f();
        let end = self.now_us();
        self.record_span(name, category, start, end, tick, frame, depth);
        result
    }

    /// Records a canonical simulation [`TickPhase`] span.
    pub fn record_sim_phase(&mut self, phase: TickPhase, tick: Tick, start_us: u64, end_us: u64) {
        if !self.enabled {
            return;
        }
        self.record_span(
            tick_phase_name(phase),
            ProfileCategory::Sim,
            start_us,
            end_us,
            Some(tick.as_u64()),
            None,
            None,
        );
    }

    /// Records an `aetheria-render` DAG pass span.
    pub fn record_render_pass(&mut self, pass_name: &str, frame: u64, start_us: u64, end_us: u64) {
        if !self.enabled {
            return;
        }
        self.record_span(
            pass_name,
            ProfileCategory::Render,
            start_us,
            end_us,
            None,
            Some(frame),
            None,
        );
    }

    /// Records an `aetheria-audio` mixer callback span.
    pub fn record_audio_mix(&mut self, label: &str, frame: u64, start_us: u64, end_us: u64) {
        if !self.enabled {
            return;
        }
        self.record_span(
            label,
            ProfileCategory::Audio,
            start_us,
            end_us,
            None,
            Some(frame),
            None,
        );
    }

    /// Records a rollback resimulation span and a matching `rollback_depth` counter event.
    pub fn record_rollback_depth(&mut self, tick: Tick, depth: u32, start_us: u64, end_us: u64) {
        if !self.enabled {
            return;
        }
        if depth > self.max_rollback_depth {
            self.max_rollback_depth = depth;
        }
        self.record_span(
            "rollback_replay",
            ProfileCategory::Rollback,
            start_us,
            end_us,
            Some(tick.as_u64()),
            None,
            Some(depth),
        );
        self.counters.push(ProfileCounter {
            name: "rollback_depth".to_string(),
            category: ProfileCategory::Rollback,
            ts_us: start_us,
            value: u64::from(depth),
            tick: Some(tick.as_u64()),
        });
    }

    /// Records an arbitrary counter sample at the current clock timestamp.
    pub fn record_counter(
        &mut self,
        name: impl Into<String>,
        category: ProfileCategory,
        value: u64,
        tick: Option<u64>,
    ) {
        if !self.enabled {
            return;
        }
        let ts_us = self.now_us();
        self.counters.push(ProfileCounter {
            name: name.into(),
            category,
            ts_us,
            value,
            tick,
        });
    }

    /// Merges spans and counter samples captured by another [`Profiler`].
    pub fn merge(&mut self, other: &Profiler) {
        if !self.enabled {
            return;
        }
        for span in &other.spans {
            self.push_span(span.clone());
        }
        self.counters.extend(other.counters.iter().cloned());
        if other.max_rollback_depth > self.max_rollback_depth {
            self.max_rollback_depth = other.max_rollback_depth;
        }
    }

    /// Computes a deterministic per-phase percentile summary (`p50`/`p95`/`p99`/`max` µs).
    #[must_use]
    pub fn summary(&self) -> ProfileSummary {
        let mut grouped: BTreeMap<(ProfileCategory, String), Vec<u64>> = BTreeMap::new();
        for span in &self.spans {
            grouped
                .entry((span.category, span.name.clone()))
                .or_default()
                .push(span.duration_us);
        }

        let mut phases = Vec::with_capacity(grouped.len());
        for ((category, phase), mut durations) in grouped {
            durations.sort_unstable();
            let count = durations.len();
            let min_us = durations.first().copied().unwrap_or(0);
            let max_us = durations.last().copied().unwrap_or(0);
            let total_us = durations.iter().copied().fold(0u64, u64::saturating_add);
            phases.push(PhasePercentiles {
                phase,
                category,
                count,
                min_us,
                p50_us: percentile_sorted_us(&durations, 50),
                p95_us: percentile_sorted_us(&durations, 95),
                p99_us: percentile_sorted_us(&durations, 99),
                max_us,
                total_us,
            });
        }

        ProfileSummary {
            total_spans: self.spans.len(),
            total_counters: self.counters.len(),
            max_rollback_depth: self.max_rollback_depth,
            phases,
        }
    }

    /// Converts recorded spans and counters into a Chrome Trace Event Format document.
    #[must_use]
    pub fn to_chrome_trace(&self) -> ChromeTrace {
        let mut trace_events = Vec::with_capacity(5 + self.spans.len() + self.counters.len());

        // Process & thread metadata events for readable tracks in Perfetto.
        trace_events.push(metadata_event("process_name", 0, "aetheria"));
        for cat in [
            ProfileCategory::Sim,
            ProfileCategory::Render,
            ProfileCategory::Audio,
            ProfileCategory::Rollback,
        ] {
            trace_events.push(metadata_event("thread_name", cat.thread_id(), cat.as_str()));
        }

        for span in &self.spans {
            let mut args = BTreeMap::new();
            if let Some(tick) = span.tick {
                args.insert("tick".to_string(), serde_json::Value::from(tick));
            }
            if let Some(frame) = span.frame {
                args.insert("frame".to_string(), serde_json::Value::from(frame));
            }
            if let Some(depth) = span.depth {
                args.insert("depth".to_string(), serde_json::Value::from(depth));
            }
            trace_events.push(ChromeTraceEvent {
                name: span.name.clone(),
                cat: Some(span.category.as_str().to_string()),
                ph: "X".to_string(),
                ts: Some(span.start_us),
                dur: Some(span.duration_us),
                pid: DEFAULT_TRACE_PID,
                tid: span.category.thread_id(),
                args,
            });
        }

        for counter in &self.counters {
            let mut args = BTreeMap::new();
            args.insert(
                counter.name.clone(),
                serde_json::Value::from(counter.value),
            );
            if let Some(tick) = counter.tick {
                args.insert("tick".to_string(), serde_json::Value::from(tick));
            }
            trace_events.push(ChromeTraceEvent {
                name: counter.name.clone(),
                cat: Some(counter.category.as_str().to_string()),
                ph: "C".to_string(),
                ts: Some(counter.ts_us),
                dur: None,
                pid: DEFAULT_TRACE_PID,
                tid: counter.category.thread_id(),
                args,
            });
        }

        ChromeTrace {
            trace_events,
            display_time_unit: "us".to_string(),
        }
    }

    /// Exports recorded spans and counters as compact Chrome Trace JSON (`*.trace.json`).
    pub fn export_chrome_trace_json(&self) -> Result<String, serde_json::Error> {
        self.to_chrome_trace().to_json()
    }

    /// Exports recorded spans and counters as pretty-printed Chrome Trace JSON (`*.trace.json`).
    pub fn export_chrome_trace_json_pretty(&self) -> Result<String, serde_json::Error> {
        self.to_chrome_trace().to_json_pretty()
    }
}

fn metadata_event(kind: &str, tid: u32, label: &str) -> ChromeTraceEvent {
    let mut args = BTreeMap::new();
    args.insert("name".to_string(), serde_json::Value::from(label));
    ChromeTraceEvent {
        name: kind.to_string(),
        cat: None,
        ph: "M".to_string(),
        ts: None,
        dur: None,
        pid: DEFAULT_TRACE_PID,
        tid,
        args,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn step_clock(step_us: u64) -> impl FnMut() -> u64 + Send + 'static {
        let mut t = 0u64;
        move || {
            let cur = t;
            t = t.saturating_add(step_us);
            cur
        }
    }

    #[test]
    fn percentile_calculation_nearest_rank() {
        assert_eq!(percentile_sorted_us(&[], 50), 0);
        assert_eq!(percentile_sorted_us(&[42], 50), 42);
        assert_eq!(percentile_sorted_us(&[42], 99), 42);

        let samples: Vec<u64> = (1..=100).collect();
        assert_eq!(percentile_sorted_us(&samples, 50), 50);
        assert_eq!(percentile_sorted_us(&samples, 95), 95);
        assert_eq!(percentile_sorted_us(&samples, 99), 99);
        assert_eq!(percentile_sorted_us(&samples, 100), 100);

        let mut p = Profiler::new(|| 0);
        for &d in &[40u64, 10, 30, 20] {
            p.record_sim_phase(TickPhase::PhysicsStep, Tick::new(0), 0, d);
        }
        let summary = p.summary();
        let phys = summary.phase("PhysicsStep").expect("PhysicsStep summary");
        assert_eq!(phys.count, 4);
        assert_eq!(phys.min_us, 10);
        assert_eq!(phys.p50_us, 20);
        assert_eq!(phys.p95_us, 40);
        assert_eq!(phys.p99_us, 40);
        assert_eq!(phys.max_us, 40);
        assert_eq!(phys.total_us, 100);
    }

    #[test]
    fn disabled_profiler_does_not_call_clock_or_record() {
        let calls = Arc::new(AtomicU64::new(0));
        let calls_ref = Arc::clone(&calls);
        let mut p = Profiler::new(move || calls_ref.fetch_add(1, Ordering::Relaxed));
        p.set_enabled(false);

        let out = p.measure_span("InputIngest", ProfileCategory::Sim, Some(0), None, None, || 7);
        assert_eq!(out, 7);
        p.record_sim_phase(TickPhase::PhysicsStep, Tick::new(1), 0, 50);
        p.record_render_pass("scene_hdr_pass", 0, 0, 100);
        p.record_audio_mix("audio_mix", 0, 0, 20);
        p.record_rollback_depth(Tick::new(2), 5, 0, 80);
        p.record_counter("rollback_depth", ProfileCategory::Rollback, 5, Some(2));

        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert!(p.spans().is_empty());
        assert!(p.counters().is_empty());
        assert_eq!(p.max_rollback_depth(), 0);
    }

    #[test]
    fn chrome_trace_json_structure_and_categories() {
        let mut p = Profiler::new(step_clock(10));
        for phase in CANONICAL_TICK_PHASES {
            p.measure_span(
                tick_phase_name(phase),
                ProfileCategory::Sim,
                Some(3),
                None,
                None,
                || {},
            );
        }
        p.record_render_pass("scene_hdr_pass", 1, 200, 350);
        p.record_audio_mix("kira_mix", 1, 360, 390);
        p.record_rollback_depth(Tick::new(3), 4, 400, 520);

        let json = p.export_chrome_trace_json().expect("chrome trace json");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(parsed["displayTimeUnit"], "us");

        let events = parsed["traceEvents"]
            .as_array()
            .expect("traceEvents array");
        // 5 metadata + 7 sim + 1 render + 1 audio + 1 rollback span + 1 rollback counter = 16
        assert_eq!(events.len(), 16);

        let span_events: Vec<&serde_json::Value> =
            events.iter().filter(|e| e["ph"] == "X").collect();
        assert_eq!(span_events.len(), 10);
        for ev in &span_events {
            assert!(ev["name"].is_string());
            assert!(ev["cat"].is_string());
            assert!(ev["ts"].is_u64());
            assert!(ev["dur"].is_u64());
            assert_eq!(ev["pid"], DEFAULT_TRACE_PID);
            assert!(ev["tid"].is_u64());
        }

        let counter_events: Vec<&serde_json::Value> =
            events.iter().filter(|e| e["ph"] == "C").collect();
        assert_eq!(counter_events.len(), 1);
        assert_eq!(counter_events[0]["name"], "rollback_depth");
        assert_eq!(counter_events[0]["args"]["rollback_depth"], 4);

        let summary_json = p.summary().to_json().expect("summary json");
        let summary: ProfileSummary =
            serde_json::from_str(&summary_json).expect("summary roundtrip");
        assert_eq!(summary.total_spans, 10);
        assert_eq!(summary.total_counters, 1);
        assert_eq!(summary.max_rollback_depth, 4);
        assert_eq!(summary.phase("InputIngest").map(|s| s.p50_us), Some(10));
        assert_eq!(
            summary.phase("scene_hdr_pass").map(|s| s.p50_us),
            Some(150)
        );
        assert_eq!(summary.phase("kira_mix").map(|s| s.p50_us), Some(30));
        assert_eq!(
            summary.phase("rollback_replay").map(|s| s.max_us),
            Some(120)
        );
    }

    #[test]
    fn max_spans_cap_and_merge() {
        let mut a = Profiler::new(|| 0).with_max_spans(Some(2));
        a.record_sim_phase(TickPhase::InputIngest, Tick::new(0), 0, 5);
        a.record_sim_phase(TickPhase::ScriptPreStep, Tick::new(0), 5, 15);
        a.record_sim_phase(TickPhase::GameplayIntent, Tick::new(0), 15, 30);
        assert_eq!(a.spans().len(), 2);

        let mut b = Profiler::new(|| 0);
        b.record_render_pass("post_tonemap_pass", 0, 0, 40);
        b.record_rollback_depth(Tick::new(5), 3, 40, 100);

        let mut merged = Profiler::new(|| 0);
        merged.merge(&a);
        merged.merge(&b);
        assert_eq!(merged.spans().len(), 4);
        assert_eq!(merged.counters().len(), 1);
        assert_eq!(merged.max_rollback_depth(), 3);
    }
}
