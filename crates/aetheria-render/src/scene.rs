//! Scene extraction, 2D lighting/occluders, sprite atlas, and GPU 5×7 font atlas.

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use aetheria_perception::{
    DrawCmd, DrawLayer, DrawList, DrawShape, FONT_ADVANCE, FONT_HEIGHT, FONT_WIDTH, Rgba8,
    glyph_rows,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::batch::{GpuPrimitiveInstance, PrimitiveKind, rgba8_to_f32};
use crate::camera::Camera2D;
use crate::presentation::PresentationState;
use crate::types::MaterialEffect;

/// Width in pixels of the embedded deterministic 5×7 ASCII bitmap font atlas (`16 × 6`).
pub const FONT_ATLAS_WIDTH: u32 = 16 * 6;
/// Height in pixels of the embedded deterministic 5×7 ASCII bitmap font atlas (`6 × 8`).
pub const FONT_ATLAS_HEIGHT: u32 = 6 * 8;

/// Dynamic 2D point or spot light evaluated in `lighting_2d.wgsl`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneLight2D {
    /// World X position (Y-down).
    pub x: f32,
    /// World Y position (Y-down).
    pub y: f32,
    /// Maximum attenuation radius in world units.
    pub radius: f32,
    /// Distance falloff exponent (`>= 1.0`).
    pub falloff: f32,
    /// Linear RGB color (`[0.0..=1.0]`).
    pub color: [f32; 3],
    /// HDR intensity multiplier.
    pub intensity: f32,
    /// Normalized spot direction `(dx, dy)` (ignored when `cos_half_angle <= -1.0`).
    pub dir: [f32; 2],
    /// Cosine of spot half-angle (`-1.0` = omnidirectional point light).
    pub cos_half_angle: f32,
    /// Enables analytical 2D SDF soft-shadow raymarching against wall occluders.
    pub casts_shadows: bool,
}

impl SceneLight2D {
    /// Creates an omnidirectional point light.
    #[must_use]
    pub const fn point(
        x: f32,
        y: f32,
        radius: f32,
        color: [f32; 3],
        intensity: f32,
        casts_shadows: bool,
    ) -> Self {
        Self {
            x,
            y,
            radius,
            falloff: 1.8,
            color,
            intensity,
            dir: [1.0, 0.0],
            cos_half_angle: -1.0,
            casts_shadows,
        }
    }

    /// Converts to GPU storage buffer layout (48 bytes, 16-byte aligned).
    #[must_use]
    pub fn to_gpu(&self) -> GpuLight2D {
        GpuLight2D {
            pos_radius: [
                canonicalize_f32(self.x),
                canonicalize_f32(self.y),
                canonicalize_f32(self.radius.max(1.0)),
                canonicalize_f32(self.falloff.max(1.0)),
            ],
            color_int: [
                canonicalize_f32(self.color[0]),
                canonicalize_f32(self.color[1]),
                canonicalize_f32(self.color[2]),
                canonicalize_f32(self.intensity.max(0.0)),
            ],
            dir_cone: [
                canonicalize_f32(self.dir[0]),
                canonicalize_f32(self.dir[1]),
                canonicalize_f32(self.cos_half_angle),
                if self.casts_shadows { 1.0 } else { 0.0 },
            ],
        }
    }
}

/// 16-byte aligned GPU light record (48 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct GpuLight2D {
    /// `(x, y, radius, falloff)`.
    pub pos_radius: [f32; 4],
    /// `(r, g, b, intensity)`.
    pub color_int: [f32; 4],
    /// `(dir_x, dir_y, cos_half_angle, casts_shadows)`.
    pub dir_cone: [f32; 4],
}

/// Axis-aligned shadow-casting occluder box in Y-down world space.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShadowOccluder2D {
    /// Left bound.
    pub min_x: f32,
    /// Top bound.
    pub min_y: f32,
    /// Right bound.
    pub max_x: f32,
    /// Bottom bound.
    pub max_y: f32,
}

impl ShadowOccluder2D {
    /// Converts to 16-byte aligned GPU storage layout (16 bytes).
    #[must_use]
    pub fn to_gpu(&self) -> GpuOccluder2D {
        GpuOccluder2D {
            aabb: [
                canonicalize_f32(self.min_x),
                canonicalize_f32(self.min_y),
                canonicalize_f32(self.max_x),
                canonicalize_f32(self.max_y),
            ],
        }
    }
}

/// 16-byte aligned GPU occluder record (16 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct GpuOccluder2D {
    /// `(min_x, min_y, max_x, max_y)`.
    pub aabb: [f32; 4],
}

