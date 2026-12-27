use aetheria_blueprint::{Health, Inventory, Stamina, Tags};
use aetheria_math::canonicalize_f32;
use aetheria_perception::{
    DigestConfig, DigestMode, DrawCmd, DrawLayer, DrawList, DrawShape, LayerMask, RectF32,
    build_draw_list, build_semantic_digest,
};
use aetheria_render::{DEFAULT_TICK_HZ, RenderScene, interpolate_draw_lists};
use aetheria_sim::SimRunner;
use aetheria_ui::{
    LayoutOptions, UiDataContext, UiValidationConfig, solve_layout, validate_ui_screen,
};

use super::PlayerRuntime;
use super::sinks::RenderPresentationParams;
use super::types::{PlayerError, PlayerTelemetry, RenderedPlayerFrame};

impl PlayerRuntime {
    /// Builds an immutable [`RenderScene`] combining the interpolated gameplay `DrawList`,
    /// composited declarative UI overlay, dynamic lights, color grading, screen transition,
    /// culled tilemap batches, deterministic sort/batch pass, and cosmetic particles for
    /// presentation via [`aetheria_render::WgpuSurfacePresenter`].
    #[must_use]
    pub fn build_live_render_scene(&self, interpolation_alpha: f32) -> RenderScene {
        let alpha = if interpolation_alpha.is_finite() {
            interpolation_alpha.clamp(0.0, 1.0)
        } else {
            self.last_alpha
        };
        let mut frame_list = match (&self.prev_tick_draw_list, &self.curr_tick_draw_list) {
            (Some(prev), Some(curr)) => interpolate_draw_lists(prev, curr, alpha),
            (None, Some(curr)) => curr.clone(),
            _ => self.build_gameplay_draw_list(),
        };

        if let Some(screen) = &self.ui_screen {
            let data = self.build_ui_data_context();
            let layout = solve_layout(
                screen,
                self.config.width,
                self.config.height,
                LayoutOptions {
                    locale: self.ui_locales.primary(),
                    fallback_locale: self.ui_locales.fallback(),
                    data: Some(&data),
                    focused_widget: self.ui_focus.focused_id.as_deref(),
                    focused_slot: self.ui_focus.focused_slot,
                },
            );
            let start_seq = frame_list
                .commands
                .last()
                .map_or(0, |cmd| cmd.seq.saturating_add(1));
            let ui_cmds = layout.to_perception_draw_cmds(start_seq);
            let sx = if self.config.width > 0 {
                frame_list.viewport.w / (self.config.width as f32)
            } else {
                1.0
            };
            let sy = if self.config.height > 0 {
                frame_list.viewport.h / (self.config.height as f32)
            } else {
                1.0
            };
            for mut cmd in ui_cmds {
                scale_ui_cmd_to_world(&mut cmd, &frame_list.viewport, sx, sy);
                frame_list.commands.push(cmd);
            }
        }

        let mut scene = RenderScene::from_draw_list(
            &frame_list,
            Some(&self.presentation),
            self.config.postfx.enable_lighting,
        )
        .with_color_grading(self.color_grading)
        .with_transition(self.screen_transition);
        if let Some(batcher) = &self.tilemap_batcher {
            scene = scene.with_tilemap(batcher);
        } else {
            scene.sort_and_batch_instances();
        }
        if self.config.postfx.enable_particles {
            scene.particle_instances = self.particles.to_instances(DrawLayer::Sprites as u32);
        }
        scene
    }

    /// Advances the decoupled [`aetheria_render::FrameClock`] by `frame_dt_ns`, executes `0..=max_catchup_ticks`
    /// fixed ticks, updates downstream presentation/particles, composites the active UI overlay,
    /// and renders one player frame.
    pub fn advance_frame(&mut self, frame_dt_ns: u64) -> Result<RenderedPlayerFrame, PlayerError> {
        let _ = self.step_simulation_frame(frame_dt_ns)?;
        self.render_current_frame()
    }

    /// Runs an exact number of fixed simulation ticks (headless CLI/test convenience)
    /// and renders the resulting player frame.
    pub fn run_ticks(&mut self, ticks: u64) -> Result<RenderedPlayerFrame, PlayerError> {
        for _ in 0..ticks {
            let _ = self.step_tick()?;
            let (target_x, target_y) = self.player_pos().unwrap_or((0.0, 0.0));
            self.presentation.advance_frame(target_x, target_y);
            self.particles.advance(1.0 / DEFAULT_TICK_HZ as f32);
        }
        self.last_alpha = 0.0;
        self.render_current_frame()
    }

