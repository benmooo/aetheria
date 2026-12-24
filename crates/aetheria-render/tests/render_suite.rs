use aetheria_ecs::EntityId;
use aetheria_math::Tick;
use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, RectF32, Rgba8};
use aetheria_render::{
    AnimCondition, AnimParam, AnimStateDef, AnimStateMachine, AnimTransition, BlendMode, Camera2D,
    CameraRailBounds, CameraRig, CueEvent, DEFAULT_MAX_CATCHUP_TICKS, EaseCurve, FrameClock,
    FrameEventHook, GpuBackendKind, GpuCameraUniform, GpuPrimitiveInstance, MaterialEffect,
    ParallaxLayer, ParallaxStack, ParticleRingBuffer, PostFxConfig, PresentationState,
    PrimitiveKind, ProjectionMode, RenderBackend, RenderError, RenderGraphBuilder, RenderScene,
    RenderTargetConfig, SoftwareDrawListBackend, SoftwareRasterizerHint, SpriteAtlas,
    TextureFormatHint, TonemapOperator, TrailEmitter, TrailStyle, Tween, WgpuConfig,
    build_canonical_render_graph, crate_name, eval_clip_uv_at_tick, eval_sprite_frame_uv,
    interpolate_draw_lists, load_atlas_from_manifest, load_png_atlas_verified,
    slice_sprite_sheet_atlas,
};
use aetheria_sim::PresentationCue;
use aetheria_spec::{
    AnimationClipDef, AssetEntry, AssetManifest, ProjectBudgets, SpriteDef, SpriteSheetSpec,
};
use std::collections::BTreeMap;
use std::io::Cursor;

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
            "particle_pass",
            "overlay_debug_pass",
        ]
    );
    assert!(full.culled_passes.is_empty());
    assert!(full.physical_texture_count() > 0);

    let mut no_particles = PostFxConfig::cinematic_dungeon();
    no_particles.enable_particles = false;
    let six_pass = build_canonical_render_graph(320, 240, &no_particles).unwrap();
    assert_eq!(six_pass.pass_names().len(), 6);
    assert!(!six_pass.pass_names().contains(&"particle_pass"));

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

    // 2. Cinematic dungeon preset (7 active passes, 2D soft shadows + bloom + AgX + particles).
    gpu.set_postfx(PostFxConfig::cinematic_dungeon());
    assert_eq!(gpu.graph_pass_names().len(), 7);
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

    // 2b. Zero regression: SDF-only scene with enable_normal_maps=true and no uploaded normal atlas
    // matches enable_normal_maps=false bit-for-bit.
    let mut no_norm_fx = det_fx;
    no_norm_fx.enable_normal_maps = false;
    gpu.set_postfx(no_norm_fx);
    let out_no_norm = gpu.render_draw_list(&list).unwrap();
    assert_eq!(
        blake3::hash(&out_c1.rgba),
        blake3::hash(&out_no_norm.rgba),
        "SDF-only scenes with neutral fallback must have zero regression"
    );

    // 2c. Normal-mapped TexturedQuad shading differs visibly between flat and tilted normals.
    gpu.set_postfx(det_fx);
    let albedo_atlas = SpriteAtlas {
        width: 2,
        height: 2,
        rgba: [220u8, 220, 220, 255].repeat(4),
        regions: BTreeMap::new(),
    };
    let flat_normal_atlas = SpriteAtlas {
        width: 2,
        height: 2,
        rgba: [128u8, 128, 255, 255].repeat(4),
        regions: BTreeMap::new(),
    };
    let tilted_normal_atlas = SpriteAtlas {
        width: 2,
        height: 2,
        rgba: [240u8, 40, 140, 255].repeat(4),
        regions: BTreeMap::new(),
    };
    let mut quad_scene = RenderScene::from_draw_list(&list, None, true);
    quad_scene.scene_instances.push(GpuPrimitiveInstance {
        center_half: [64.0, 48.0, 24.0, 24.0],
        geom: [64.0, 48.0, 0.0, 0.0],
        color: [1.0, 1.0, 1.0, 1.0],
        emissive: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        params: [0.0, 0.0, 0.0, 1.0],
        meta: [PrimitiveKind::TexturedQuad as u32, 0, 0, 0],
    });
    gpu.upload_sprite_atlas(&albedo_atlas);
    gpu.upload_normal_atlas(&flat_normal_atlas);
    let out_flat_n = gpu.render_scene(&quad_scene).unwrap();
    gpu.upload_normal_atlas(&tilted_normal_atlas);
    let out_tilted_n = gpu.render_scene(&quad_scene).unwrap();
    assert_ne!(
        out_flat_n.rgba, out_tilted_n.rgba,
        "tilted normal map must alter diffuse/specular lighting"
    );
    gpu.clear_normal_atlas();
    gpu.reset_sprite_atlas();

    // 2d. Particle pass renders visible particles when enabled, omitted when disabled.
    let mut ring = ParticleRingBuffer::new(32, 99);
    ring.emit_burst("spark_hit", 64.0, 48.0, 16, [1.0, 0.9, 0.2, 1.0]);
    let mut p_scene = RenderScene::from_draw_list(&list, None, true);
    p_scene.particle_instances = ring.to_instances(2);
    let out_with_particles = gpu.render_scene(&p_scene).unwrap();
    let mut no_p_fx = det_fx;
    no_p_fx.enable_particles = false;
    gpu.set_postfx(no_p_fx);
    let out_without_particles = gpu.render_scene(&p_scene).unwrap();
    assert_ne!(
        out_with_particles.rgba, out_without_particles.rgba,
        "particle_pass must visibly composite particles when enabled"
    );

    // 2e. MSDF glyph median-of-3 reconstruction compiles and renders cleanly.
    gpu.set_postfx(det_fx);
    let msdf_atlas = SpriteAtlas {
        width: 4,
        height: 4,
        rgba: [230u8, 230, 230, 255].repeat(16),
        regions: BTreeMap::new(),
    };
    gpu.upload_msdf_atlas(&msdf_atlas);
    let mut msdf_scene = RenderScene::from_draw_list(&list, None, true);
    msdf_scene
        .overlay_instances
        .push(GpuPrimitiveInstance::msdf_glyph(
            [64.0, 48.0],
            [10.0, 10.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0, 0.2, 0.8, 1.0],
            4.0,
            7,
        ));
    let out_msdf = gpu.render_scene(&msdf_scene).unwrap();
    assert_ne!(out_c1.rgba, out_msdf.rgba, "MSDF glyph must render visibly");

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