/// Ambient and SDF soft-shadow lighting parameters.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LightingConfig {
    /// Ambient light RGB color.
    pub ambient_color: [f32; 3],
    /// Ambient light intensity scalar.
    pub ambient_intensity: f32,
    /// Penumbra softness factor `k` passed to analytical SDF raymarching.
    pub shadow_softness: f32,
    /// Subtle indirect bounce illumination lifting deep shadows.
    pub gi_bounce: f32,
    /// Maximum raymarch steps per light/pixel.
    pub shadow_steps: u32,
}

impl Default for LightingConfig {
    fn default() -> Self {
        Self {
            ambient_color: [0.32, 0.38, 0.56],
            ambient_intensity: 0.42,
            shadow_softness: 8.0,
            gi_bounce: 0.35,
            shadow_steps: 24,
        }
    }
}

/// UV sub-rectangle inside a [`SpriteAtlas`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AtlasRegion {
    /// Normalized left UV.
    pub u0: f32,
    /// Normalized top UV.
    pub v0: f32,
    /// Normalized right UV.
    pub u1: f32,
    /// Normalized bottom UV.
    pub v1: f32,
    /// Source width in pixels.
    pub width_px: u32,
    /// Source height in pixels.
    pub height_px: u32,
}

/// Deterministic CPU/GPU texture atlas storing RGBA8 pixel data and named regions.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteAtlas {
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA8 pixels (`width * height * 4`).
    pub rgba: Vec<u8>,
    /// Named UV regions keyed canonically by ASCII/string ID.
    pub regions: BTreeMap<String, AtlasRegion>,
}

impl SpriteAtlas {
    /// Builds the deterministic `96×48` 5×7 printable-ASCII bitmap font atlas
    /// directly from [`aetheria_perception::glyph_rows`] (zero host OS fonts).
    #[must_use]
    pub fn build_font_atlas() -> Self {
        let w = FONT_ATLAS_WIDTH;
        let h = FONT_ATLAS_HEIGHT;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let mut regions = BTreeMap::new();

        for code in 0x20u8..=0x7Eu8 {
            let idx = (code - 0x20) as u32;
            let col = idx % 16;
            let row = idx / 16;
            let cell_x = col * 6;
            let cell_y = row * 8;
            let ch = code as char;
            let rows = glyph_rows(ch);

            for (gy, bits) in rows.iter().enumerate() {
                for gx in 0..FONT_WIDTH {
                    let on = ((bits >> (FONT_WIDTH - 1 - gx)) & 1) != 0;
                    if on {
                        let px = cell_x + gx;
                        let py = cell_y + gy as u32;
                        let offset = ((py * w + px) * 4) as usize;
                        rgba[offset] = 255;
                        rgba[offset + 1] = 255;
                        rgba[offset + 2] = 255;
                        rgba[offset + 3] = 255;
                    }
                }
            }

            regions.insert(
                ch.to_string(),
                AtlasRegion {
                    u0: cell_x as f32 / w as f32,
                    v0: cell_y as f32 / h as f32,
                    u1: (cell_x + FONT_WIDTH) as f32 / w as f32,
                    v1: (cell_y + FONT_HEIGHT) as f32 / h as f32,
                    width_px: FONT_WIDTH,
                    height_px: FONT_HEIGHT,
                },
            );
        }

        Self {
            width: w,
            height: h,
            rgba,
            regions,
        }
    }

    /// Returns the UV rect `(u0, v0, u1, v1)` for ASCII character `ch` (fallback `?`).
    #[must_use]
    pub fn glyph_uv(&self, ch: char) -> [f32; 4] {
        let code = if (' '..='~').contains(&ch) {
            ch as u8
        } else {
            b'?'
        };
        let idx = (code - 0x20) as u32;
        let col = idx % 16;
        let row = idx / 16;
        let cell_x = col * 6;
        let cell_y = row * 8;
        [
            cell_x as f32 / self.width as f32,
            cell_y as f32 / self.height as f32,
            (cell_x + FONT_WIDTH) as f32 / self.width as f32,
            (cell_y + FONT_HEIGHT) as f32 / self.height as f32,
        ]
    }
}

