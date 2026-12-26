//! Backend-agnostic Y-down `DrawList` IR shared by Tier-1 (`tiny-skia`) and Tier-2 (`wgpu`).

mod builder;
#[cfg(test)]
mod tests;
mod types;

pub use builder::build_draw_list;
pub(crate) use builder::{json_f32, json_string_vec, read_component_json};
pub use types::{DrawCmd, DrawLayer, DrawList, DrawShape, LayerMask, LegendEntry, RectF32, Rgba8};
