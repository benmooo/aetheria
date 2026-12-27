//! Lightweight runtime wiring from [`MaterialRegistry`] and [`SkeletonPose`]
//! into [`RenderScene`] GPU instance buffers.

use aetheria_math::{canonicalize_f32, hypot_f32};
use aetheria_perception::{DrawLayer, Rgba8};

use crate::batch::{GpuPrimitiveInstance, PrimitiveKind, rgba8_to_f32};
use crate::material_registry::MaterialRegistry;
use crate::skeleton::SkeletonPose;
use crate::types::MaterialEffect;

use super::commands::RenderScene;

/// World-space stroke width used for skeleton debug bone quads.
const DEBUG_BONE_WIDTH: f32 = 2.0;
/// Minimum finite bone segment length eligible for debug rendering.
const DEBUG_BONE_MIN_LENGTH: f32 = 1e-4;

impl RenderScene {
    /// Resolves the renderer [`MaterialEffect`] for `material_id` from `registry`.
    ///
    /// Returns `None` when the material is not registered.
    #[must_use]
    pub fn resolve_material_effect(
        registry: &MaterialRegistry,
        material_id: &str,
    ) -> Option<MaterialEffect> {
        registry.material_effect(material_id)
    }

    /// Applies a registered material's [`MaterialEffect`] to `scene_instances[index]`.
    ///
    /// Returns `false` without mutating the scene when `index` is out of bounds or
    /// `material_id` is not registered.
    pub fn apply_registered_material(
        &mut self,
        index: usize,
        registry: &MaterialRegistry,
        material_id: &str,
    ) -> bool {
        let Some(effect) = Self::resolve_material_effect(registry, material_id) else {
            return false;
        };
        self.apply_material_effect(index, &effect)
    }

    /// Appends `inst` to `scene_instances` with a registered material's effect applied.
    ///
    /// Returns `false` and does not push when `material_id` is not registered.
    pub fn push_scene_instance_with_registered_material(
        &mut self,
        inst: GpuPrimitiveInstance,
        registry: &MaterialRegistry,
        material_id: &str,
    ) -> bool {
        let Some(effect) = Self::resolve_material_effect(registry, material_id) else {
            return false;
        };
        self.push_scene_instance_with_effect(inst, &effect);
        true
    }

    /// Appends one capsule-SDF debug quad per finite, non-degenerate bone in `pose`.
    ///
    /// Instances are appended to `overlay_instances` on [`DrawLayer::Velocities`] in
    /// ascending `pose.bones` order. Bones with non-finite positions/tips or segment
    /// length `<= 1e-4` are skipped. Returns the number of instances appended.
    pub fn append_skeleton_debug_quads(&mut self, pose: &SkeletonPose, color: Rgba8) -> usize {
        let rgba = rgba8_to_f32(color);
        let layer_id = DrawLayer::Velocities as u32;
        let mut appended = 0usize;
        for bone in &pose.bones {
            let start = bone.world_position;
            let tip = bone.tip_position;
            if !start.is_finite() || !tip.is_finite() {
                continue;
            }
            let x0 = canonicalize_f32(start.x);
            let y0 = canonicalize_f32(start.y);
            let x1 = canonicalize_f32(tip.x);
            let y1 = canonicalize_f32(tip.y);
            let dx = canonicalize_f32(x1 - x0);
            let dy = canonicalize_f32(y1 - y0);
            if !dx.is_finite() || !dy.is_finite() {
                continue;
            }
            let length = hypot_f32(dx, dy);
            if !length.is_finite() || length <= DEBUG_BONE_MIN_LENGTH {
                continue;
            }
            let min_x = x0.min(x1);
            let min_y = y0.min(y1);
            let max_x = x0.max(x1);
            let max_y = y0.max(y1);
            let cx = canonicalize_f32((min_x + max_x) * 0.5);
            let cy = canonicalize_f32((min_y + max_y) * 0.5);
            let hw = canonicalize_f32(((max_x - min_x) * 0.5).max(1.0));
            let hh = canonicalize_f32(((max_y - min_y) * 0.5).max(1.0));
            if !cx.is_finite() || !cy.is_finite() || !hw.is_finite() || !hh.is_finite() {
                continue;
            }
            self.overlay_instances.push(GpuPrimitiveInstance {
                center_half: [cx, cy, hw, hh],
                geom: [x0, y0, x1, y1],
                color: rgba,
                emissive: [0.0; 4],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [DEBUG_BONE_WIDTH, 0.0, 0.0, 1.0],
                meta: [PrimitiveKind::Line as u32, layer_id, 0, 0],
            });
            appended += 1;
        }
        appended
    }
}