/// Extracted HDR scene + crisp post-tonemap overlay batches ready for GPU upload.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderScene {
    /// Active Y-down 2D camera.
    pub camera: Camera2D,
    /// Clear background color.
    pub background: [f32; 4],
    /// HDR world instances (`Tiles`, `NavGrid`, `Sprites`).
    pub scene_instances: Vec<GpuPrimitiveInstance>,
    /// Presentation-only particle instances rendered in `particle_pass` (post-tonemap).
    pub particle_instances: Vec<GpuPrimitiveInstance>,
    /// Post-tonemap crisp semantic overlay instances (`Hitboxes`, `Hurtboxes`, `Velocities`, `Violations`, `Ids`).
    pub overlay_instances: Vec<GpuPrimitiveInstance>,
    /// Dynamic 2D lights extracted from entities and cues.
    pub lights: Vec<SceneLight2D>,
    /// Wall shadow occluders extracted from tile geometry.
    pub occluders: Vec<ShadowOccluder2D>,
    /// Ambient and soft-shadow lighting configuration.
    pub lighting: LightingConfig,
    /// Current screen shake amplitude (modulates chromatic aberration in `post_agx.wgsl`).
    pub shake_magnitude: f32,
}

impl RenderScene {
    /// Extracts a complete [`RenderScene`] from an immutable [`DrawList`] and optional
    /// downstream [`PresentationState`] (zero simulation mutation paths).
    #[must_use]
    pub fn from_draw_list(
        list: &DrawList,
        presentation: Option<&PresentationState>,
        lighting_enabled: bool,
    ) -> Self {
        let shake_amp = presentation.map_or(0.0, PresentationState::shake_amplitude);
        let shake_x = canonicalize_f32(shake_amp * 0.65);
        let shake_y = canonicalize_f32(-shake_amp * 0.35);
        let camera = Camera2D::from_viewport(list.viewport).with_shake(shake_x, shake_y);
        let font_atlas = SpriteAtlas::build_font_atlas();

        let mut scene_instances = Vec::new();
        let mut overlay_instances = Vec::new();
        let mut lights = Vec::new();
        let mut occluders = Vec::new();
        let mut found_player_light = false;

        for cmd in &list.commands {
            let is_overlay = matches!(
                cmd.layer,
                DrawLayer::Hurtboxes
                    | DrawLayer::Hitboxes
                    | DrawLayer::Velocities
                    | DrawLayer::Violations
                    | DrawLayer::Ids
            );
            let target = if is_overlay {
                &mut overlay_instances
            } else {
                &mut scene_instances
            };

            push_cmd_instances(cmd, &font_atlas, target);

            if lighting_enabled {
                extract_lights_and_occluders(
                    cmd,
                    &mut lights,
                    &mut occluders,
                    &mut found_player_light,
                );
            }
        }

        // Ensure at least one gentle center fill light if lighting is enabled on an empty scene.
        if lighting_enabled && lights.is_empty() {
            let (cx, cy) = list.viewport.center();
            let radius = list.viewport.w.max(list.viewport.h).max(160.0) * 0.85;
            lights.push(SceneLight2D::point(
                cx,
                cy,
                radius,
                [0.95, 0.92, 0.85],
                1.35,
                false,
            ));
        }

        Self {
            camera,
            background: rgba8_to_f32(list.background),
            scene_instances,
            particle_instances: Vec::new(),
            overlay_instances,
            lights,
            occluders,
            lighting: LightingConfig::default(),
            shake_magnitude: canonicalize_f32(shake_amp),
        }
    }

    /// Applies a [`MaterialEffect`] to a scene instance by index. Returns `false` if out of bounds.
    pub fn apply_material_effect(&mut self, index: usize, effect: &MaterialEffect) -> bool {
        if let Some(inst) = self.scene_instances.get_mut(index) {
            inst.apply_material_effect(effect);
            true
        } else {
            false
        }
    }

    /// Appends a scene instance with `effect` packed into its `meta[2..4]` fields.
    pub fn push_scene_instance_with_effect(
        &mut self,
        inst: GpuPrimitiveInstance,
        effect: &MaterialEffect,
    ) {
        self.scene_instances.push(inst.with_material_effect(effect));
    }
}

fn emissive_for_color(color: Rgba8, layer: DrawLayer) -> [f32; 4] {
    if layer == DrawLayer::Tiles {
        return [0.0, 0.0, 0.0, 0.0];
    }
    if color == Rgba8::PROJECTILE {
        [1.0, 0.85, 0.25, 2.2]
    } else if color == Rgba8::PICKUP {
        [0.35, 1.0, 0.55, 1.3]
    } else if color == Rgba8::PLAYER {
        [0.35, 0.82, 1.0, 0.9]
    } else if color == Rgba8::VIOLATION {
        [1.0, 0.05, 0.55, 2.0]
    } else {
        [0.0, 0.0, 0.0, 0.0]
    }
}

