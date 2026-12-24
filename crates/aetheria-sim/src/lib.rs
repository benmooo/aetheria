//! Core fixed-timestep simulation runner, input log replay, snapshot ring buffer,
//! and Time-as-an-API (`run`, `step`, `rewind`, `diff`) surface.

mod error;
mod events;
mod input;
mod profiler;
mod runner;
mod snapshot;

pub use error::SimError;
pub use events::{InvariantViolation, PresentationCue, Severity, SimEvent, TickPhase};
pub use input::{
    BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, HoldMode,
    InputFrame, InputFrameV2, InputScript, REPLAY_FORMAT_VERSION, REPLAY_FORMAT_VERSION_V2,
    ReplayCheckpoint, ReplayInputEntry, ReplayInputEntryV2, ReplayLog, ReplayLogV2,
};
pub use profiler::{
    CANONICAL_TICK_PHASES, ChromeTrace, ChromeTraceEvent, DEFAULT_TRACE_PID, PhasePercentiles,
    ProfileCategory, ProfileCounter, ProfileSpan, ProfileSummary, Profiler, percentile_sorted_us,
    tick_phase_name,
};
pub use runner::{
    NoopHooks, PhaseContext, ReplayVerifyReport, RewindReport, RunReport, RunRequest, SimHooks,
    SimRunner, SimWorld, StepReport,
};
pub use snapshot::{
    SIM_HASH_DOMAIN, SimHashHeader, SimSnapshot, SnapshotRingBuffer, compute_sim_hash,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-sim"
}