fn encode_test_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(Cursor::new(&mut out), width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(rgba).unwrap();
    }
    out
}

#[test]
fn png_atlas_loader_verifies_blake3_and_budgets_and_evals_sprite_uvs() {
    let pixels = [255u8, 0, 128, 255].repeat(32 * 16);
    let png_bytes = encode_test_png(32, 16, &pixels);
    let digest = blake3::hash(&png_bytes).to_hex().to_string();

    let entry = AssetEntry {
        id: "hero_sheet".to_string(),
        path: "assets/hero.png".to_string(),
        kind: "spritesheet".to_string(),
        blake3: digest,
        width_px: 32,
        height_px: 16,
        frame_count: 8,
        bytes: png_bytes.len() as u64,
    };
    let manifest = AssetManifest {
        palette: None,
        asset: vec![entry.clone()],
    };
    let budgets = ProjectBudgets {
        max_texture_px: 64,
        max_asset_memory_bytes: 16_384,
        ..ProjectBudgets::default()
    };

    // Valid load succeeds.
    let mut atlas =
        load_atlas_from_manifest(&manifest, "hero_sheet", &png_bytes, &budgets).unwrap();
    assert_eq!((atlas.width, atlas.height), (32, 16));
    assert_eq!(atlas.rgba, pixels);

    // Wrong BLAKE3 fails with AssetIntegrity.
    let mut bad_hash = entry.clone();
    bad_hash.blake3 = "0".repeat(64);
    assert!(matches!(
        load_png_atlas_verified(&bad_hash, &png_bytes, &budgets),
        Err(RenderError::AssetIntegrity(_))
    ));

    // Wrong byte size fails with AssetIntegrity.
    let mut bad_len = entry.clone();
    bad_len.bytes += 1;
    assert!(matches!(
        load_png_atlas_verified(&bad_len, &png_bytes, &budgets),
        Err(RenderError::AssetIntegrity(_))
    ));

    // Exceeding max_texture_px fails with AssetBudgetExceeded.
    let tiny_dim = ProjectBudgets {
        max_texture_px: 16,
        ..budgets.clone()
    };
    assert!(matches!(
        load_png_atlas_verified(&entry, &png_bytes, &tiny_dim),
        Err(RenderError::AssetBudgetExceeded(_))
    ));

    // Exceeding max_asset_memory_bytes fails with AssetBudgetExceeded.
    let tiny_mem = ProjectBudgets {
        max_asset_memory_bytes: 1024,
        ..budgets
    };
    assert!(matches!(
        load_png_atlas_verified(&entry, &png_bytes, &tiny_mem),
        Err(RenderError::AssetBudgetExceeded(_))
    ));

    // Sprite sheet slicing and deterministic tick -> UV evaluation.
    let mut clips = BTreeMap::new();
    clips.insert(
        "walk".to_string(),
        AnimationClipDef {
            frames: vec![0, 1, 2, 5],
            fps: 10.0,
            looping: true,
        },
    );
    clips.insert(
        "die".to_string(),
        AnimationClipDef {
            frames: vec![6, 7],
            fps: 10.0,
            looping: false,
        },
    );
    let spec = SpriteSheetSpec {
        sprite: SpriteDef {
            id: "hero".to_string(),
            texture: "hero_sheet".to_string(),
            normal_map: None,
            emissive_map: None,
            cell_w: 8,
            cell_h: 8,
            pivot_x: 4.0,
            pivot_y: 8.0,
        },
        clips,
    };

    let cell_count = slice_sprite_sheet_atlas(&mut atlas, &spec).unwrap();
    assert_eq!(cell_count, 8);
    assert!(atlas.regions.contains_key("hero:5"));

    let f5 = eval_sprite_frame_uv(32, 16, &spec.sprite, 5).unwrap();
    assert_eq!((f5.col, f5.row), (1, 1));
    assert_eq!(f5.uv_rect, [0.25, 0.5, 0.5, 1.0]);

    // At 60 Hz, 10 fps = 6 ticks per frame.
    let w0 = eval_clip_uv_at_tick(&spec, "walk", 32, 16, 100, 100, 60).unwrap();
    assert_eq!(w0.frame_index, 0);
    let w3 = eval_clip_uv_at_tick(&spec, "walk", 32, 16, 100, 118, 60).unwrap();
    assert_eq!(w3.frame_index, 5);
    assert_eq!(w3.uv_rect, [0.25, 0.5, 0.5, 1.0]);
    let w_wrap = eval_clip_uv_at_tick(&spec, "walk", 32, 16, 100, 124, 60).unwrap();
    assert_eq!(w_wrap.frame_index, 0);

    // Non-looping clip clamps on final frame.
    let d_end = eval_clip_uv_at_tick(&spec, "die", 32, 16, 100, 500, 60).unwrap();
    assert_eq!(d_end.frame_index, 7);
    assert_eq!(d_end.uv_rect, [0.75, 0.5, 1.0, 1.0]);
}

