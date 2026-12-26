//! Core capability-gated scripting types, errors, limits, and host trait boundaries
//! for both `aetheria:sim@0.1.0` (ADR-0003) and `aetheria:sim@0.2.0` (ADR-0010).

mod intents;
mod limits;
mod queries;
mod traits;

pub use intents::{
    QueuedScriptIntent, ScriptError, ScriptIntent, ScriptTickOutput, ScriptViolation,
    sort_canonical_intents,
};
pub use limits::{
    DEFAULT_FUEL_PER_TICK, DEFAULT_MAX_CUES_PER_TICK, DEFAULT_MAX_EVENT_BYTES,
    DEFAULT_MAX_EVENTS_PER_TICK, DEFAULT_MAX_LINEAR_MEMORY_BYTES, DEFAULT_MAX_PATCHES_PER_TICK,
    DEFAULT_MAX_QUERY_RESULTS, DEFAULT_MAX_UI_SIGNALS_PER_TICK, ScriptAabb, ScriptCapability,
    ScriptComponentSchema, ScriptInputState, ScriptLimits, ScriptModuleMeta,
};
pub use queries::{ScriptBusEvent, ScriptCastShape, ScriptRaycastHit, ScriptShapeCastHit};
pub use traits::{OwnedScriptWorld, ScriptHost, ScriptHostApi, ScriptWorldView, StaticGuestPlugin};