    /// Builds a read-only [`UiDataContext`] from the current [`aetheria_perception::SemanticDigest`]
    /// plus player HUD paths (`player.hp_bp`, `player.max_hp_bp`, `player.stamina_bp`, etc.).
    #[must_use]
    pub fn build_ui_data_context(&self) -> UiDataContext {
        let digest = build_semantic_digest(
            self.sim.world(),
            self.last_sim_hash,
            &self.last_step_events,
            &self.last_violations,
            DigestMode::Full,
            &DigestConfig::default(),
        );
        let mut ctx = UiDataContext::from_semantic_digest(&digest);
        ctx.set_path("player.tick", serde_json::json!(self.sim.tick().as_u64()));

        for (eid, tags) in self.sim.world().iter::<Tags>() {
            if !tags.contains("player") {
                continue;
            }
            if let Some(hp) = self.sim.world().get::<Health>(eid) {
                ctx.set_path("player.hp_bp", serde_json::json!(hp.hp_bp));
                ctx.set_path("player.max_hp_bp", serde_json::json!(hp.max_hp_bp));
            }
            if let Some(stam) = self.sim.world().get::<Stamina>(eid) {
                ctx.set_path("player.stamina_bp", serde_json::json!(stam.stamina_bp));
                ctx.set_path(
                    "player.max_stamina_bp",
                    serde_json::json!(stam.max_stamina_bp),
                );
            }
            if let Some(inv) = self.sim.world().get::<Inventory>(eid) {
                ctx.set_path("player.gold_bp", serde_json::json!(inv.gold_bp));
                ctx.set_path("player.keys_count", serde_json::json!(inv.keys.len()));
            }
            break;
        }
        ctx
    }

    /// Renders the current interpolated scene + composited declarative UI overlay.
    pub fn render_current_frame(&mut self) -> Result<RenderedPlayerFrame, PlayerError> {
        let base_list = match (&self.prev_tick_draw_list, &self.curr_tick_draw_list) {
            (Some(prev), Some(curr)) => interpolate_draw_lists(prev, curr, self.last_alpha),
            (None, Some(curr)) => curr.clone(),
            _ => self.build_gameplay_draw_list(),
        };

        let mut frame_list = base_list;
        let mut ui_screen_id = None;
        let mut ui_center_occlusion_pct = 0.0;
        let mut ui_draw_cmds = 0usize;

        if let Some(screen) = self.ui_screen.clone() {
            let data = self.build_ui_data_context();
            let layout = solve_layout(
                &screen,
                self.config.width,
                self.config.height,
                LayoutOptions {
                    locale: self.ui_locales.primary(),
                    fallback_locale: self.ui_locales.fallback(),
                    data: Some(&data),
                    focused_widget: self.ui_focus.focused_id.as_deref(),
                    focused_slot: self.ui_focus.focused_slot,
                },
            );
            let validation = validate_ui_screen(
                &screen,
                self.ui_locales.primary(),
                self.ui_locales.fallback(),
                UiValidationConfig {
                    viewport_w: self.config.width,
                    viewport_h: self.config.height,
                    center_zone_pct: 50,
                    max_center_occlusion_pct: 15.0,
                },
            );
            let start_seq = frame_list
                .commands
                .last()
                .map_or(0, |cmd| cmd.seq.saturating_add(1));
            let ui_cmds = layout.to_perception_draw_cmds(start_seq);
            ui_draw_cmds = ui_cmds.len();
            // For crisp HUD overlay parity, append directly after gameplay commands.
            // Map pixel coordinates into DrawList viewport space so CPU & GPU render identically.
            let sx = if self.config.width > 0 {
                frame_list.viewport.w / (self.config.width as f32)
            } else {
                1.0
            };
            let sy = if self.config.height > 0 {
                frame_list.viewport.h / (self.config.height as f32)
            } else {
                1.0
            };
            for mut cmd in ui_cmds {
                scale_ui_cmd_to_world(&mut cmd, &frame_list.viewport, sx, sy);
                frame_list.commands.push(cmd);
            }

            ui_screen_id = Some(screen.screen.id);
            ui_center_occlusion_pct = validation.center_occlusion_pct;
        }

        let output = self.renderer.render(
            &frame_list,
            &self.particles,
            &self.presentation,
            &self.config.postfx,
            RenderPresentationParams {
                color_grading: self.color_grading,
                transition: self.screen_transition,
                tilemap_batcher: self.tilemap_batcher.as_ref(),
            },
        )?;
        self.rendered_frames = self.rendered_frames.saturating_add(1);
        let backend_label = self.renderer.backend_label();
        let planner_stats = self.audio_planner.stats();
        let dropped = planner_stats
            .dropped_unknown
            .saturating_add(planner_stats.dropped_debounced)
            .saturating_add(planner_stats.dropped_voice_cap)
            .saturating_add(planner_stats.dropped_global_cap)
            .saturating_add(planner_stats.dropped_out_of_range)
            .saturating_add(planner_stats.dropped_muted);

        let telemetry = PlayerTelemetry {
            tick: self.sim.tick().as_u64(),
            sim_hash: self.last_sim_hash.to_hex(),
            rendered_frames: self.rendered_frames,
            interpolation_alpha: canonicalize_f32(self.last_alpha),
            active_backend: backend_label.clone(),
            primitives: output.stats.primitives,
            draw_calls: output.stats.draw_calls,
            active_particles: self.particles.alive_count(),
            shake_amplitude: self.presentation.shake_amplitude(),
            audio_sfx_played: planner_stats.played,
            audio_cues_dropped: dropped,
            ui_screen_id,
            ui_focused_widget: self.ui_focus.focused_id.clone(),
            ui_center_occlusion_pct,
            ui_draw_cmds,
        };

        Ok(RenderedPlayerFrame {
            width: output.width,
            height: output.height,
            rgba: output.rgba,
            png_bytes: output.png_bytes,
            backend_label,
            sim_hash: self.last_sim_hash,
            telemetry,
        })
    }