#[test]
fn msdf_glyph_primitive_preserves_glyph_mask_and_alignment() {
    assert_eq!(PrimitiveKind::GlyphMask as u32, 6);
    assert_eq!(PrimitiveKind::MsdfGlyph as u32, 7);
    let inst = GpuPrimitiveInstance::msdf_glyph(
        [10.0, 20.0],
        [4.0, 6.0],
        [0.0, 0.0, 0.5, 0.5],
        [1.0, 1.0, 1.0, 1.0],
        4.0,
        3,
    );
    assert_eq!(inst.meta[0], PrimitiveKind::MsdfGlyph as u32);
    assert_eq!(inst.params[3], 4.0);
    assert_eq!(size_of::<GpuPrimitiveInstance>(), 112);
}

#[test]
fn particle_ring_buffer_is_bounded_deterministic_and_decoupled() {
    let mut a = ParticleRingBuffer::new(16, 42);
    let mut b = ParticleRingBuffer::new(16, 42);
    let cues = vec![
        PresentationCue::new(Tick::new(1), "sfx_boom", None, 10.0, 10.0, 1.0),
        PresentationCue::new(Tick::new(1), "camera_shake", None, 0.0, 0.0, 4.0),
        PresentationCue::new(Tick::new(1), "spark_hit", None, 20.0, 30.0, 2.0),
    ];
    a.ingest_presentation_cues(&cues);
    b.ingest_presentation_cues(&cues);
    assert_eq!(a.alive_count(), 8); // only spark_hit spawns (2.0 * 4 = 8)
    assert_eq!(a.to_instances(1), b.to_instances(1));

    // Overwrite ring buffer capacity deterministically.
    a.emit_burst("explosion", 5.0, 5.0, 50, [1.0, 0.5, 0.2, 1.0]);
    assert_eq!(a.alive_count(), 16);
    assert_eq!(a.capacity(), 16);

    a.advance(0.1);
    assert!(a.alive_count() <= 16);
    for _ in 0..10 {
        a.advance(0.15);
    }
    assert_eq!(a.alive_count(), 0);
}

