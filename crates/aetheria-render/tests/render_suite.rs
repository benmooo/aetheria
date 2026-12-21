use aetheria_ecs::EntityId;
use aetheria_math::Tick;
use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, RectF32, Rgba8};
use aetheria_render::{
    CueEvent, GpuBackendKind, PresentationState, RenderBackend, RenderError, RenderTargetConfig,
    SoftwareDrawListBackend, SoftwareRasterizerHint, WgpuConfig, crate_name,
    interpolate_draw_lists,
};
use aetheria_sim::PresentationCue;

fn sample_draw_list(player_x: f32, extra_entity: Option<EntityId>) -> DrawList {
    let player = EntityId { index: 1, r#gen: 1 };
    let mut commands = vec![
        DrawCmd {
            layer: DrawLayer::Tiles,
            z_order: 0,
            entity_id: None,
            seq: 0,
            shape: DrawShape::FillRect {
                rect: RectF32::new(0.0, 0.0, 16.0, 16.0),
                color: Rgba8::WALL,
            },
        },
        DrawCmd {
            layer: DrawLayer::Sprites,
            z_order: 1,
            entity_id: Some(player),
            seq: 1,
            shape: DrawShape::FillCircle {
                cx: player_x,
                cy: 24.0,
                radius: 6.0,
                color: Rgba8::PLAYER,
            },
        },
        DrawCmd {
            layer: DrawLayer::Ids,
            z_order: 0,
            entity_id: Some(player),
            seq: 2,
            shape: DrawShape::Label {
                x: player_x,
                y: 12.0,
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
            seq: 3,
            shape: DrawShape::FillRect {
                rect: RectF32::new(60.0, 40.0, 10.0, 10.0),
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
fn interpolate_draw_lists_endpoints_midpoint_and_clamping() {
    let prev = sample_draw_list(20.0, None);
    let spawned = EntityId { index: 9, r#gen: 1 };
    let curr = sample_draw_list(40.0, Some(spawned));

    let extract_player_x = |dl: &DrawList| -> f32 {
        dl.commands
            .iter()
            .find_map(|c| match &c.shape {
                DrawShape::FillCircle { cx, .. } => Some(*cx),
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
    // Out-of-range alpha clamps cleanly.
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

    // Newly spawned entity in curr is preserved without panicking.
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

    // Advance until particle expires and shake settles to 0.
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
    // 3 distinct layers (Tiles, Sprites, Ids), 3 primitives.
    assert_eq!(out_a.stats.draw_calls, 3);
    assert_eq!(out_a.stats.primitives, 3);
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