    pub(super) fn build_gameplay_draw_list(&self) -> DrawList {
        let level = self.sim.project().levels.get(&self.config.level_id);
        // Zero Director Console debug chrome: only TILES + SPRITES.
        let gameplay_mask = LayerMask::TILES.union(LayerMask::SPRITES);
        build_draw_list(self.sim.world(), level, &[], gameplay_mask, None)
    }

    pub(super) fn ensure_ui_focus(&mut self) {
        if let Some(screen) = self.ui_screen.as_ref() {
            let data = self.build_ui_data_context();
            let layout = solve_layout(
                screen,
                self.config.width,
                self.config.height,
                LayoutOptions {
                    locale: self.ui_locales.primary(),
                    fallback_locale: self.ui_locales.fallback(),
                    data: Some(&data),
                    focused_widget: self.ui_focus.focused_id.as_deref(),
                    focused_slot: self.ui_focus.focused_slot,
                },
            );
            self.ui_focus.ensure_valid(screen, &layout);
        }
    }
}

fn scale_ui_cmd_to_world(cmd: &mut DrawCmd, viewport: &RectF32, sx: f32, sy: f32) {
    match &mut cmd.shape {
        DrawShape::FillRect { rect, .. } | DrawShape::StrokeRect { rect, .. } => {
            rect.x = viewport.x + rect.x * sx;
            rect.y = viewport.y + rect.y * sy;
            rect.w *= sx;
            rect.h *= sy;
        }
        DrawShape::Label { x, y, .. } => {
            *x = viewport.x + *x * sx;
            *y = viewport.y + *y * sy;
        }
        DrawShape::FillCircle { cx, cy, radius, .. }
        | DrawShape::StrokeCircle { cx, cy, radius, .. } => {
            *cx = viewport.x + *cx * sx;
            *cy = viewport.y + *cy * sy;
            *radius *= sx.min(sy);
        }
        DrawShape::Line { x0, y0, x1, y1, .. } | DrawShape::Arrow { x0, y0, x1, y1, .. } => {
            *x0 = viewport.x + *x0 * sx;
            *y0 = viewport.y + *y0 * sy;
            *x1 = viewport.x + *x1 * sx;
            *y1 = viewport.y + *y1 * sy;
        }
    }
}