#[test]
fn frame_clock_fixed_timestep_accumulator_and_catchup_cap() {
    let mut clock = FrameClock::new(60);
    assert_eq!(clock.max_catchup_ticks, DEFAULT_MAX_CATCHUP_TICKS);
    assert_eq!(clock.max_catchup_ticks, 4);

    // Zero delta -> 0 ticks, 0.0 alpha.
    assert_eq!(clock.advance(0), (0, 0.0));

    // Half tick -> 0 ticks, ~0.5 alpha.
    let half = clock.tick_dt_ns / 2;
    let (t, a) = clock.advance(half);
    assert_eq!(t, 0);
    assert!((a - 0.5).abs() < 0.01);

    // Another half tick -> 1 tick stepped, residual near 0.
    let (t2, a2) = clock.advance(clock.tick_dt_ns - half);
    assert_eq!(t2, 1);
    assert!(a2.abs() < 0.001);

    // Massive spike -> clamped to max_catchup_ticks (4), accumulator < 1 tick.
    let (t3, a3) = clock.advance(clock.tick_dt_ns * 20);
    assert_eq!(t3, 4);
    assert!((0.0..1.0).contains(&a3));
    assert!(clock.accumulator_ns < clock.tick_dt_ns);

    clock.reset();
    assert_eq!(clock.accumulator_ns, 0);
}