fn push_cmd_instances(cmd: &DrawCmd, atlas: &SpriteAtlas, out: &mut Vec<GpuPrimitiveInstance>) {
    let layer_id = cmd.layer as u32;
    match &cmd.shape {
        DrawShape::FillRect { rect, color } => {
            let (cx, cy) = rect.center();
            let hw = (rect.w * 0.5).max(0.25);
            let hh = (rect.h * 0.5).max(0.25);
            let kind = if cmd.layer == DrawLayer::Sprites {
                PrimitiveKind::RoundedRect as u32
            } else {
                PrimitiveKind::Rect as u32
            };
            out.push(GpuPrimitiveInstance {
                center_half: [cx, cy, hw, hh],
                geom: [cx, cy, 0.0, 0.0],
                color: rgba8_to_f32(*color),
                emissive: emissive_for_color(*color, cmd.layer),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [0.0, (hw.min(hh) * 0.22).min(2.5), 0.0, 1.0],
                meta: [kind, layer_id, 0, 0],
            });
        }
        DrawShape::StrokeRect { rect, color, width } => {
            let (cx, cy) = rect.center();
            let hw = (rect.w * 0.5).max(0.25);
            let hh = (rect.h * 0.5).max(0.25);
            out.push(GpuPrimitiveInstance {
                center_half: [cx, cy, hw, hh],
                geom: [cx, cy, 0.0, 0.0],
                color: rgba8_to_f32(*color),
                emissive: emissive_for_color(*color, cmd.layer),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [width.max(0.5), 0.0, 1.0, 1.0],
                meta: [PrimitiveKind::Rect as u32, layer_id, 0, 0],
            });
        }
        DrawShape::FillCircle {
            cx,
            cy,
            radius,
            color,
        } => {
            let r = radius.max(0.5);
            out.push(GpuPrimitiveInstance {
                center_half: [*cx, *cy, r, r],
                geom: [*cx, *cy, r, 0.0],
                color: rgba8_to_f32(*color),
                emissive: emissive_for_color(*color, cmd.layer),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [0.0, r, 0.0, 1.0],
                meta: [PrimitiveKind::Circle as u32, layer_id, 0, 0],
            });
        }
        DrawShape::StrokeCircle {
            cx,
            cy,
            radius,
            color,
            width,
        } => {
            let r = radius.max(0.5);
            out.push(GpuPrimitiveInstance {
                center_half: [*cx, *cy, r, r],
                geom: [*cx, *cy, r, 0.0],
                color: rgba8_to_f32(*color),
                emissive: emissive_for_color(*color, cmd.layer),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [width.max(0.5), r, 1.0, 1.0],
                meta: [PrimitiveKind::Circle as u32, layer_id, 0, 0],
            });
        }
        DrawShape::Line {
            x0,
            y0,
            x1,
            y1,
            color,
            width,
        } => {
            let min_x = x0.min(*x1);
            let min_y = y0.min(*y1);
            let max_x = x0.max(*x1);
            let max_y = y0.max(*y1);
            let cx = (min_x + max_x) * 0.5;
            let cy = (min_y + max_y) * 0.5;
            let hw = ((max_x - min_x) * 0.5).max(1.0);
            let hh = ((max_y - min_y) * 0.5).max(1.0);
            out.push(GpuPrimitiveInstance {
                center_half: [cx, cy, hw, hh],
                geom: [*x0, *y0, *x1, *y1],
                color: rgba8_to_f32(*color),
                emissive: emissive_for_color(*color, cmd.layer),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [width.max(0.5), 0.0, 1.0, 1.0],
                meta: [PrimitiveKind::Line as u32, layer_id, 0, 0],
            });
        }
        DrawShape::Arrow {
            x0,
            y0,
            x1,
            y1,
            color,
            width,
        } => {
            let min_x = x0.min(*x1);
            let min_y = y0.min(*y1);
            let max_x = x0.max(*x1);
            let max_y = y0.max(*y1);
            let pad = width.max(1.0) * 3.0;
            let cx = (min_x + max_x) * 0.5;
            let cy = (min_y + max_y) * 0.5;
            let hw = ((max_x - min_x) * 0.5 + pad).max(2.0);
            let hh = ((max_y - min_y) * 0.5 + pad).max(2.0);
            out.push(GpuPrimitiveInstance {
                center_half: [cx, cy, hw, hh],
                geom: [*x0, *y0, *x1, *y1],
                color: rgba8_to_f32(*color),
                emissive: emissive_for_color(*color, cmd.layer),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [width.max(0.5), 0.0, 1.0, 1.0],
                meta: [PrimitiveKind::Arrow as u32, layer_id, 0, 0],
            });
        }
        DrawShape::Label {
            x,
            y,
            text,
            color,
            bg,
        } => {
            if text.is_empty() {
                return;
            }
            let char_count = text.chars().count() as f32;
            let total_w = (char_count * FONT_ADVANCE as f32 - 1.0).max(FONT_WIDTH as f32);
            if let Some(bg_col) = bg {
                let pad_x = 1.5;
                let pad_y = 1.0;
                out.push(GpuPrimitiveInstance {
                    center_half: [
                        x + total_w * 0.5,
                        y + FONT_HEIGHT as f32 * 0.5,
                        total_w * 0.5 + pad_x,
                        FONT_HEIGHT as f32 * 0.5 + pad_y,
                    ],
                    geom: [*x, *y, 0.0, 0.0],
                    color: rgba8_to_f32(*bg_col),
                    emissive: [0.0; 4],
                    uv_rect: [0.0, 0.0, 1.0, 1.0],
                    params: [0.0, 1.0, 0.0, 1.0],
                    meta: [PrimitiveKind::RoundedRect as u32, layer_id, 0, 0],
                });
            }
            let fg = rgba8_to_f32(*color);
            for (i, ch) in text.chars().enumerate() {
                let gx = x + (i as u32 * FONT_ADVANCE) as f32;
                let uv = atlas.glyph_uv(ch);
                out.push(GpuPrimitiveInstance {
                    center_half: [
                        gx + FONT_WIDTH as f32 * 0.5,
                        y + FONT_HEIGHT as f32 * 0.5,
                        FONT_WIDTH as f32 * 0.5,
                        FONT_HEIGHT as f32 * 0.5,
                    ],
                    geom: [gx, *y, 0.0, 0.0],
                    color: fg,
                    emissive: [0.0; 4],
                    uv_rect: uv,
                    params: [0.0, 0.0, 0.0, 1.0],
                    meta: [PrimitiveKind::GlyphMask as u32, layer_id, 0, 0],
                });
            }
        }
    }
}

