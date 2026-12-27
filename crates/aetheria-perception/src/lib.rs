//! Shared `DrawList` IR, Tier-0 semantic JSON digest, and Tier-1 CPU-rendered
//! annotated frames, contact sheets, and golden diffs (`tiny-skia` + embedded font).

pub mod digest;
pub mod draw_list;
pub mod font;
pub mod raster;
pub mod spatial_nav;
pub mod visual_diff;
pub mod world_graph;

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
    VisualDiffReport as RasterVisualDiffReport, diff_png, render_contact_sheet, render_frame,
};
pub use spatial_nav::{
    SpatialNavConfig, SpatialNavHint, SpatialNavRelation, SpatialNavSummary,
    compute_spatial_nav_hints,
};
pub use visual_diff::{
    VisualDiffError, VisualDiffRegion, VisualDiffReport, diff_frames_with_regions,
};
pub use world_graph::{
    SemanticWorldGraph, SemanticWorldGraphConfig, WorldGraphEdge, WorldGraphEdgeKind,
    WorldGraphNode, build_semantic_world_graph,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-perception"
}
