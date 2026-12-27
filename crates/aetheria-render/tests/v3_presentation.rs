use aetheria_perception::DrawLayer;
use aetheria_render::{
    AnimationTrack, BatchSortReport, BlendMode, ColorGradingConfig, GpuPrimitiveInstance, Keyframe,
    MaterialEffect, PrimitiveKind, RenderScene, RenderSortKey, ScreenTransition,
    ScreenTransitionKind, SortableDrawItem, TileCell, TileChunk, TilemapBatcher, TimelinePlayer,
    TrackInterp, sort_and_batch_draws,
};

#[test]
fn sort_key_ordering_and_pack_u64_are_monotonic() {
    let keys = [
        RenderSortKey::new(-2048, -100_000, 0, 0, 0),
        RenderSortKey::new(-1, 0, 1, 2, 0),
        RenderSortKey::new(0, -500, 10, 10, 1),
        RenderSortKey::new(0, 100, 1, 1, 0),
        RenderSortKey::new(0, 100, 1, 1, 2),
        RenderSortKey::new(0, 100, 1, 2, 0),
        RenderSortKey::new(0, 100, 2, 0, 0),
        RenderSortKey::new(10, 200_000, 500, 700, 15),
        RenderSortKey::new(2047, 2_000_000, 8191, 8191, 15),
    ];

    for pair in keys.windows(2) {
        assert!(pair[0] < pair[1], "expected {:?} < {:?}", pair[0], pair[1]);
        assert!(
            pair[0].pack_u64() < pair[1].pack_u64(),
            "expected pack_u64 {:?} < {:?}",
            pair[0],
            pair[1]
        );
    }

    // Out-of-pack-range keys still order losslessly via Ord and pack monotonically.
    let hi_a = RenderSortKey::new(0, 0, 9000, 1, 0);
    let hi_b = RenderSortKey::new(0, 0, 10000, 1, 0);
    assert!(hi_a < hi_b);
    assert!(hi_a.pack_u64() <= hi_b.pack_u64());
}

#[test]
fn sort_and_batch_draws_preserves_stability_and_merges_contiguous_state() {
    let items = vec![
        // Layer 1 item placed first to verify layer sorting.
        SortableDrawItem::new(RenderSortKey::new(1, 0, 1, 1, 0), "fg"),
        // Layer 0, same state (1, 2, 0), different y values, with duplicate y to verify stability.
        SortableDrawItem::new(RenderSortKey::new(0, 300, 1, 2, 0), "y300_a"),
        SortableDrawItem::new(RenderSortKey::new(0, 100, 1, 2, 0), "y100_a"),
        SortableDrawItem::new(RenderSortKey::new(0, 100, 1, 2, 0), "y100_b"),
        // Interrupting texture in between y=100 and y=300 splits batch cleanly.
        SortableDrawItem::new(RenderSortKey::new(0, 200, 1, 9, 0), "y200_other_tex"),
        // Second identical y=200 other_tex merges with previous.
        SortableDrawItem::new(RenderSortKey::new(0, 200, 1, 9, 0), "y200_other_tex_2"),
        // Back to original state at y=300 -> new batch after state break.
        SortableDrawItem::new(RenderSortKey::new(0, 300, 1, 2, 0), "y300_b"),
    ];

    let (batches, report) = sort_and_batch_draws(items);
    assert_eq!(report.input_count, 7);
    assert_eq!(report.batch_count, 4);
    assert_eq!(report.state_switches_saved, 3);

    assert_eq!(batches[0].layer, 0);
    assert_eq!(batches[0].texture_id, 2);
    assert_eq!(batches[0].items, vec!["y100_a", "y100_b"]);

    assert_eq!(batches[1].layer, 0);
    assert_eq!(batches[1].texture_id, 9);
    assert_eq!(batches[1].items, vec!["y200_other_tex", "y200_other_tex_2"]);

    assert_eq!(batches[2].layer, 0);
    assert_eq!(batches[2].texture_id, 2);
    assert_eq!(batches[2].items, vec!["y300_a", "y300_b"]);

    assert_eq!(batches[3].layer, 1);
    assert_eq!(batches[3].items, vec!["fg"]);

    // Empty input edge case.
    let (empty, empty_report) = sort_and_batch_draws::<&str>(Vec::new());
    assert!(empty.is_empty());
    assert_eq!(empty_report.input_count, 0);
    assert_eq!(empty_report.batch_count, 0);
    assert_eq!(empty_report.state_switches_saved, 0);
}

