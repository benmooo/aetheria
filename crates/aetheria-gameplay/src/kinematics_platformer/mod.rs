//! Deterministic Y-down 2D precision platformer kinematics:
//! gravity, variable jump height, coyote time (default 6 ticks), jump buffering (default 6 ticks),
//! wall-slide / wall-jump, one-way ledges, and waypoint moving platforms.

mod config;
mod step;
#[cfg(test)]
mod tests;

pub use config::{
    DEFAULT_COYOTE_TICKS, DEFAULT_JUMP_BUFFER_TICKS, PlatformerBodyState, PlatformerConfig,
    PlatformerContacts, PlatformerInput, PlatformerStepOutput,
};
pub use step::{
    MovingPlatform, OneWayLedge, PlatformWaypoint, step_moving_platform, step_platformer_body,
};