#[test]
fn material_effect_pack_unpack_round_trip_and_default_zero() {
    let def = MaterialEffect::default();
    assert!(def.is_default());
    assert_eq!(def.pack_meta(), (0, 0));

    let fx = MaterialEffect::default()
        .with_hit_flash(0.75)
        .with_pixel_outline(2)
        .with_dissolve(0.4)
        .with_water_ripple(0.6)
        .with_rim_light(0.85)
        .with_blend_mode(BlendMode::Additive);
    assert!(!fx.is_default());

    let (flags, params) = fx.pack_meta();
    let unpacked = MaterialEffect::unpack_meta(flags, params);
    assert!(unpacked.pixel_outline);
    assert_eq!(unpacked.outline_width_px, 2);
    assert_eq!(unpacked.blend_mode, BlendMode::Additive);
    assert!((unpacked.hit_flash - 0.75).abs() < 0.01);
    assert!((unpacked.dissolve - 0.4).abs() < 0.01);
    assert!((unpacked.water_ripple - 0.6).abs() < 0.01);
    assert!((unpacked.rim_light - 0.85).abs() < 0.01);

    // Instance helper preserves 112-byte size and round-trips Multiply blend mode.
    let mut inst = GpuPrimitiveInstance::default();
    let mul = MaterialEffect::default().with_blend_mode(BlendMode::Multiply);
    inst.apply_material_effect(&mul);
    assert_eq!(inst.blend_mode(), BlendMode::Multiply);
    assert_eq!(inst.material_effect().blend_mode, BlendMode::Multiply);
    assert_eq!(size_of::<GpuPrimitiveInstance>(), 112);

    // Non-finite inputs clamp deterministically to zero.
    let bad = MaterialEffect::default()
        .with_hit_flash(f32::NAN)
        .with_dissolve(f32::NEG_INFINITY)
        .with_water_ripple(f32::INFINITY)
        .with_rim_light(-1.0);
    assert!(bad.is_default());

    // RenderScene helper applies effect in place and rejects out-of-bounds indices.
    let dl = sample_draw_list(32.0, None);
    let mut scene = RenderScene::from_draw_list(&dl, None, true);
    assert!(scene.apply_material_effect(0, &fx));
    assert_eq!(scene.scene_instances[0].blend_mode(), BlendMode::Additive);
    assert!(!scene.apply_material_effect(9999, &fx));
}

#[test]
fn parallax_stack_sorts_deterministically_and_wraps_seamlessly() {
    let cam_a = Camera2D::from_viewport(RectF32::new(0.0, 0.0, 320.0, 240.0));
    let mut cam_b = cam_a;
    cam_b.center_x += 120.0;

    let sky = ParallaxLayer::new("sky", [0.1, 0.0], [128.0, 128.0])
        .with_wrap(true, true)
        .with_z_depth(-10.0)
        .with_tint([0.6, 0.7, 1.0, 1.0]);
    let fog = ParallaxLayer::new("fog", [0.5, 0.2], [128.0, 128.0])
        .with_wrap(true, false)
        .with_z_depth(-2.0)
        .with_tint([0.9, 0.9, 1.0, 0.4]);
    let fore = ParallaxLayer::new("canopy", [1.2, 1.0], [200.0, 120.0])
        .with_z_depth(5.0)
        .with_tint([0.2, 0.3, 0.2, 0.8]);

    let mut stack = ParallaxStack::new();
    // Insert out of order to verify deterministic z_depth sorting.
    stack.push(fore);
    stack.push(sky.clone());
    stack.push(fog);

    let names: Vec<&str> = stack
        .sorted_layers()
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(names, vec!["sky", "fog", "canopy"]);

    let insts_a = stack.emit_instances(&cam_a);
    let insts_b = stack.emit_instances(&cam_b);
    assert!(!insts_a.is_empty());
    assert_eq!(insts_a.len(), stack.emit_instances(&cam_a).len());
    assert_ne!(insts_a, insts_b);

    // Wrapped origin stays strictly inside [min_x - tile_w, min_x].
    let (ox, oy) = sky.sample_origin(&cam_b);
    let (min_x, min_y, _, _) = cam_b.visible_bounds();
    assert!(ox <= min_x && ox > min_x - 128.0);
    assert!(oy <= min_y && oy > min_y - 128.0);
}

