//! GPU-ready render scene JSON builder and export FFI symbol.

use aetheria_math::{canonicalize_f32, cos_f32, sin_f32};
use aetheria_perception::{DrawLayer, DrawShape, LayerMask, Rgba8, build_draw_list};
use aetheria_sim::SimRunner;
use serde_json::Value;

use crate::memory::with_state;
use crate::render_scene_types::{
    MAX_SCENE_LIGHTS, MAX_SCENE_PARTICLES, ParallaxHintJson, PointLightJson, PostFxConfigJson,
    RenderCameraJson, RenderInstanceJson, RenderParticleJson, RenderSceneInput, RenderSceneJson,
    entity_has_tag, rgba8_to_norm,
};
use crate::{DEFAULT_LEVEL_ID, MAX_RENDER_DIM};

fn build_render_scene(input: RenderSceneInput<'_>) -> RenderSceneJson {
    let RenderSceneInput {
        sim,
        level_id,
        seed,
        violations,
        cues,
        req_w,
        req_h,
        layer_mask,
    } = input;
    let level = sim.project().levels.get(level_id);
    let draw_list = build_draw_list(sim.world(), level, violations, layer_mask, None);
    let vp = draw_list.viewport;
    let tick = sim.tick().as_u64();
    let tick_f = tick as f32;

    let viewport_w = if req_w > 0 {
        req_w.min(MAX_RENDER_DIM)
    } else {
        (vp.w.max(64.0) as u32).clamp(64, MAX_RENDER_DIM)
    };
    let viewport_h = if req_h > 0 {
        req_h.min(MAX_RENDER_DIM)
    } else {
        (vp.h.max(64.0) as u32).clamp(64, MAX_RENDER_DIM)
    };

    // Determine player position and entity tags/violated ids for material/light hints.
    let mut violated_ids = std::collections::BTreeSet::new();
    for v in violations {
        for &eid in &v.entities {
            violated_ids.insert(eid.index);
        }
    }

    let mut hit_flash_ids = std::collections::BTreeSet::new();
    let mut camera_shake = 0.0_f32;
    let mut hitstop_active = false;
    for cue in cues {
        let id_low = cue.cue_id.as_str();
        if id_low == "camera_shake" {
            let amp = if cue.intensity.is_finite() {
                cue.intensity.clamp(0.0, 12.0)
            } else {
                3.0
            };
            camera_shake = camera_shake.max(amp);
        } else if id_low.contains("hitstop") {
            hitstop_active = true;
        }
        if (id_low.contains("hit") || id_low.contains("damage") || id_low.contains("flash"))
            && let Some(eid) = cue.entity_id
        {
            hit_flash_ids.insert(eid.index);
        }
    }

    let world = sim.world();
    let mut player_pos: Option<(f32, f32)> = None;
    let mut lights: Vec<PointLightJson> = Vec::new();
    let mut enemy_lights: Vec<PointLightJson> = Vec::new();
    let mut proj_lights: Vec<PointLightJson> = Vec::new();
    let mut pickup_lights: Vec<PointLightJson> = Vec::new();

    for eid in world.alive_entities() {
        let Ok(Some(tf)) = world.get_component_json(eid, "core.transform2d") else {
            continue;
        };
        let (Some(ex), Some(ey)) = (
            tf.get("x").and_then(Value::as_f64).map(|v| v as f32),
            tf.get("y").and_then(Value::as_f64).map(|v| v as f32),
        ) else {
            continue;
        };
        if !ex.is_finite() || !ey.is_finite() {
            continue;
        }
        let ex = canonicalize_f32(ex);
        let ey = canonicalize_f32(ey);

        if player_pos.is_none() && entity_has_tag(world, eid, "player") {
            player_pos = Some((ex, ey));
        } else if entity_has_tag(world, eid, "projectile") && proj_lights.len() < 12 {
            proj_lights.push(PointLightJson {
                x: ex,
                y: ey,
                radius: 48.0,
                color: [1.0, 0.82, 0.25],
                intensity: 0.95,
            });
        } else if (entity_has_tag(world, eid, "pickup") || entity_has_tag(world, eid, "key"))
            && pickup_lights.len() < 8
        {
            pickup_lights.push(PointLightJson {
                x: ex,
                y: ey,
                radius: 56.0,
                color: [0.32, 0.96, 0.56],
                intensity: 0.72,
            });
        } else if entity_has_tag(world, eid, "enemy") && enemy_lights.len() < 8 {
            enemy_lights.push(PointLightJson {
                x: ex,
                y: ey,
                radius: 44.0,
                color: [0.96, 0.28, 0.42],
                intensity: 0.48,
            });
        }
    }

    let (cam_x, cam_y) = player_pos.unwrap_or_else(|| vp.center());
    let flicker = 1.0 + 0.06 * sin_f32(tick_f * 0.17 + (seed & 0xff) as f32);
    lights.push(PointLightJson {
        x: canonicalize_f32(cam_x),
        y: canonicalize_f32(cam_y),
        radius: 156.0,
        color: [1.0, 0.86, 0.62],
        intensity: canonicalize_f32(1.15 * flicker),
    });
    for list in [proj_lights, pickup_lights, enemy_lights] {
        for l in list {
            if lights.len() >= MAX_SCENE_LIGHTS {
                break;
            }
            lights.push(l);
        }
    }

    let mut instances: Vec<RenderInstanceJson> = Vec::with_capacity(draw_list.commands.len());
    let mut hazard_lights = 0usize;
    for cmd in &draw_list.commands {
        let entity_index = cmd.entity_id.map(|e| e.index);
        let is_violated = entity_index.is_some_and(|idx| violated_ids.contains(&idx));
        let is_flashing = cmd.layer == DrawLayer::Sprites
            && entity_index.is_some_and(|idx| hit_flash_ids.contains(&idx));
        let base_z = (cmd.layer as i32 as f32) * 0.1 + (cmd.z_order as f32) * 0.005;

        match &cmd.shape {
            DrawShape::FillRect { rect, color } => {
                let is_hazard_tile = cmd.layer == DrawLayer::Tiles && *color == Rgba8::HAZARD;
                if is_hazard_tile && hazard_lights < 6 && lights.len() < MAX_SCENE_LIGHTS {
                    let (cx, cy) = rect.center();
                    lights.push(PointLightJson {
                        x: cx,
                        y: cy,
                        radius: 64.0,
                        color: [0.95, 0.2, 0.16],
                        intensity: 0.6,
                    });
                    hazard_lights += 1;
                }
                let is_wall = cmd.layer == DrawLayer::Tiles && *color == Rgba8::WALL;
                let emissive = if is_hazard_tile {
                    0.55
                } else if cmd.layer == DrawLayer::Sprites {
                    0.2
                } else {
                    0.0
                };
                instances.push(RenderInstanceJson {
                    shape: "rect",
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: canonicalize_f32(emissive),
                    corner_radius: if is_wall { 1.0 } else { 0.0 },
                    stroke_width: 0.0,
                    hit_flash: if is_flashing { 1.0 } else { 0.0 },
                    outline_px: if is_violated {
                        2.0
                    } else if is_wall {
                        0.5
                    } else {
                        0.0
                    },
                    outline_color: if is_violated {
                        [1.0, 0.0, 0.5, 1.0]
                    } else {
                        [0.06, 0.09, 0.16, 0.65]
                    },
                    dissolve: 0.0,
                    blend_mode: "alpha",
                    entity_id: entity_index,
                });
            }
            DrawShape::StrokeRect { rect, color, width } => {
                instances.push(RenderInstanceJson {
                    shape: "rect_stroke",
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: 0.35,
                    corner_radius: 0.0,
                    stroke_width: canonicalize_f32(*width),
                    hit_flash: 0.0,
                    outline_px: 0.0,
                    outline_color: [0.0, 0.0, 0.0, 0.0],
                    dissolve: 0.0,
                    blend_mode: "alpha",
                    entity_id: entity_index,
                });
            }
            DrawShape::FillCircle {
                cx,
                cy,
                radius,
                color,
            } => {
                let is_proj = *color == Rgba8::PROJECTILE && cmd.layer == DrawLayer::Sprites;
                let is_actor = cmd.layer == DrawLayer::Sprites
                    && (*color == Rgba8::PLAYER || *color == Rgba8::PICKUP);
                let emissive = if is_proj {
                    1.65
                } else if is_actor {
                    0.35
                } else if cmd.layer == DrawLayer::Sprites {
                    0.12
                } else {
                    0.0
                };
                let d = canonicalize_f32((*radius) * 2.0);
                instances.push(RenderInstanceJson {
                    shape: "circle",
                    x: canonicalize_f32(*cx - *radius),
                    y: canonicalize_f32(*cy - *radius),
                    w: d,
                    h: d,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: canonicalize_f32(emissive),
                    corner_radius: 0.0,
                    stroke_width: 0.0,
                    hit_flash: if is_flashing { 1.0 } else { 0.0 },
                    outline_px: if is_violated {
                        2.0
                    } else if is_actor {
                        1.0
                    } else {
                        0.0
                    },
                    outline_color: if is_violated {
                        [1.0, 0.0, 0.5, 1.0]
                    } else {
                        [0.04, 0.07, 0.14, 0.9]
                    },
                    dissolve: 0.0,
                    blend_mode: if is_proj { "additive" } else { "alpha" },
                    entity_id: entity_index,
                });
            }
            DrawShape::StrokeCircle {
                cx,
                cy,
                radius,
                color,
                width,
            } => {
                let d = canonicalize_f32((*radius) * 2.0);
                instances.push(RenderInstanceJson {
                    shape: "ring",
                    x: canonicalize_f32(*cx - *radius),
                    y: canonicalize_f32(*cy - *radius),
                    w: d,
                    h: d,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: if cmd.layer == DrawLayer::Violations {
                        1.1
                    } else {
                        0.25
                    },
                    corner_radius: 0.0,
                    stroke_width: canonicalize_f32(*width),
                    hit_flash: 0.0,
                    outline_px: 0.0,
                    outline_color: [0.0, 0.0, 0.0, 0.0],
                    dissolve: 0.0,
                    blend_mode: if cmd.layer == DrawLayer::Violations {
                        "additive"
                    } else {
                        "alpha"
                    },
                    entity_id: entity_index,
                });
            }
            DrawShape::Line {
                x0,
                y0,
                x1,
                y1,
                color,
                width,
            }
            | DrawShape::Arrow {
                x0,
                y0,
                x1,
                y1,
                color,
                width,
            } => {
                instances.push(RenderInstanceJson {
                    shape: "line",
                    x: *x0,
                    y: *y0,
                    w: *x1,
                    h: *y1,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: 0.25,
                    corner_radius: 0.0,
                    stroke_width: canonicalize_f32(*width),
                    hit_flash: 0.0,
                    outline_px: 0.0,
                    outline_color: [0.0, 0.0, 0.0, 0.0],
                    dissolve: 0.0,
                    blend_mode: "alpha",
                    entity_id: entity_index,
                });
            }
            DrawShape::Label { .. } => {}
        }
    }

    // Deterministic particles from active presentation cues + ambient dust motes.
    let mut particles: Vec<RenderParticleJson> = Vec::new();
    for (ci, cue) in cues.iter().enumerate() {
        if cue.cue_id == "camera_shake" || particles.len() >= MAX_SCENE_PARTICLES - 12 {
            continue;
        }
        let color = if cue.cue_id.contains("hit") {
            [1.0, 0.35, 0.42, 0.95]
        } else if cue.cue_id.contains("fire") {
            [1.0, 0.85, 0.25, 0.95]
        } else if cue.cue_id.contains("dash") {
            [0.35, 0.85, 1.0, 0.85]
        } else {
            [0.5, 0.98, 0.65, 0.9]
        };
        for s in 0..4usize {
            let angle = (ci as f32 * 1.1) + (s as f32 * 1.570_796_4) + tick_f * 0.05;
            let spd = 22.0 + (s as f32) * 14.0;
            particles.push(RenderParticleJson {
                x: canonicalize_f32(cue.x + cos_f32(angle) * 3.0),
                y: canonicalize_f32(cue.y + sin_f32(angle) * 3.0),
                vx: canonicalize_f32(cos_f32(angle) * spd),
                vy: canonicalize_f32(sin_f32(angle) * spd),
                size: 3.0,
                life: 0.32,
                max_life: 0.35,
                color,
                emissive: 1.4,
            });
        }
    }

    // 12 ambient cavern dust motes drifting deterministically across the viewport.
    for i in 0..12usize {
        if particles.len() >= MAX_SCENE_PARTICLES {
            break;
        }
        let phase = (i as f32) * std::f32::consts::FRAC_PI_6 + ((seed & 0x3ff) as f32) * 0.01;
        let mx = vp.x + ((sin_f32(phase + tick_f * 0.008) * 0.5 + 0.5) * vp.w.max(64.0));
        let my = vp.y + ((cos_f32(phase * 1.3 + tick_f * 0.006) * 0.5 + 0.5) * vp.h.max(64.0));
        let alpha = 0.16 + 0.14 * (sin_f32(tick_f * 0.03 + phase) * 0.5 + 0.5);
        particles.push(RenderParticleJson {
            x: canonicalize_f32(mx),
            y: canonicalize_f32(my),
            vx: canonicalize_f32(cos_f32(phase) * 4.0),
            vy: canonicalize_f32(-3.0 - (i % 3) as f32),
            size: 1.5 + (i % 2) as f32,
            life: 1.0,
            max_life: 1.0,
            color: [0.68, 0.84, 1.0, canonicalize_f32(alpha)],
            emissive: 0.55,
        });
    }

    let parallax = vec![
        ParallaxHintJson {
            id: "far_cavern",
            scroll_x: 0.15,
            scroll_y: 0.12,
            z_depth: -2.0,
            tint: [0.05, 0.08, 0.15, 0.9],
            wrap_x: true,
            wrap_y: true,
            density: 0.35,
        },
        ParallaxHintJson {
            id: "mid_pillars",
            scroll_x: 0.42,
            scroll_y: 0.35,
            z_depth: -1.0,
            tint: [0.09, 0.14, 0.24, 0.55],
            wrap_x: true,
            wrap_y: true,
            density: 0.5,
        },
    ];

    RenderSceneJson {
        version: 1,
        tick,
        viewport_w,
        viewport_h,
        clear_color: rgba8_to_norm(draw_list.background),
        camera: RenderCameraJson {
            x: canonicalize_f32(cam_x),
            y: canonicalize_f32(cam_y),
            zoom: 1.0,
            width: vp.w,
            height: vp.h,
            bounds: [vp.x, vp.y, vp.x + vp.w, vp.y + vp.h],
            shake: canonicalize_f32(camera_shake),
        },
        parallax,
        instances,
        lights,
        particles,
        postfx: PostFxConfigJson {
            exposure: 1.08,
            bloom_threshold: 0.85,
            bloom_intensity: 0.42,
            bloom_radius: 1.25,
            ambient_color: [0.18, 0.24, 0.38],
            ambient_intensity: 0.42,
            vignette: 0.28,
            tonemap: "agx",
            hitstop_active,
        },
    }
}

