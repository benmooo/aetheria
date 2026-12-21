//! Tier-2 `wgpu` 2D rendering seam, snapshot interpolation, downstream
//! [`aetheria_sim::PresentationCue`] consumer, and CPU offscreen backend.
//!
//! Strictly read-only over immutable [`aetheria_perception::DrawList`] IR — zero
//! simulation write-back paths exist in this crate (ADR-0005 §6).

mod backend;
mod interpolate;
mod presentation;
mod types;

pub use backend::{RenderBackend, SoftwareDrawListBackend};
pub use interpolate::interpolate_draw_lists;
pub use presentation::{ActiveParticle, CueEvent, PresentationState};
pub use types::{
    GpuBackendKind, RenderError, RenderOutput, RenderStats, RenderTargetConfig,
    SoftwareRasterizerHint, WgpuConfig,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-render"
}
