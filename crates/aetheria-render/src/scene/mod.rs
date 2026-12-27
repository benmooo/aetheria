//! Scene extraction, 2D lighting/occluders, sprite atlas, and GPU 5×7 font atlas.

mod commands;
mod runtime_wiring;
#[cfg(test)]
mod tests;
mod types;

pub use commands::RenderScene;
pub use types::{
    AtlasRegion, FONT_ATLAS_HEIGHT, FONT_ATLAS_WIDTH, GpuLight2D, GpuOccluder2D, LightingConfig,
    SceneLight2D, ShadowOccluder2D, SpriteAtlas,
};