#[test]
fn color_grading_sanitization_identity_and_parity_vectors() {
    let default_cfg = ColorGradingConfig::default();
    let sample = [0.25_f32, 0.5, 0.75];
    assert_eq!(default_cfg.apply_rgb(sample), sample);

    // Non-finite and out-of-range values sanitize safely.
    let dirty = ColorGradingConfig {
        exposure_ev: f32::NAN,
        contrast: 99.0,
        saturation: -3.0,
        tint_rgb: [f32::INFINITY, -1.0, 10.0],
        vignette_strength: 2.0,
        chromatic_aberration: 1.0,
    };
    let clean = dirty.sanitized();
    assert_eq!(clean.exposure_ev, 0.0);
    assert_eq!(clean.contrast, 4.0);
    assert_eq!(clean.saturation, 0.0);
    assert_eq!(clean.tint_rgb, [1.0, 0.0, 4.0]);
    assert_eq!(clean.vignette_strength, 1.0);
    assert_eq!(clean.chromatic_aberration, 0.1);

    // Exact shared parity vector mirrored in viewer/src/engine/__tests__/v3Presentation.test.ts.
    let graded_cfg = ColorGradingConfig {
        exposure_ev: 1.0,
        contrast: 1.2,
        saturation: 0.5,
        tint_rgb: [1.0, 0.9, 0.8],
        vignette_strength: 0.25,
        chromatic_aberration: 0.005,
    };
    let out = graded_cfg.apply_rgb([0.2, 0.3, 0.4]);
    let expected = [0.450_473_6, 0.534_473_6, 0.594_473_6];
    for i in 0..3 {
        assert!(
            (out[i] - expected[i]).abs() < 1e-5,
            "channel {i}: got {}, expected {}",
            out[i],
            expected[i]
        );
    }

    // Zero saturation yields uniform luminance across all RGB channels.
    let mono = ColorGradingConfig {
        saturation: 0.0,
        ..ColorGradingConfig::default()
    }
    .apply_rgb([0.8, 0.4, 0.2]);
    assert!((mono[0] - mono[1]).abs() < 1e-6);
    assert!((mono[1] - mono[2]).abs() < 1e-6);
}

