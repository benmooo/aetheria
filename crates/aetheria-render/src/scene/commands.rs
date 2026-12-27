use aetheria_math::canonicalize_f32;
use aetheria_perception::{
    DrawCmd, DrawLayer, DrawList, DrawShape, FONT_ADVANCE, FONT_HEIGHT, FONT_WIDTH, LayerMask,
    Rgba8,
};

use crate::batch::{GpuPrimitiveInstance, PrimitiveKind, rgba8_to_f32};
use crate::camera::Camera2D;
use crate::grading::{ColorGradingConfig, ScreenTransition};
use crate::presentation::PresentationState;
use crate::sort_batch::{BatchSortReport, RenderSortKey, SortableDrawItem, sort_and_batch_draws};
use crate::tilemap::{TileBatch, TilemapBatcher};
use crate::types::MaterialEffect;

use super::types::{LightingConfig, SceneLight2D, ShadowOccluder2D, SpriteAtlas};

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
    /// Post-tonemap color grading configuration applied in `post_agx.wgsl`.
    pub color_grading: ColorGradingConfig,
    /// Optional full-screen transition overlay composited after post-processing.
    pub transition: Option<ScreenTransition>,
    /// Culled tilemap batches captured via [`Self::with_tilemap`].
    pub tilemap_batches: Vec<TileBatch>,
    /// Summary of the most recent [`Self::sort_and_batch_instances`] pass.
    pub sort_report: BatchSortReport,
}

impl Default for RenderScene {
    fn default() -> Self {
        Self {
            camera: Camera2D::default(),
            background: [0.0, 0.0, 0.0, 1.0],
            scene_instances: Vec::new(),
            particle_instances: Vec::new(),
            overlay_instances: Vec::new(),
            lights: Vec::new(),
            occluders: Vec::new(),
            lighting: LightingConfig::default(),
            shake_magnitude: 0.0,
            color_grading: ColorGradingConfig::default(),
            transition: None,
            tilemap_batches: Vec::new(),
            sort_report: BatchSortReport::default(),
        }
    }
}

impl RenderScene {
    /// Creates an empty [`RenderScene`] with default camera, grading, and no instances.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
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
            color_grading: ColorGradingConfig::default(),
            transition: None,
            tilemap_batches: Vec::new(),
            sort_report: BatchSortReport::default(),
        }
    }

    /// Sets the post-tonemap [`ColorGradingConfig`] applied in `post_tonemap_pass`.
    #[must_use]
    pub fn with_color_grading(mut self, grading: ColorGradingConfig) -> Self {
        self.color_grading = grading;
        self
    }

    /// Sets an optional full-screen [`ScreenTransition`] overlay.
    #[must_use]
    pub fn with_transition(mut self, transition: Option<ScreenTransition>) -> Self {
        self.transition = transition;
        self
    }

    /// Culls `batcher` against `self.camera`, records `self.tilemap_batches`, merges visible
    /// tiles onto `LayerMask::TILES` (`DrawLayer::Tiles`), and deterministically sorts/batches.
    #[must_use]
    pub fn with_tilemap(mut self, batcher: &TilemapBatcher) -> Self {
        let _ = LayerMask::TILES;
        let batches = batcher.build_batches_for_camera(&self.camera);
        let tile_layer = DrawLayer::Tiles as u32;
        for batch in &batches {
            for inst in &batch.instances {
                let mut tile_inst = *inst;
                tile_inst.meta[1] = tile_layer;
                self.scene_instances.push(tile_inst);
            }
        }
        self.tilemap_batches = batches;
        self.sort_and_batch_instances();
        self
    }

    /// Computes a deterministic [`RenderSortKey`] for a [`GpuPrimitiveInstance`].
    #[must_use]
    pub fn sort_key_for_instance(inst: &GpuPrimitiveInstance) -> RenderSortKey {
        let layer = inst.meta[1].min(i16::MAX as u32) as i16;
        let y_sort_bp = if layer == DrawLayer::Tiles as i16 {
            0
        } else {
            let cy = inst.center_half[1];
            if cy.is_finite() {
                (cy * 100.0)
                    .round()
                    .clamp(-(1 << 21) as f32, ((1 << 21) - 1) as f32) as i32
            } else {
                0
            }
        };
        let material_id = inst.meta[0].min(u16::MAX as u32) as u16;
        let texture_id = 0;
        let blend_mode = inst.blend_mode().id() as u8;
        RenderSortKey::new(layer, y_sort_bp, material_id, texture_id, blend_mode)
    }

    /// Deterministically sorts `scene_instances` via [`RenderSortKey`] + [`sort_and_batch_draws`]
    /// and updates `self.sort_report`.
    pub fn sort_and_batch_instances(&mut self) {
        if self.scene_instances.is_empty() {
            self.sort_report = BatchSortReport::default();
            return;
        }
        let items: Vec<SortableDrawItem<GpuPrimitiveInstance>> = self
            .scene_instances
            .iter()
            .copied()
            .map(|inst| SortableDrawItem::new(Self::sort_key_for_instance(&inst), inst))
            .collect();
        let (batches, report) = sort_and_batch_draws(items);
        let mut sorted = Vec::with_capacity(report.input_count);
        for batch in batches {
            sorted.extend(batch.items);
        }
        self.scene_instances = sorted;
        self.sort_report = report;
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
