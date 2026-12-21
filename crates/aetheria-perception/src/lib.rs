//! Shared `DrawList` IR, Tier-0 semantic JSON digest, and Tier-1 CPU-rendered
//! annotated frames, contact sheets, and golden diffs (`tiny-skia` + embedded font).

pub mod digest;
pub mod draw_list;
pub mod font;
pub mod raster;

#[cfg(test)]
mod tests;

pub use digest::{
    DEFAULT_FOCUS_RADIUS, DigestConfig, DigestMode, EntityDigest, EventDigest, SemanticDigest,
    ViolationDigest, build_semantic_digest, estimate_tokens,
};
pub use draw_list::{
    DrawCmd, DrawLayer, DrawList, DrawShape, LayerMask, LegendEntry, RectF32, Rgba8,
    build_draw_list,
};
pub use font::{
    FONT_ADVANCE, FONT_HEIGHT, FONT_WIDTH, blit_text_rgba, glyph_rows, measure_text_px,
};
#[cfg(not(target_arch = "wasm32"))]
pub use raster::write_png_artifact;
pub use raster::{
    ContactSheet, ContactSheetLegend, ContactSheetPanel, FrameBuffer, PerceptionError,
    VisualDiffReport, diff_png, render_contact_sheet, render_frame,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-perception"
}
