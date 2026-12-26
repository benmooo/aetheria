//! JSON scene DTO types and helpers for GPU-ready render scene export.

use aetheria_ecs::{EntityId, World};
use aetheria_math::canonicalize_f32;
use aetheria_perception::{LayerMask, Rgba8};
use aetheria_sim::{InvariantViolation, PresentationCue, SimWorld};
use serde::Serialize;
use serde_json::Value;

pub(crate) const MAX_SCENE_LIGHTS: usize = 32;
pub(crate) const MAX_SCENE_PARTICLES: usize = 96;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RenderCameraJson {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) zoom: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) bounds: [f32; 4],
    pub(crate) shake: f32,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ParallaxHintJson {
    pub(crate) id: &'static str,
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) z_depth: f32,
    pub(crate) tint: [f32; 4],
    pub(crate) wrap_x: bool,
    pub(crate) wrap_y: bool,
    pub(crate) density: f32,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RenderInstanceJson {
    pub(crate) shape: &'static str,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) z: f32,
    pub(crate) color: [f32; 4],
    pub(crate) emissive: f32,
    pub(crate) corner_radius: f32,
    pub(crate) stroke_width: f32,
    pub(crate) hit_flash: f32,
    pub(crate) outline_px: f32,
    pub(crate) outline_color: [f32; 4],
    pub(crate) dissolve: f32,
    pub(crate) blend_mode: &'static str,
    pub(crate) entity_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PointLightJson {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) radius: f32,
    pub(crate) color: [f32; 3],
    pub(crate) intensity: f32,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RenderParticleJson {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) vx: f32,
    pub(crate) vy: f32,
    pub(crate) size: f32,
    pub(crate) life: f32,
    pub(crate) max_life: f32,
    pub(crate) color: [f32; 4],
    pub(crate) emissive: f32,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PostFxConfigJson {
    pub(crate) exposure: f32,
    pub(crate) bloom_threshold: f32,
    pub(crate) bloom_intensity: f32,
    pub(crate) bloom_radius: f32,
    pub(crate) ambient_color: [f32; 3],
    pub(crate) ambient_intensity: f32,
    pub(crate) vignette: f32,
    pub(crate) tonemap: &'static str,
    pub(crate) hitstop_active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RenderSceneJson {
    pub(crate) version: u32,
    pub(crate) tick: u64,
    pub(crate) viewport_w: u32,
    pub(crate) viewport_h: u32,
    pub(crate) clear_color: [f32; 4],
    pub(crate) camera: RenderCameraJson,
    pub(crate) parallax: Vec<ParallaxHintJson>,
    pub(crate) instances: Vec<RenderInstanceJson>,
    pub(crate) lights: Vec<PointLightJson>,
    pub(crate) particles: Vec<RenderParticleJson>,
    pub(crate) postfx: PostFxConfigJson,
}

#[inline]
pub(crate) fn rgba8_to_norm(c: Rgba8) -> [f32; 4] {
    [
        canonicalize_f32(f32::from(c.r) / 255.0),
        canonicalize_f32(f32::from(c.g) / 255.0),
        canonicalize_f32(f32::from(c.b) / 255.0),
        canonicalize_f32(f32::from(c.a) / 255.0),
    ]
}

pub(crate) fn entity_has_tag(world: &World, eid: EntityId, target: &str) -> bool {
    let Ok(Some(tags)) = world.get_component_json(eid, "core.tags") else {
        return false;
    };
    match tags {
        Value::Array(arr) => arr.iter().any(|v| v.as_str() == Some(target)),
        Value::Object(map) => map
            .get("value")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(target))),
        _ => false,
    }
}

pub(crate) struct RenderSceneInput<'a> {
    pub(crate) sim: &'a SimWorld,
    pub(crate) level_id: &'a str,
    pub(crate) seed: u64,
    pub(crate) violations: &'a [InvariantViolation],
    pub(crate) cues: &'a [PresentationCue],
    pub(crate) req_w: u32,
    pub(crate) req_h: u32,
    pub(crate) layer_mask: LayerMask,
}
