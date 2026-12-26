use std::collections::BTreeMap;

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
