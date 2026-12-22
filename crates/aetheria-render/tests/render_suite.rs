use aetheria_ecs::EntityId;
use aetheria_math::Tick;
use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, RectF32, Rgba8};
use aetheria_render::{
    Camera2D, CueEvent, GpuBackendKind, GpuCameraUniform, GpuPrimitiveInstance, PostFxConfig,
    PresentationState, ProjectionMode, RenderBackend, RenderError, RenderGraphBuilder, RenderScene,
    RenderTargetConfig, SoftwareDrawListBackend, SoftwareRasterizerHint, SpriteAtlas,
    TextureFormatHint, TonemapOperator, WgpuConfig, build_canonical_render_graph, crate_name,
    interpolate_draw_lists,
};
use aetheria_sim::PresentationCue;

fn sample_draw_list(player_x: f32, extra_entity: Option<EntityId>) -> DrawList {
    let player = EntityId { index: 1, r#gen: 1 };
    let mut commands = vec![
        // Floor tile.
        DrawCmd {
            layer: DrawLayer::Tiles,
            z_order: 0,
            entity_id: None,
            seq: 0,
            shape: DrawShape::FillRect {
                rect: RectF32::new(0.0, 0.0, 128.0, 96.0),
                color: Rgba8::FLOOR,
            },
        },
        // Solid wall pillar casting shadows.
        DrawCmd {
            layer: DrawLayer::Tiles,
            z_order: 1,
            entity_id: None,
            seq: 1,
            shape: DrawShape::FillRect {
                rect: RectF32::new(56.0, 20.0, 16.0, 48.0),
                color: Rgba8::WALL,
            },
        },
        // Player sprite emitting warm torch light.
        DrawCmd {
            layer: DrawLayer::Sprites,
            z_order: 1,
            entity_id: Some(player),
            seq: 2,
            shape: DrawShape::FillCircle {
                cx: player_x,
                cy: 44.0,
                radius: 6.0,
                color: Rgba8::PLAYER,
            },
        },
        // Bright projectile emitting bloom + glow light.
        DrawCmd {
            layer: DrawLayer::Sprites,
            z_order: 2,
            entity_id: None,
            seq: 3,
            shape: DrawShape::FillCircle {
                cx: player_x + 14.0,
                cy: 44.0,
                radius: 3.0,
                color: Rgba8::PROJECTILE,
            },
        },
        // Post-tonemap crisp hurtbox + velocity + label.
        DrawCmd {
            layer: DrawLayer::Hurtboxes,
            z_order: 0,
            entity_id: Some(player),
            seq: 4,
            shape: DrawShape::StrokeCircle {
                cx: player_x,
                cy: 44.0,
                radius: 7.0,
                color: Rgba8::HURTBOX,
                width: 1.0,
            },
        },
        DrawCmd {
            layer: DrawLayer::Velocities,
            z_order: 0,
            entity_id: Some(player),
            seq: 5,
            shape: DrawShape::Arrow {
                x0: player_x,
                y0: 44.0,
                x1: player_x + 18.0,
                y1: 36.0,
                color: Rgba8::VELOCITY,
                width: 1.0,
            },
        },
        DrawCmd {
            layer: DrawLayer::Ids,
            z_order: 0,
            entity_id: Some(player),
            seq: 6,
            shape: DrawShape::Label {
                x: player_x - 4.0,
                y: 28.0,
                text: "e1".to_string(),
                color: Rgba8::WHITE,
                bg: Some(Rgba8::BLACK),
            },
        },
    ];
    if let Some(eid) = extra_entity {
        commands.push(DrawCmd {
            layer: DrawLayer::Sprites,
            z_order: 2,
            entity_id: Some(eid),
            seq: 7,
            shape: DrawShape::FillRect {
                rect: RectF32::new(88.0, 40.0, 10.0, 10.0),
                color: Rgba8::ENEMY,
            },
        });
    }
    commands.sort_by_key(DrawCmd::sort_key);
    DrawList {
        viewport: RectF32::new(0.0, 0.0, 128.0, 96.0),
        background: Rgba8::BG_SLATE,
        commands,
        legend: Vec::new(),
    }
}

#[test]
fn wiring_and_wgpu_config_presets() {
    assert_eq!(crate_name(), "aetheria-render");
    let linux = WgpuConfig::ci_headless_linux(640, 480);
    assert_eq!(linux.preferred_backend, GpuBackendKind::Vulkan);
    assert_eq!(linux.software_hint, SoftwareRasterizerHint::Lavapipe);
    assert!(linux.offscreen_readback);

    let win = WgpuConfig::ci_headless_windows(640, 480);
    assert_eq!(win.preferred_backend, GpuBackendKind::Dx12);
    assert_eq!(win.software_hint, SoftwareRasterizerHint::Warp);

    let web = WgpuConfig::web_default(800, 600);
    assert_eq!(web.preferred_backend, GpuBackendKind::WebGpu);
    assert_eq!(web.fallback_backends, vec![GpuBackendKind::WebGl2]);
}

#[test]
fn camera_2d_y_down_ndc_and_struct_alignments() {
    let cam = Camera2D::from_viewport(RectF32::new(0.0, 0.0, 320.0, 240.0));
    assert_eq!(cam.projection, ProjectionMode::Ortho2D);
    assert_eq!(cam.world_to_ndc(0.0, 0.0), (-1.0, 1.0));
    assert_eq!(cam.world_to_ndc(320.0, 240.0), (1.0, -1.0));
    assert_eq!(cam.world_to_ndc(160.0, 120.0), (0.0, 0.0));

    let (wx, wy) = cam.screen_to_world(160.0, 120.0, 320.0, 240.0);
    assert_eq!((wx, wy), (160.0, 120.0));

    assert_eq!(size_of::<GpuCameraUniform>() % 16, 0);
    assert_eq!(
        size_of::<GpuPrimitiveInstance>(),
        GpuPrimitiveInstance::BYTE_SIZE
    );
    assert_eq!(size_of::<GpuPrimitiveInstance>() % 16, 0);
}

#[test]
fn render_graph_topo_sort_cycle_detection_dead_culling_and_aliasing() {
    let full = build_canonical_render_graph(320, 240, &PostFxConfig::cinematic_dungeon()).unwrap();
    assert_eq!(
        full.pass_names(),
        vec![
            "scene_hdr_pass",
            "lighting_2d_pass",
            "bloom_downsample_pass",
            "bloom_upsample_pass",
            "post_tonemap_pass",
            "overlay_debug_pass",
        ]
    );
    assert!(full.culled_passes.is_empty());
    assert!(full.physical_texture_count() > 0);

    let debug = build_canonical_render_graph(320, 240, &PostFxConfig::crisp_debug()).unwrap();
    assert_eq!(
        debug.pass_names(),
        vec!["scene_hdr_pass", "post_tonemap_pass", "overlay_debug_pass"]
    );
    assert_eq!(PostFxConfig::crisp_debug().tonemap, TonemapOperator::Linear);

    // Dead-pass culling removes unreferenced pass.
    let mut g = RenderGraphBuilder::new();
    let a = g.create_texture("A", 64, 64, TextureFormatHint::Rgba16Float);
    let dead = g.create_texture("Dead", 64, 64, TextureFormatHint::Rgba16Float);
    let b = g.create_texture("B", 64, 64, TextureFormatHint::Rgba8Unorm);
    g.add_pass("prod", vec![], vec![a], false);
    g.add_pass("unused", vec![a], vec![dead], false);
    g.add_pass("final", vec![a], vec![b], false);
    g.set_output(b);
    let compiled = g.compile().unwrap();
    assert_eq!(compiled.culled_passes, vec!["unused"]);
    assert_eq!(compiled.pass_names(), vec!["prod", "final"]);

    // Cycle detection rejects cyclic dependency.
    let mut cyc = RenderGraphBuilder::new();
    let x = cyc.create_texture("X", 64, 64, TextureFormatHint::Rgba16Float);
    let y = cyc.create_texture("Y", 64, 64, TextureFormatHint::Rgba16Float);
    cyc.add_pass("p1", vec![y], vec![x], false);
    cyc.add_pass("p2", vec![x], vec![y], false);
    assert!(matches!(cyc.compile(), Err(RenderError::GraphCycle(_))));
}

#[test]
fn scene_extraction_and_font_atlas_cover_all_ascii_glyphs() {
    let atlas = SpriteAtlas::build_font_atlas();
    assert_eq!(atlas.regions.len(), 95); // 0x20..=0x7E
    assert!(atlas.regions.contains_key("A"));
    assert!(atlas.regions.contains_key("e"));
    assert!(atlas.regions.contains_key("1"));

    let dl = sample_draw_list(32.0, None);
    let scene = RenderScene::from_draw_list(&dl, None, true);
    assert!(!scene.scene_instances.is_empty());
    assert!(!scene.overlay_instances.is_empty());
    assert_eq!(scene.occluders.len(), 1);
    assert!(scene.lights.len() >= 2); // player torch + projectile glow
}

#[test]
fn interpolate_draw_lists_endpoints_midpoint_and_clamping() {
    let prev = sample_draw_list(20.0, None);
    let spawned = EntityId { index: 9, r#gen: 1 };
    let curr = sample_draw_list(40.0, Some(spawned));

    let extract_player_x = |dl: &DrawList| -> f32 {
        dl.commands
            .iter()
            .find_map(|c| match &c.shape {
                DrawShape::FillCircle { cx, color, .. } if *color == Rgba8::PLAYER => Some(*cx),
                _ => None,
            })
            .unwrap()
    };

    assert_eq!(
        extract_player_x(&interpolate_draw_lists(&prev, &curr, 0.0)),
        20.0
    );
    assert_eq!(
        extract_player_x(&interpolate_draw_lists(&prev, &curr, 0.5)),
        30.0
    );
    assert_eq!(
        extract_player_x(&interpolate_draw_lists(&prev, &curr, 1.0)),
        40.0
    );
    assert_eq!(
        extract_player_x(&interpolate_draw_lists(&prev, &curr, -3.0)),
        20.0
    );
    assert_eq!(
        extract_player_x(&interpolate_draw_lists(&prev, &curr, 5.0)),
        40.0
    );
    assert_eq!(
        extract_player_x(&interpolate_draw_lists(&prev, &curr, f32::NAN)),
        40.0
    );

    let mid = interpolate_draw_lists(&prev, &curr, 0.5);
    assert!(mid.commands.iter().any(|c| c.entity_id == Some(spawned)));
}

#[test]
fn presentation_state_consumes_cues_and_decays_without_sim_mutation() {
    let mut state = PresentationState::new()
        .with_shake_decay(0.5)
        .with_camera_smoothing(0.5);

    let cues = vec![
        PresentationCue::new(Tick::new(10), "sfx_pulse_fire", None, 12.0, 24.0, 0.8),
        PresentationCue::new(Tick::new(10), "camera_shake", None, 0.0, 0.0, 6.0),
        PresentationCue::new(Tick::new(10), "spark_hit", None, 32.0, 48.0, 2.0),
    ];

    let mapped = state.ingest_cues(&cues);
    assert_eq!(mapped.len(), 3);
    assert!(matches!(mapped[0], CueEvent::AudioSfx { .. }));
    assert!(matches!(mapped[1], CueEvent::ScreenShake { .. }));
    assert!(matches!(mapped[2], CueEvent::ParticleBurst { .. }));

    assert_eq!(state.shake_amplitude(), 6.0);
    assert_eq!(state.particle_count(), 1);
    assert_eq!(state.drain_sfx().len(), 1);
    assert!(state.drain_sfx().is_empty());

    state.advance_frame(100.0, 80.0);
    assert_eq!(state.shake_amplitude(), 3.0);
    assert_eq!(state.camera_pos(), (50.0, 40.0));

    for _ in 0..20 {
        state.advance_frame(100.0, 80.0);
    }
    assert_eq!(state.shake_amplitude(), 0.0);
    assert_eq!(state.particle_count(), 0);
}

#[test]
fn software_backend_renders_deterministically_and_tracks_stats() {
    let list = sample_draw_list(32.0, None);
    let cfg = RenderTargetConfig {
        width: 128,
        height: 96,
        vsync: false,
        software_fallback: true,
    };

    let mut backend_a = SoftwareDrawListBackend::new(cfg);
    let mut backend_b = SoftwareDrawListBackend::new(cfg);

    let out_a = backend_a.render_draw_list(&list).unwrap();
    let out_b = backend_b.render_draw_list(&list).unwrap();

    assert_eq!(out_a.rgba, out_b.rgba);
    assert_eq!(out_a.png_bytes, out_b.png_bytes);
    assert!(out_a.png_bytes.as_deref().unwrap().starts_with(b"\x89PNG"));
    assert_eq!(out_a.stats.primitives, list.commands.len() as u64);
    assert_eq!(out_a.stats.frame_index, 0);

    let out_a2 = backend_a.render_draw_list(&list).unwrap();
    assert_eq!(out_a2.stats.frame_index, 1);

    let mut bad = SoftwareDrawListBackend::new(RenderTargetConfig {
        width: 0,
        height: 96,
        ..cfg
    });
    assert!(matches!(
        bad.render_draw_list(&list),
        Err(RenderError::InvalidDimensions {
            width: 0,
            height: 96
        })
    ));
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn wgpu_backend_executes_6_pass_dag_deterministically_and_resizes() {
    use aetheria_render::{Tier2Backend, WgpuRenderBackend};

    let cfg = RenderTargetConfig {
        width: 320,
        height: 240,
        vsync: false,
        software_fallback: true,
    };
    let list = sample_draw_list(32.0, Some(EntityId { index: 5, r#gen: 1 }));

    let mut gpu = match WgpuRenderBackend::new_headless(cfg) {
        Ok(g) => g,
        Err(err) => {
            eprintln!("skipping real GPU test (no adapter): {err}");
            return;
        }
    };
    eprintln!(
        "wgpu adapter: {} ({}, {})",
        gpu.adapter_info().name,
        gpu.adapter_info().backend,
        gpu.adapter_info().device_type
    );

    // 1. Crisp debug preset (3 active passes, Linear tonemap).
    gpu.set_postfx(PostFxConfig::crisp_debug());
    assert_eq!(
        gpu.graph_pass_names(),
        vec!["scene_hdr_pass", "post_tonemap_pass", "overlay_debug_pass"]
    );
    let out_debug = gpu.render_draw_list(&list).unwrap();
    assert!(
        out_debug
            .png_bytes
            .as_deref()
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    assert_eq!(out_debug.rgba.len(), 320 * 240 * 4);

    // 2. Cinematic dungeon preset (6 active passes, 2D soft shadows + bloom + AgX).
    gpu.set_postfx(PostFxConfig::cinematic_dungeon());
    assert_eq!(gpu.graph_pass_names().len(), 6);
    // Deterministic 2-frame comparison with zero grain drift (compare fresh backends).
    let mut det_fx = PostFxConfig::cinematic_dungeon();
    det_fx.film_grain = 0.0;
    gpu.set_postfx(det_fx);
    let out_c1 = gpu.render_draw_list(&list).unwrap();
    let out_c2 = gpu.render_draw_list(&list).unwrap();
    assert_eq!(
        blake3::hash(&out_c1.rgba),
        blake3::hash(&out_c2.rgba),
        "GPU readback must be deterministic across identical frames"
    );
    // Verify lighting + bloom visibly differs from flat crisp_debug output.
    assert_ne!(out_debug.rgba, out_c1.rgba);

    // 3. Verify resize 320x240 -> 512x288.
    gpu.resize(512, 288).unwrap();
    let out_resized = gpu.render_draw_list(&list).unwrap();
    assert_eq!((out_resized.width, out_resized.height), (512, 288));
    assert_eq!(out_resized.rgba.len(), 512 * 288 * 4);

    // 4. Verify Tier2Backend::new_with_fallback wrapper.
    let mut tier2 = Tier2Backend::new_with_fallback(cfg, PostFxConfig::studio_default());
    let label = tier2.backend_label();
    assert!(label.starts_with("wgpu:") || label == "cpu_tiny_skia");
    let out_t2 = tier2.render_draw_list(&list).unwrap();
    assert!(out_t2.png_bytes.is_some());
}
