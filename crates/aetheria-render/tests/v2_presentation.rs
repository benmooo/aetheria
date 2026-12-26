use aetheria_perception::RectF32;
use aetheria_render::{
    Camera2D, CameraRailBounds, CameraRig, DEFAULT_NORMAL2D_SHININESS, NormalPointLight2D,
    PrimitiveKind, TileCell, TileChunk, TilemapBatcher, cull_tile_chunks, decode_normal_rgba8,
    encode_normal_rgba8, evaluate_normal_lighting, evaluate_normal_point_light,
};

#[test]
fn normal2d_point_light_diffuse_specular_and_tilt_sensitivity() {
    let light = NormalPointLight2D::new([100.0, 50.0], 48.0, [1.0, 0.85, 0.6], 1.5, 200.0, 0.5);

    // Directly under light -> distance = 0, attenuation = 1.0, flat normal gets strong diffuse+spec.
    let center = evaluate_normal_point_light(
        &light,
        [100.0, 50.0],
        [0.0, 0.0, 1.0],
        DEFAULT_NORMAL2D_SHININESS,
    );
    assert!((center.attenuation - 1.0).abs() < 1e-6);
    assert!((center.ndotl - 1.0).abs() < 1e-6);
    assert!(center.diffuse[0] > 1.4 && center.specular[0] > 0.7);

    // At radius or beyond -> exact zero contribution.
    let outside = evaluate_normal_point_light(
        &light,
        [300.0, 50.0],
        [0.0, 0.0, 1.0],
        DEFAULT_NORMAL2D_SHININESS,
    );
    assert_eq!(outside.diffuse, [0.0, 0.0, 0.0]);
    assert_eq!(outside.specular, [0.0, 0.0, 0.0]);

    // Light is to the east (+X) of sample [60, 50]: normal tilted +X receives more light than -X.
    let facing_east = evaluate_normal_point_light(
        &light,
        [60.0, 50.0],
        [0.8, 0.0, 0.6],
        DEFAULT_NORMAL2D_SHININESS,
    );
    let facing_west = evaluate_normal_point_light(
        &light,
        [60.0, 50.0],
        [-0.8, 0.0, 0.6],
        DEFAULT_NORMAL2D_SHININESS,
    );
    assert!(facing_east.ndotl > facing_west.ndotl);
    assert!(facing_east.diffuse[0] > facing_west.diffuse[0]);
    assert!(facing_east.specular[0] > facing_west.specular[0]);

    // Y-down parity check: light above sample (y=20 vs y=50) -> +Y tangent normal faces light.
    let light_above = NormalPointLight2D::new([60.0, 20.0], 32.0, [1.0, 1.0, 1.0], 1.0, 150.0, 0.3);
    let facing_up = evaluate_normal_point_light(
        &light_above,
        [60.0, 50.0],
        [0.0, 0.8, 0.6],
        DEFAULT_NORMAL2D_SHININESS,
    );
    let facing_down = evaluate_normal_point_light(
        &light_above,
        [60.0, 50.0],
        [0.0, -0.8, 0.6],
        DEFAULT_NORMAL2D_SHININESS,
    );
    assert!(facing_up.ndotl > facing_down.ndotl);

    // Normal encoding/decoding round-trip and ambient combination.
    let enc = encode_normal_rgba8([0.3, -0.4, 0.866]);
    let dec = decode_normal_rgba8(enc);
    assert!((dec[0] - 0.3).abs() < 0.02);
    assert!((dec[1] + 0.4).abs() < 0.02);
    let lit = evaluate_normal_lighting(
        &[light],
        [100.0, 50.0],
        [0.0, 0.0, 1.0],
        [0.5, 0.5, 0.5],
        [0.1, 0.1, 0.1],
        24.0,
    );
    assert!(lit[0] > 0.75);
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn normal2d_cpu_and_wgpu_wgsl_parity_matches_within_quantization() {
    use aetheria_render::{RenderTargetConfig, WgpuRenderBackend, evaluate_normal_lighting_rgba8};

    let cfg = RenderTargetConfig {
        width: 64,
        height: 64,
        vsync: false,
        software_fallback: true,
    };
    let gpu = match WgpuRenderBackend::new_headless(cfg) {
        Ok(g) => g,
        Err(err) => {
            eprintln!("skipping wgpu normal2d parity test (no adapter): {err}");
            return;
        }
    };

    let w = 16u32;
    let h = 16u32;
    let mut albedo = Vec::with_capacity((w * h * 4) as usize);
    let mut normals = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            albedo.extend_from_slice(&[180, 140, 120, 255]);
            let nx = (x as f32 / (w - 1) as f32) * 1.2 - 0.6;
            let ny = (y as f32 / (h - 1) as f32) * 1.2 - 0.6;
            let enc = encode_normal_rgba8([nx, ny, 0.8]);
            normals.extend_from_slice(&enc);
        }
    }

    let lights = vec![
        NormalPointLight2D::new([4.5, 5.5], 12.0, [1.0, 0.8, 0.5], 1.2, 20.0, 0.45),
        NormalPointLight2D::new([12.5, 11.5], 8.0, [0.4, 0.75, 1.0], 0.9, 16.0, 0.35),
    ];
    let ambient = [0.08, 0.09, 0.12];
    let shininess = 24.0;

    let cpu_rgba =
        evaluate_normal_lighting_rgba8(w, h, &albedo, &normals, &lights, ambient, shininess);
    let gpu_rgba = gpu
        .evaluate_normal2d_parity_rgba(w, h, &albedo, &normals, &lights, ambient, shininess)
        .expect("wgpu normal2d parity pass succeeds");

    assert_eq!(cpu_rgba.len(), gpu_rgba.len());
    let mut max_diff = 0i32;
    for (c, g) in cpu_rgba.iter().zip(&gpu_rgba) {
        let d = (i32::from(*c) - i32::from(*g)).abs();
        max_diff = max_diff.max(d);
    }
    assert!(
        max_diff <= 3,
        "CPU/GPU Normal2D parity max channel diff was {max_diff} (expected <= 3)"
    );
}

