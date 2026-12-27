//! Core fixed-timestep simulation runner, input log replay, snapshot ring buffer,
//! and Time-as-an-API (`run`, `step`, `rewind`, `diff`) surface.

mod app;
mod error;
mod events;
pub mod hierarchy_bridge;
mod input;
mod profiler;
mod replay_delta;
mod runner;
mod snapshot;
mod streaming;
mod trace;

pub use aetheria_ecs::{
    EventBus, EventRecord, FULL_CIRCLE_MDEG, GlobalTransform2D, HierarchyError, LocalTransform2D,
    SceneHierarchy, ScheduleError, SystemSchedule, SystemStage, TRANSFORM_SCALE_BP,
};
pub use aetheria_physics::{CollisionLayerMatrix, SensorEvent, SensorVolume, SensorZone};
pub use app::{EngineApp, EngineAppBuilder, EnginePlugin, EngineStepOutput};
pub use error::SimError;
pub use events::{InvariantViolation, PresentationCue, Severity, SimEvent, TickPhase};
pub use hierarchy_bridge::{
    attach_hierarchy_child, bp_to_world_f32, detach_hierarchy_child, ensure_hierarchy_components,
    global_to_world_pos, global_to_world_rot_rad, mdeg_to_rad_f32, propagate_scene_hierarchy,
    rad_f32_to_mdeg, register_hierarchy_components, world_f32_to_bp,
};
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
pub use replay_delta::{
    ReplayDeltaCodec, ReplayDeltaStats, decode_replay_delta, encode_replay_delta,
};
pub use runner::{
    NoopHooks, PhaseContext, ReplayVerifyReport, RewindReport, RunReport, RunRequest, SimHooks,
    SimRunner, SimWorld, SimWorldBackup, StepReport,
};
pub use snapshot::{
    SIM_HASH_DOMAIN, SimHashHeader, SimSnapshot, SnapshotRingBuffer, compute_sim_hash,
};
pub use streaming::{
    ChunkCoord, ChunkGridBounds, ChunkStreamer, MAX_LOADED_CHUNKS, MAX_STREAM_RADIUS_CHUNKS,
    SceneChunk, StreamerStats, StreamingError, StreamingStep, WorldBounds, WorldStreamingRegion,
};
pub use trace::{
    CausalEntityDelta, CausalEventLink, CausalTrace, CausalTraceConfig, TickTraceReport,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-sim"
}
