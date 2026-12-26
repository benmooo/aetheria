//! Static region-compressed BFS level reachability and key-lock solver (`ADR-0006` §3).

mod diagnostics;
mod grid;
mod platformer;
mod platformer_arcs;
mod platformer_edges;
mod top_down;
mod types;

pub use platformer::solve_platformer_reachability;
pub use top_down::{solve_level_reachability, solve_level_reachability_with_limit};
pub use types::{
    ClearanceIssue, DEFAULT_MAX_EXPANDED_STATES, MAX_BITMASK_ITEMS, MovingPlatformLink,
    PlatformerEdgeKind, PlatformerReachConfig, PlatformerReachReport, ReachabilityReport,
    SoftlockIssue,
};