#[test]
fn screen_transition_alpha_parity_vectors() {
    let fade = ScreenTransition::new(ScreenTransitionKind::Fade, 0.5, [0.0, 0.0, 0.0, 0.8]);
    assert!((fade.alpha_at(0.25, 0.75) - 0.4).abs() < 1e-6);

    let wipe_l = ScreenTransition::new(ScreenTransitionKind::WipeLeft, 0.5, [0.0, 0.0, 0.0, 1.0]);
    assert!((wipe_l.alpha_at(0.0, 0.5) - 1.0).abs() < 1e-6);
    assert!((wipe_l.alpha_at(0.5, 0.5) - 0.5).abs() < 1e-6);
    assert!((wipe_l.alpha_at(1.0, 0.5) - 0.0).abs() < 1e-6);

    let wipe_r = ScreenTransition::new(ScreenTransitionKind::WipeRight, 0.5, [0.0, 0.0, 0.0, 1.0]);
    assert!((wipe_r.alpha_at(0.0, 0.5) - 0.0).abs() < 1e-6);
    assert!((wipe_r.alpha_at(0.5, 0.5) - 0.5).abs() < 1e-6);
    assert!((wipe_r.alpha_at(1.0, 0.5) - 1.0).abs() < 1e-6);

    let iris = ScreenTransition::new(ScreenTransitionKind::Iris, 0.5, [0.0, 0.0, 0.0, 1.0]);
    assert!((iris.alpha_at(0.5, 0.5) - 0.0).abs() < 1e-6);
    assert!((iris.alpha_at(0.0, 0.0) - 1.0).abs() < 1e-6);
    assert!((iris.alpha_at(1.0, 1.0) - 1.0).abs() < 1e-6);

    // Boundary progress clamps.
    let closed = ScreenTransition::new(ScreenTransitionKind::Iris, 1.5, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(closed.alpha_at(0.5, 0.5), 1.0);
    let open = ScreenTransition::new(ScreenTransitionKind::Iris, -0.5, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(open.alpha_at(0.0, 0.0), 0.0);
}

#[test]
fn animation_track_interpolation_and_looping_events() {
    // Out-of-order keyframes are sorted stably by AnimationTrack::new.
    let track = AnimationTrack::new(
        "opacity",
        60,
        true,
        vec![
            Keyframe::new(60, 0.0, TrackInterp::Linear),
            Keyframe::new(0, 0.0, TrackInterp::Step).with_event("loop_start"),
            Keyframe::new(20, 1.0, TrackInterp::CubicBezier { c1: 0.0, c2: 1.0 })
                .with_event("flash_on"),
            Keyframe::new(40, 0.0, TrackInterp::Linear).with_event("flash_off"),
        ],
    );

    assert_eq!(track.sample_at(0), 0.0);
    assert_eq!(track.sample_at(10), 0.0); // Step holds 0.0
    assert_eq!(track.sample_at(20), 1.0);
    // Smoothstep cubic bezier midpoint between 1.0 and 0.0 is 0.5.
    assert!((track.sample_at(30) - 0.5).abs() < 1e-6);
    // Cubic bezier at u=0.25: 3*0.75*0.0625 + 0.015625 = 0.15625 -> 1.0 - 0.15625 = 0.84375.
    assert!((track.sample_at(25) - 0.84375).abs() < 1e-6);
    assert_eq!(track.sample_at(60), 0.0); // Wraps to tick 0

    // Events across wrap boundary (50 -> 65 wraps 50..60 then 0..5).
    assert_eq!(track.events_between(50, 65), vec!["loop_start"]);
    assert_eq!(track.events_between(15, 45), vec!["flash_on", "flash_off"]);
    assert_eq!(track.events_between(0, 20), vec!["flash_on"]);
    assert_eq!(track.events_between(60, 70), Vec::<String>::new());
    // Exact boundary wrap (50 -> 60 hits tick 0 of next cycle).
    assert_eq!(track.events_between(50, 60), vec!["loop_start"]);
    // Full span wrapping once fires every event exactly once in chronological order.
    assert_eq!(
        track.events_between(20, 80),
        vec!["flash_off", "loop_start", "flash_on"]
    );
}

#[test]
fn timeline_player_steps_deterministically_in_btree_order() {
    let mut player = TimelinePlayer::new();
    player.insert_track(AnimationTrack::new(
        "z_track",
        40,
        false,
        vec![
            Keyframe::new(0, 0.0, TrackInterp::Linear),
            Keyframe::new(10, 10.0, TrackInterp::Linear).with_event("z_hit"),
            Keyframe::new(20, 20.0, TrackInterp::Linear),
        ],
    ));
    player.insert_track(AnimationTrack::new(
        "a_track",
        40,
        false,
        vec![
            Keyframe::new(0, 100.0, TrackInterp::Linear),
            Keyframe::new(10, 50.0, TrackInterp::Linear).with_event("a_hit"),
        ],
    ));

    let events = player.step(10);
    assert_eq!(
        events,
        vec![
            ("a_track".to_owned(), "a_hit".to_owned()),
            ("z_track".to_owned(), "z_hit".to_owned()),
        ]
    );
    assert_eq!(player.sample("a_track"), Some(50.0));
    assert_eq!(player.sample("z_track"), Some(10.0));
    assert_eq!(player.sample("missing"), None);

    // Pause stops tick advancement and event emission.
    player.pause();
    assert!(player.step(10).is_empty());
    assert_eq!(player.current_tick, 10);

    // Seek jumps without emitting intermediate events.
    player.play();
    player.seek(25);
    assert_eq!(player.sample("z_track"), Some(20.0));
    assert!(player.step(5).is_empty());
}

#[test]
fn render_scene_builder_wires_grading_transition_tilemap_and_sort_report() {
    let default_scene = RenderScene::new();
    assert_eq!(default_scene, RenderScene::default());
    assert_eq!(default_scene.color_grading, ColorGradingConfig::default());
    assert!(default_scene.transition.is_none());
    assert!(default_scene.tilemap_batches.is_empty());
    assert_eq!(default_scene.sort_report, BatchSortReport::default());

    let mut batcher = TilemapBatcher::new();
    // Visible chunk (0, 0) within default 320x240 camera bounds.
    let mut visible_chunk = TileChunk::new(0, 0, 4, 4, [16.0, 16.0]);
    visible_chunk.push_cell(TileCell::new(1, 1, 10, 0, 0, [0.0, 0.0, 0.5, 0.5]));
    visible_chunk.push_cell(TileCell::new(2, 1, 11, 0, 0, [0.5, 0.0, 1.0, 0.5]));
    batcher.add_chunk(visible_chunk);
    // Offscreen chunk far away (culled).
    let mut culled_chunk = TileChunk::new(100, 100, 4, 4, [16.0, 16.0]);
    culled_chunk.push_cell(TileCell::new(0, 0, 99, 0, 0, [0.0, 0.0, 1.0, 1.0]));
    batcher.add_chunk(culled_chunk);

    let grading = ColorGradingConfig {
        exposure_ev: 0.75,
        contrast: 1.25,
        saturation: 0.85,
        tint_rgb: [1.0, 0.95, 0.9],
        vignette_strength: 0.3,
        chromatic_aberration: 0.01,
    };
    let transition = Some(ScreenTransition::new(
        ScreenTransitionKind::Iris,
        0.5,
        [0.0, 0.0, 0.0, 1.0],
    ));

    let mut scene = RenderScene::new()
        .with_color_grading(grading)
        .with_transition(transition);
    // Add out-of-order sprite instances on DrawLayer::Sprites (2).
    scene.scene_instances.push(GpuPrimitiveInstance {
        center_half: [80.0, 120.0, 8.0, 8.0],
        geom: [80.0, 120.0, 0.0, 0.0],
        color: [1.0, 0.2, 0.2, 1.0],
        emissive: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        params: [0.0, 0.0, 0.0, 1.0],
        meta: [PrimitiveKind::Rect as u32, DrawLayer::Sprites as u32, 0, 0],
    });
    scene.scene_instances.push(GpuPrimitiveInstance {
        center_half: [80.0, 40.0, 8.0, 8.0],
        geom: [80.0, 40.0, 0.0, 0.0],
        color: [0.2, 1.0, 0.2, 1.0],
        emissive: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        params: [0.0, 0.0, 0.0, 1.0],
        meta: [PrimitiveKind::Rect as u32, DrawLayer::Sprites as u32, 0, 0],
    });

    let scene = scene.with_tilemap(&batcher);
    assert_eq!(scene.color_grading, grading);
    assert_eq!(scene.transition, transition);
    assert_eq!(scene.tilemap_batches.len(), 1);
    assert_eq!(scene.tilemap_batches[0].instances.len(), 2);
    // 2 visible tiles + 2 sprites = 4 scene instances (offscreen chunk culled).
    assert_eq!(scene.scene_instances.len(), 4);
    assert_eq!(scene.sort_report.input_count, 4);
    assert_eq!(scene.sort_report.batch_count, 2);
    assert_eq!(scene.sort_report.state_switches_saved, 2);

    // Layer 0 tiles draw first, then layer 2 sprites sorted by Y (40.0 before 120.0).
    assert_eq!(scene.scene_instances[0].meta[1], DrawLayer::Tiles as u32);
    assert_eq!(scene.scene_instances[1].meta[1], DrawLayer::Tiles as u32);
    assert_eq!(scene.scene_instances[2].meta[1], DrawLayer::Sprites as u32);
    assert_eq!(scene.scene_instances[2].center_half[1], 40.0);
    assert_eq!(scene.scene_instances[3].center_half[1], 120.0);
}

#[test]
fn render_scene_sort_and_batch_instances_is_deterministic_and_idempotent() {
    let mut scene = RenderScene::new();
    let additive = MaterialEffect::default().with_blend_mode(BlendMode::Additive);
    for (y, use_add) in [(50.0, false), (50.0, true), (50.0, false)] {
        let mut inst = GpuPrimitiveInstance {
            center_half: [60.0, y, 6.0, 6.0],
            geom: [60.0, y, 0.0, 0.0],
            color: [1.0; 4],
            emissive: [0.0; 4],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            params: [0.0, 0.0, 0.0, 1.0],
            meta: [PrimitiveKind::Rect as u32, DrawLayer::Sprites as u32, 0, 0],
        };
        if use_add {
            inst.apply_material_effect(&additive);
        }
        scene.scene_instances.push(inst);
    }

    scene.sort_and_batch_instances();
    let first = scene.scene_instances.clone();
    assert_eq!(scene.sort_report.input_count, 3);
    assert_eq!(scene.sort_report.batch_count, 2);
    assert_eq!(scene.sort_report.state_switches_saved, 1);
    assert_eq!(first[0].blend_mode(), BlendMode::Alpha);
    assert_eq!(first[1].blend_mode(), BlendMode::Alpha);
    assert_eq!(first[2].blend_mode(), BlendMode::Additive);

    scene.sort_and_batch_instances();
    assert_eq!(scene.scene_instances, first);
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn wgpu_backend_executes_grading_transitions_tilemap_and_batching() {
    use aetheria_render::{
        PostFxConfig, RenderError, RenderTargetConfig, SpriteAtlas, WgpuRenderBackend,
    };
    use std::collections::BTreeMap;

    let cfg = RenderTargetConfig {
        width: 128,
        height: 96,
        vsync: false,
        software_fallback: true,
    };
    let mut gpu = match WgpuRenderBackend::new_headless(cfg) {
        Ok(g) => g,
        Err(RenderError::NoAdapter) => {
            eprintln!("skipping wgpu v3_presentation test (NoAdapter)");
            return;
        }
        Err(err) => panic!("unexpected wgpu init error: {err}"),
    };

    let mut postfx = PostFxConfig::crisp_debug();
    postfx.film_grain = 0.0;
    gpu.set_postfx(postfx);

    let atlas = SpriteAtlas {
        width: 4,
        height: 4,
        rgba: [180u8, 190, 200, 255].repeat(16),
        regions: BTreeMap::new(),
    };
    gpu.upload_sprite_atlas(&atlas);

    let mut batcher = TilemapBatcher::new();
    let mut chunk = TileChunk::new(0, 0, 4, 4, [16.0, 16.0]);
    chunk.push_cell(TileCell::new(1, 1, 1, 0, 0, [0.0, 0.0, 1.0, 1.0]));
    chunk.push_cell(TileCell::new(2, 1, 2, 0, 0, [0.0, 0.0, 1.0, 1.0]));
    batcher.add_chunk(chunk);

    let mut base_scene = RenderScene::new();
    base_scene.camera.center_x = 64.0;
    base_scene.camera.center_y = 48.0;
    base_scene.camera.view_width = 128.0;
    base_scene.camera.view_height = 96.0;
    base_scene.background = [0.2, 0.3, 0.4, 1.0];
    base_scene.scene_instances.push(GpuPrimitiveInstance {
        center_half: [64.0, 48.0, 20.0, 20.0],
        geom: [64.0, 48.0, 0.0, 0.0],
        color: [0.6, 0.5, 0.4, 1.0],
        emissive: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        params: [0.0, 0.0, 0.0, 1.0],
        meta: [PrimitiveKind::Rect as u32, DrawLayer::Sprites as u32, 0, 0],
    });
    let base_scene = base_scene.with_tilemap(&batcher);
    let base_out = gpu.render_scene(&base_scene).unwrap();
    // 2 tiles + 1 sprite = 3 primitives in a single Alpha blend run (1 scene draw + 1 post draw).
    assert_eq!(base_out.stats.primitives, 3);

    // 1. Color grading visibly alters rendered pixels.
    let graded_scene = base_scene.clone().with_color_grading(ColorGradingConfig {
        exposure_ev: 1.2,
        contrast: 1.5,
        saturation: 0.25,
        tint_rgb: [1.2, 0.8, 0.6],
        vignette_strength: 0.5,
        chromatic_aberration: 0.02,
    });
    let graded_out = gpu.render_scene(&graded_scene).unwrap();
    assert_ne!(base_out.rgba, graded_out.rgba);

    // 2. Each ScreenTransitionKind visibly affects the final composite frame.
    for kind in [
        ScreenTransitionKind::Fade,
        ScreenTransitionKind::WipeLeft,
        ScreenTransitionKind::WipeRight,
        ScreenTransitionKind::Iris,
    ] {
        let t_scene = base_scene
            .clone()
            .with_transition(Some(ScreenTransition::new(kind, 0.5, [1.0, 0.1, 0.6, 1.0])));
        let t_out = gpu.render_scene(&t_scene).unwrap();
        assert_ne!(
            base_out.rgba, t_out.rgba,
            "transition {kind:?} must visibly alter output"
        );
    }

    // 3. Full Fade (progress = 1.0) covers center pixel with transition color.
    let full_fade = base_scene.with_transition(Some(ScreenTransition::new(
        ScreenTransitionKind::Fade,
        1.0,
        [1.0, 0.0, 0.0, 1.0],
    )));
    let fade_out = gpu.render_scene(&full_fade).unwrap();
    let center_idx = ((48 * 128) + 64) * 4;
    assert_eq!(
        &fade_out.rgba[center_idx..center_idx + 4],
        &[255, 0, 0, 255]
    );
}