#[test]
fn camera_rig_spring_deadzone_look_ahead_rails_and_trauma_shake() {
    let base_cam = Camera2D::from_viewport(RectF32::new(0.0, 0.0, 160.0, 120.0));
    let rails = CameraRailBounds::new(0.0, 0.0, 640.0, 360.0);

    let mut rig = CameraRig::new(base_cam)
        .with_spring(120.0, 1.0)
        .with_deadzone(16.0, 12.0)
        .with_look_ahead(0.25, 40.0, 20.0)
        .with_rail_bounds(rails)
        .with_shake_config(10.0, 2.0);
    rig.snap_to(200.0, 150.0);
    let start_x = rig.camera.center_x;

    // Small target move inside deadzone leaves camera stationary.
    for _ in 0..10 {
        rig.step(208.0, 155.0, 0.0, 0.0, 1.0 / 60.0);
    }
    assert!((rig.camera.center_x - start_x).abs() < 1e-3);

    // Moving far right pulls camera smoothly with look-ahead, clamped inside rails.
    for _ in 0..60 {
        rig.step(1000.0, -200.0, 400.0, -200.0, 1.0 / 60.0);
    }
    let (min_x, min_y, max_x, max_y) = rig.camera.visible_bounds();
    assert!(min_x >= -1e-3 && max_x <= 640.0 + 1e-3);
    assert!(min_y >= -1e-3 && max_y <= 360.0 + 1e-3);

    // Trauma-squared shake produces non-zero offset and decays cleanly to exact zero.
    rig.add_trauma(0.5);
    assert!((rig.shake_intensity() - 0.25).abs() < 1e-4);
    let shook = rig.step(300.0, 150.0, 0.0, 0.0, 1.0 / 60.0);
    assert!(shook.shake_offset_x.abs() > 0.0 || shook.shake_offset_y.abs() > 0.0);
    for _ in 0..40 {
        rig.step(300.0, 150.0, 0.0, 0.0, 1.0 / 60.0);
    }
    assert_eq!(rig.trauma, 0.0);
    assert_eq!(rig.camera.shake_offset_x, 0.0);
    assert_eq!(rig.camera.shake_offset_y, 0.0);

    // Determinism: two rigs fed identical inputs produce bit-identical cameras.
    let mut a = CameraRig::new(base_cam).with_spring(80.0, 0.65);
    let mut b = CameraRig::new(base_cam).with_spring(80.0, 0.65);
    a.add_trauma(0.8);
    b.add_trauma(0.8);
    for i in 0..30 {
        let tx = i as f32 * 4.0;
        assert_eq!(
            a.step(tx, 50.0, 240.0, 0.0, 1.0 / 60.0),
            b.step(tx, 50.0, 240.0, 0.0, 1.0 / 60.0)
        );
    }
}

#[test]
fn trail_emitter_ribbon_quads_and_afterimages_wrap_and_expire() {
    let fx = MaterialEffect::default().with_blend_mode(BlendMode::Additive);
    let mut ribbon = TrailEmitter::new(4, 0.4, 8.0)
        .with_min_sample_dist(2.0)
        .with_style(TrailStyle::Ribbon)
        .with_effect(fx);

    assert!(ribbon.push_sample(0.0, 0.0, [1.0, 0.4, 0.2, 1.0]));
    // Too close -> ignored.
    assert!(!ribbon.push_sample(0.5, 0.5, [1.0, 0.4, 0.2, 1.0]));
    assert!(ribbon.push_sample(10.0, 0.0, [1.0, 0.6, 0.2, 1.0]));
    assert!(ribbon.push_sample(20.0, 5.0, [1.0, 0.8, 0.3, 1.0]));
    assert!(ribbon.push_sample(30.0, 10.0, [1.0, 1.0, 0.5, 1.0]));
    // Overflow overwrites oldest point; capacity stays bounded at 4.
    assert!(ribbon.push_sample(40.0, 10.0, [1.0, 1.0, 1.0, 1.0]));
    assert_eq!(ribbon.len(), 4);
    assert_eq!(ribbon.ordered_points()[0].x, 10.0);

    let quads = ribbon.to_ribbon_quads();
    assert_eq!(quads.len(), 3);
    assert_eq!(quads[0].u0, 0.0);
    assert_eq!(quads[2].u1, 1.0);

    let insts = ribbon.to_instances(2);
    assert_eq!(insts.len(), 3);
    assert_eq!(insts[0].blend_mode(), BlendMode::Additive);

    // Aging expires all samples cleanly.
    ribbon.advance(0.25);
    assert_eq!(ribbon.len(), 4);
    ribbon.advance(0.20);
    assert_eq!(ribbon.len(), 0);

    // Afterimage style emits fading RoundedRect ghosts.
    let mut after = TrailEmitter::new(4, 0.5, 10.0).with_style(TrailStyle::Afterimage);
    after.push_sample(0.0, 0.0, [0.4, 0.8, 1.0, 0.9]);
    after.push_sample(12.0, 0.0, [0.4, 0.8, 1.0, 0.9]);
    let ghosts = after.to_instances(3);
    assert_eq!(ghosts.len(), 2);
    assert_eq!(ghosts[0].meta[0], PrimitiveKind::RoundedRect as u32);
}

