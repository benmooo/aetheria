//! Per-frame tight AABB and convex-hull auto-collider extraction.

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::guardrails::{AutoCollider, generate_auto_collider};

use super::image_ops::TrimmedSheet;

/// Extracted tight AABB + convex-hull collider for a single sprite frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameCollider {
    /// 0-based row-major frame index.
    pub frame_index: u32,
    /// Tight AABB and simplified convex hull.
    pub collider: AutoCollider,
    /// Suggested TOML collider snippet ready to paste into a prefab or sprite config.
    pub toml_snippet: String,
}

/// Extracts tight non-transparent AABB colliders and TOML snippets for every frame in `sheet`.
#[must_use]
pub fn extract_frame_colliders(
    asset_id: &str,
    sheet: &TrimmedSheet,
    alpha_threshold: u8,
    max_vertices: usize,
) -> Vec<FrameCollider> {
    let mut out = Vec::new();
    for frame in &sheet.frames {
        let Some(collider) = generate_auto_collider(&frame.image, 1, alpha_threshold, max_vertices)
        else {
            continue;
        };
        let a = &collider.aabb;
        let toml_snippet = format!(
            "[colliders.{asset_id}.frame_{idx}]\noffset_x = {ox:.4}\noffset_y = {oy:.4}\nhalf_width = {hw:.4}\nhalf_height = {hh:.4}\n",
            idx = frame.index,
            ox = canonicalize_f32(a.offset_x),
            oy = canonicalize_f32(a.offset_y),
            hw = canonicalize_f32(a.half_width),
            hh = canonicalize_f32(a.half_height),
        );
        out.push(FrameCollider {
            frame_index: frame.index,
            collider,
            toml_snippet,
        });
    }
    out
}