#[test]
fn tilemap_batcher_culls_viewport_and_batches_deterministically() {
    let mut chunk_a = TileChunk::new(0, 0, 4, 4, [16.0, 16.0]); // [0..64, 0..64]
    chunk_a.push_cell(TileCell::new(2, 1, 10, 1, 2, [0.0, 0.0, 0.25, 0.25]));
    chunk_a.push_cell(TileCell::new(0, 0, 1, 0, 0, [0.0, 0.0, 0.25, 0.25]).with_flip(true, false));

    let mut chunk_b = TileChunk::new(1, 0, 4, 4, [16.0, 16.0]); // [64..128, 0..64]
    chunk_b.push_cell(TileCell::new(1, 0, 2, 0, 0, [0.25, 0.0, 0.5, 0.25]));
    chunk_b.push_cell(TileCell::new(0, 2, 11, 2, 1, [0.5, 0.5, 0.75, 0.75]));

    let mut chunk_offscreen = TileChunk::new(5, 5, 4, 4, [16.0, 16.0]); // [320..384, 320..384]
    chunk_offscreen.push_cell(TileCell::new(0, 0, 99, 0, 0, [0.0, 0.0, 1.0, 1.0]));

    let chunks = vec![chunk_offscreen.clone(), chunk_b.clone(), chunk_a.clone()];
    let culled = cull_tile_chunks(&chunks, (0.0, 0.0, 100.0, 64.0));
    assert_eq!(culled.len(), 2);
    assert_eq!((culled[0].chunk_x, culled[0].chunk_y), (0, 0));
    assert_eq!((culled[1].chunk_x, culled[1].chunk_y), (1, 0));

    // Order-independent deterministic batching.
    let mut batcher_a = TilemapBatcher::new();
    batcher_a.add_chunk(chunk_offscreen.clone());
    batcher_a.add_chunk(chunk_b.clone());
    batcher_a.add_chunk(chunk_a.clone());

    let mut batcher_b = TilemapBatcher::new();
    batcher_b.add_chunk(chunk_a);
    batcher_b.add_chunk(chunk_offscreen);
    batcher_b.add_chunk(chunk_b);

    let vp = (0.0, 0.0, 100.0, 64.0);
    let batches_a = batcher_a.build_batches(vp);
    let batches_b = batcher_b.build_batches(vp);
    assert_eq!(batches_a, batches_b);
    assert_eq!(batches_a.len(), 3); // (layer=0,atlas=0), (layer=1,atlas=2), (layer=2,atlas=1)
    assert_eq!((batches_a[0].layer, batches_a[0].atlas_id), (0, 0));
    assert_eq!(batches_a[0].instances.len(), 2);
    assert_eq!(
        batches_a[0].instances[0].meta[0],
        PrimitiveKind::TexturedQuad as u32
    );
    // Flipped UV on chunk_a(0,0): u0 and u1 swapped.
    assert_eq!(batches_a[0].instances[0].uv_rect, [0.25, 0.0, 0.0, 0.25]);
    assert_eq!((batches_a[1].layer, batches_a[1].atlas_id), (1, 2));
    assert_eq!((batches_a[2].layer, batches_a[2].atlas_id), (2, 1));
    assert_eq!(batcher_a.flatten_instances(vp).len(), 4);
}

#[test]
fn camera_rig_framing_and_screen_world_round_trip() {
    let cam = Camera2D::from_viewport(RectF32::new(0.0, 0.0, 320.0, 180.0));
    let mut rig = CameraRig::new(cam);

    let targets = [[100.0, 80.0], [260.0, 200.0], [180.0, 140.0]];
    let padding = 20.0;
    let viewport = [640.0, 360.0];
    rig.frame_targets(&targets, padding, viewport);

    assert!((rig.camera.center_x - 180.0).abs() < 1e-4);
    assert!((rig.camera.center_y - 140.0).abs() < 1e-4);

    let (min_x, min_y, max_x, max_y) = rig.camera.visible_bounds();
    for &[tx, ty] in &targets {
        assert!(tx - padding >= min_x - 1e-3 && tx + padding <= max_x + 1e-3);
        assert!(ty - padding >= min_y - 1e-3 && ty + padding <= max_y + 1e-3);
    }

    // Screen <-> World round-trip.
    let center_screen = rig.world_to_screen([180.0, 140.0], viewport);
    assert!((center_screen[0] - 320.0).abs() < 1e-3);
    assert!((center_screen[1] - 180.0).abs() < 1e-3);

    for pt in [[100.0, 80.0], [260.0, 200.0], [195.5, 112.25]] {
        let scr = rig.world_to_screen(pt, viewport);
        let back = rig.screen_to_world(scr, viewport);
        assert!((back[0] - pt[0]).abs() < 1e-3);
        assert!((back[1] - pt[1]).abs() < 1e-3);
    }

    // Respects rail bounds when framing near edges.
    let mut railed =
        CameraRig::new(cam).with_rail_bounds(CameraRailBounds::new(0.0, 0.0, 500.0, 400.0));
    railed.frame_targets(&[[10.0, 10.0], [60.0, 50.0]], 10.0, [320.0, 240.0]);
    let (rmin_x, rmin_y, rmax_x, rmax_y) = railed.camera.visible_bounds();
    assert!(rmin_x >= -1e-3 && rmax_x <= 500.0 + 1e-3);
    assert!(rmin_y >= -1e-3 && rmax_y <= 400.0 + 1e-3);
}