fn extract_lights_and_occluders(
    cmd: &DrawCmd,
    lights: &mut Vec<SceneLight2D>,
    occluders: &mut Vec<ShadowOccluder2D>,
    found_player_light: &mut bool,
) {
    match (cmd.layer, &cmd.shape) {
        (DrawLayer::Tiles, DrawShape::FillRect { rect, color }) if *color == Rgba8::WALL => {
            occluders.push(ShadowOccluder2D {
                min_x: rect.x,
                min_y: rect.y,
                max_x: rect.x + rect.w,
                max_y: rect.y + rect.h,
            });
        }
        (DrawLayer::Sprites, DrawShape::FillCircle { cx, cy, color, .. }) => {
            if *color == Rgba8::PLAYER && !*found_player_light {
                *found_player_light = true;
                lights.push(SceneLight2D::point(
                    *cx,
                    *cy,
                    160.0,
                    [1.0, 0.90, 0.72],
                    2.1,
                    true,
                ));
            } else if *color == Rgba8::PROJECTILE {
                lights.push(SceneLight2D::point(
                    *cx,
                    *cy,
                    56.0,
                    [1.0, 0.80, 0.25],
                    1.6,
                    false,
                ));
            } else if *color == Rgba8::PICKUP {
                lights.push(SceneLight2D::point(
                    *cx,
                    *cy,
                    48.0,
                    [0.35, 1.0, 0.55],
                    1.2,
                    false,
                ));
            }
        }
        (DrawLayer::Sprites, DrawShape::FillRect { rect, color }) => {
            let (cx, cy) = rect.center();
            if *color == Rgba8::PLAYER && !*found_player_light {
                *found_player_light = true;
                lights.push(SceneLight2D::point(
                    cx,
                    cy,
                    160.0,
                    [1.0, 0.90, 0.72],
                    2.1,
                    true,
                ));
            } else if *color == Rgba8::DOOR {
                lights.push(SceneLight2D::point(
                    cx,
                    cy,
                    64.0,
                    [1.0, 0.62, 0.22],
                    1.0,
                    false,
                ));
            }
        }
        (DrawLayer::Violations, DrawShape::StrokeCircle { cx, cy, .. }) => {
            lights.push(SceneLight2D::point(
                *cx,
                *cy,
                40.0,
                [1.0, 0.1, 0.55],
                1.4,
                false,
            ));
        }
        _ => {}
    }
}