#[test]
fn easing_curves_tweens_and_anim_state_machine_fire_hooks_and_transitions() {
    for curve in [
        EaseCurve::Linear,
        EaseCurve::EaseInOutCubic,
        EaseCurve::EaseOutBack,
        EaseCurve::EaseOutElastic,
    ] {
        assert!((curve.eval(0.0)).abs() < 1e-4);
        assert!((curve.eval(1.0) - 1.0).abs() < 1e-4);
        assert_eq!(curve.eval(f32::NAN), 0.0);
        assert_eq!(curve.eval(2.0), 1.0);
    }
    // EaseOutBack overshoots > 1.0 near t = 0.7.
    assert!(EaseCurve::EaseOutBack.eval(0.7) > 1.0);
    // EaseOutElastic oscillates > 1.0 early.
    assert!(EaseCurve::EaseOutElastic.eval(0.2) > 1.0);

    let mut tween = Tween::new(10.0, 50.0, 1.0, EaseCurve::EaseInOutCubic);
    assert_eq!(tween.advance(0.5), 30.0);
    assert!(!tween.is_finished());
    assert_eq!(tween.advance(0.5), 50.0);
    assert!(tween.is_finished());
    tween.reset();
    assert_eq!(tween.value(), 10.0);

    // State machine: idle -> run (float speed > 1.0), * -> attack (trigger), attack -> idle (finished).
    let mut sm = AnimStateMachine::new("idle");
    sm.add_state(AnimStateDef {
        name: "idle".to_string(),
        clip_id: "hero_idle".to_string(),
        frame_count: 2,
        fps: 4.0,
        looping: true,
        frame_events: vec![FrameEventHook {
            frame: 0,
            event_id: "idle_enter".to_string(),
        }],
    });
    sm.add_state(AnimStateDef {
        name: "run".to_string(),
        clip_id: "hero_run".to_string(),
        frame_count: 4,
        fps: 10.0,
        looping: true,
        frame_events: vec![
            FrameEventHook {
                frame: 1,
                event_id: "footstep_l".to_string(),
            },
            FrameEventHook {
                frame: 3,
                event_id: "footstep_r".to_string(),
            },
        ],
    });
    sm.add_state(AnimStateDef {
        name: "attack".to_string(),
        clip_id: "hero_slash".to_string(),
        frame_count: 3,
        fps: 10.0,
        looping: false,
        frame_events: vec![FrameEventHook {
            frame: 1,
            event_id: "slash_hit".to_string(),
        }],
    });
    sm.add_transition(AnimTransition {
        from: "idle".to_string(),
        to: "run".to_string(),
        condition: AnimCondition::FloatGreater {
            name: "speed".to_string(),
            threshold: 1.0,
        },
        priority: 1,
    });
    sm.add_transition(AnimTransition {
        from: "*".to_string(),
        to: "attack".to_string(),
        condition: AnimCondition::Trigger {
            name: "atk".to_string(),
        },
        priority: 10,
    });
    sm.add_transition(AnimTransition {
        from: "attack".to_string(),
        to: "idle".to_string(),
        condition: AnimCondition::StateFinished,
        priority: 5,
    });

    // Entry fires idle_enter on first step; speed param transitions to run.
    sm.set_float("speed", 5.0);
    let ev0 = sm.step(0.05);
    assert_eq!(ev0.len(), 1);
    assert_eq!(ev0[0].event_id, "idle_enter");
    assert_eq!(sm.current_state(), "run");

    // Advance through run clip to hit footstep hooks.
    let mut seen = Vec::new();
    for _ in 0..4 {
        for ev in sm.step(0.1) {
            seen.push(ev.event_id);
        }
    }
    assert!(seen.contains(&"footstep_l".to_string()));
    assert!(seen.contains(&"footstep_r".to_string()));

    // Higher-priority trigger overrides run -> attack and is consumed.
    sm.set_bool("grounded", true);
    let _ = AnimCondition::ParamEquals {
        name: "grounded".to_string(),
        value: AnimParam::Bool(true),
    };
    sm.fire_trigger("atk");
    let _ = sm.step(0.01);
    assert_eq!(sm.current_state(), "attack");
    let mut atk_events = Vec::new();
    for _ in 0..5 {
        for ev in sm.step(0.1) {
            atk_events.push(ev.event_id);
        }
    }
    assert!(atk_events.contains(&"slash_hit".to_string()));
    // Attack finished and returned to idle (or immediately to run since speed is still 5.0).
    assert_ne!(sm.current_state(), "attack");
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn wgpu_backend_renders_material_effects_and_blend_modes() {
    use aetheria_render::WgpuRenderBackend;

    let cfg = RenderTargetConfig {
        width: 160,
        height: 120,
        vsync: false,
        software_fallback: true,
    };
    let mut gpu = match WgpuRenderBackend::new_headless(cfg) {
        Ok(g) => g,
        Err(err) => {
            eprintln!("skipping real GPU material-effects test (no adapter): {err}");
            return;
        }
    };
    let mut fx_cfg = PostFxConfig::cinematic_dungeon();
    fx_cfg.film_grain = 0.0;
    gpu.set_postfx(fx_cfg);

    let list = sample_draw_list(48.0, None);
    let base_scene = RenderScene::from_draw_list(&list, None, true);
    let out_base = gpu.render_scene(&base_scene).unwrap();

    // Verify hit-flash, outline, dissolve, water ripple, rim light, and Additive/Multiply blend modes.
    for effect in [
        MaterialEffect::default().with_hit_flash(1.0),
        MaterialEffect::default().with_pixel_outline(2),
        MaterialEffect::default().with_dissolve(0.6),
        MaterialEffect::default().with_water_ripple(0.8),
        MaterialEffect::default().with_rim_light(1.0),
        MaterialEffect::default().with_blend_mode(BlendMode::Additive),
        MaterialEffect::default().with_blend_mode(BlendMode::Multiply),
    ] {
        let mut s = base_scene.clone();
        s.push_scene_instance_with_effect(
            GpuPrimitiveInstance {
                center_half: [64.0, 48.0, 20.0, 18.0],
                geom: [64.0, 48.0, 18.0, 0.0],
                color: [0.3, 0.65, 0.9, 0.9],
                emissive: [0.0; 4],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [0.0, 3.0, 0.0, 1.0],
                meta: [PrimitiveKind::RoundedRect as u32, 1, 0, 0],
            },
            &effect,
        );
        let out_fx = gpu.render_scene(&s).unwrap();
        assert_ne!(
            out_base.rgba, out_fx.rgba,
            "material effect {effect:?} must visibly affect rendered frame"
        );
    }
}
