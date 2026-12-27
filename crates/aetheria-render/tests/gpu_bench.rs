//! CPU software & conditional `wgpu` GPU pass-timing benchmark suite (`ci4.cpu_gpu_benchmarks`).

use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, RectF32, Rgba8};
use aetheria_render::{RenderBackend, RenderProfiler, RenderTargetConfig, SoftwareDrawListBackend};

fn build_bench_draw_list(sprite_count: usize) -> DrawList {
    let mut commands = Vec::with_capacity(sprite_count + 2);
    commands.push(DrawCmd {
        layer: DrawLayer::Tiles,
        z_order: 0,
        entity_id: None,
        seq: 0,
        shape: DrawShape::FillRect {
            rect: RectF32::new(0.0, 0.0, 320.0, 180.0),
            color: Rgba8::FLOOR,
        },
    });
    for i in 0..sprite_count {
        let x = ((i * 19) % 300) as f32 + 4.0;
        let y = ((i * 13) % 160) as f32 + 4.0;
        commands.push(DrawCmd {
            layer: DrawLayer::Sprites,
            z_order: (i % 4) as i32,
            entity_id: None,
            seq: (i + 1) as u64,
            shape: DrawShape::FillRect {
                rect: RectF32::new(x, y, 8.0, 8.0),
                color: if i % 3 == 0 {
                    Rgba8::ENEMY
                } else {
                    Rgba8::PLAYER
                },
            },
        });
    }
    commands.sort_by_key(DrawCmd::sort_key);
    DrawList {
        viewport: RectF32::new(0.0, 0.0, 320.0, 180.0),
        background: Rgba8::BG_SLATE,
        commands,
        legend: Vec::new(),
    }
}

#[test]
fn software_render_profiler_records_pass_timings() {
    let cfg = RenderTargetConfig {
        width: 320,
        height: 180,
        ..RenderTargetConfig::default()
    };
    let mut backend = SoftwareDrawListBackend::new(cfg);
    let mut profiler = RenderProfiler::with_native_clock();
    let list = build_bench_draw_list(64);

    for frame in 0..5u64 {
        let start = profiler.begin_pass();
        let out = backend
            .render_draw_list(&list)
            .expect("software render draw list");
        profiler.end_pass("scene_hdr_pass", frame, start);
        assert_eq!(out.rgba.len(), 320 * 180 * 4);
    }

    let summary = profiler.summary().expect("profiler summary");
    assert!(summary.total_spans >= 5);
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn wgpu_headless_gpu_bench_records_pass_timings() {
    use aetheria_render::{PostFxConfig, WgpuRenderBackend};

    let cfg = RenderTargetConfig {
        width: 320,
        height: 180,
        ..RenderTargetConfig::default()
    };
    let mut backend = match WgpuRenderBackend::new_headless(cfg) {
        Ok(gpu) => gpu,
        Err(err) => {
            eprintln!("skipping wgpu gpu_bench (no hardware/Lavapipe adapter): {err}");
            return;
        }
    };
    backend.set_postfx(PostFxConfig::studio_default());
    backend.set_profiler(RenderProfiler::with_native_clock());

    let list = build_bench_draw_list(128);
    for _ in 0..4 {
        let out = backend
            .render_draw_list(&list)
            .expect("wgpu headless benchmark frame");
        assert_eq!(out.rgba.len(), 320 * 180 * 4);
    }

    let summary = backend.profiler().summary().expect("gpu profiler summary");
    assert!(summary.total_spans > 0);
    eprintln!(
        "gpu-bench ({}): total_spans={} phases={}",
        backend.adapter_info().name,
        summary.total_spans,
        summary.phases.len()
    );
}
