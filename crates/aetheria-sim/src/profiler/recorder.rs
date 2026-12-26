use std::collections::BTreeMap;
use std::fmt;

use aetheria_math::Tick;

use crate::events::TickPhase;

use super::types::{
    ChromeTrace, ChromeTraceEvent, DEFAULT_TRACE_PID, PhasePercentiles, ProfileCategory,
    ProfileCounter, ProfileSpan, ProfileSummary, percentile_sorted_us, tick_phase_name,
};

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
            args.insert(counter.name.clone(), serde_json::Value::from(counter.value));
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
