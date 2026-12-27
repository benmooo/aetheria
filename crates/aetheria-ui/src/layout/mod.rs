//! Deterministic integer/pixel UI layout solver and `DrawCmd` lowering (ADR-0009 §5).

mod draw;
mod emit;
mod emit_extended;
mod flex;
mod geometry;
mod nine_slice;
mod solver;
mod types;
mod widgets;

pub use geometry::{IntRect, measure_text_px_scaled};
pub use nine_slice::compute_nine_slice_patches;
pub use solver::{solve_layout, solve_layout_at_tick};
pub use types::{LayoutOptions, UiDrawCmd, UiDrawShape, UiLayout, UiWidgetLayout};