/// Exports the active frame's GPU-ready render scene JSON (camera, parallax hints,
/// instanced sprites/primitives, 2D point lights, particles, and postfx config)
/// without mutating simulation state or `BLAKE3` hashes.
#[unsafe(no_mangle)]
pub extern "C" fn export_render_scene_json(
    handle: u32,
    width: u32,
    height: u32,
    layer_mask: u32,
) -> usize {
    with_state(|s| {
        let mask = LayerMask(layer_mask);
        let scene = if let Some(ww) = s.worlds.get(&handle) {
            build_render_scene(RenderSceneInput {
                sim: &ww.sim,
                level_id: &ww.level_id,
                seed: ww.seed,
                violations: &ww.last_violations,
                cues: &ww.last_cues,
                req_w: width,
                req_h: height,
                layer_mask: mask,
            })
        } else if let Some(ns) = s.net_sessions.get(&handle) {
            build_render_scene(RenderSceneInput {
                sim: ns.session.sim(),
                level_id: DEFAULT_LEVEL_ID,
                seed: 0,
                violations: &[],
                cues: &[],
                req_w: width,
                req_h: height,
                layer_mask: mask,
            })
        } else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        match serde_json::to_vec(&scene) {
            Ok(bytes) => s.set_result_bytes(bytes),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}
