//! Tier-1 CPU `tiny-skia` frame rendering and declarative HUD overlay RGBA exports.

use aetheria_perception::{
    DrawCmd, DrawLayer, DrawShape, LayerMask, RectF32, Rgba8, build_draw_list, render_frame,
};
use serde::Deserialize;

use crate::MAX_RENDER_DIM;
use crate::memory::{read_utf8_slice, with_state};

/// Renders the live world's `DrawList` via CPU `tiny-skia` into the RGBA output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_render_rgba(
    handle: u32,
    width: u32,
    height: u32,
    layer_mask: u32,
) -> usize {
    if width == 0 || height == 0 || width > MAX_RENDER_DIM || height > MAX_RENDER_DIM {
        return 0;
    }
    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return 0;
        };
        let level = ww.sim.project().levels.get(&ww.level_id);
        let draw_list = build_draw_list(
            ww.sim.world(),
            level,
            &ww.last_violations,
            LayerMask(layer_mask),
            None,
        );
        match render_frame(&draw_list, width, height) {
            Ok(fb) => {
                let len = fb.rgba.len();
                s.rgba_buf = fb.rgba;
                len
            }
            Err(_) => 0,
        }
    })
}

#[derive(Debug, Deserialize)]
struct HudPrimitiveInput {
    kind: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fill_rgba: Option<[u8; 4]>,
    fg_rgba: Option<[u8; 4]>,
    ratio: Option<f32>,
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HudOverlayInput {
    viewport_w: f32,
    viewport_h: f32,
    #[serde(default)]
    primitives: Vec<HudPrimitiveInput>,
}

/// Renders the live world's `DrawList` plus an optional declarative HUD overlay into the RGBA buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_render_hud_frame(
    handle: u32,
    width: u32,
    height: u32,
    layer_mask: u32,
    hud_ptr: *const u8,
    hud_len: usize,
) -> usize {
    if width == 0 || height == 0 || width > MAX_RENDER_DIM || height > MAX_RENDER_DIM {
        return 0;
    }
    let overlay: Option<HudOverlayInput> = if hud_len == 0 {
        None
    } else {
        let Ok(raw) = read_utf8_slice(hud_ptr, hud_len) else {
            return 0;
        };
        serde_json::from_str(&raw).ok()
    };

    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return 0;
        };
        let level = ww.sim.project().levels.get(&ww.level_id);
        let mut draw_list = build_draw_list(
            ww.sim.world(),
            level,
            &ww.last_violations,
            LayerMask(layer_mask),
            None,
        );

        if let Some(hud) = overlay
            && hud.viewport_w > 0.0
            && hud.viewport_h > 0.0
        {
            let bx = draw_list.viewport.x;
            let by = draw_list.viewport.y;
            let sx = draw_list.viewport.w / hud.viewport_w;
            let sy = draw_list.viewport.h / hud.viewport_h;
            let mut next_seq = draw_list
                .commands
                .last()
                .map_or(1, |c| c.seq.saturating_add(1));

            for p in hud.primitives {
                let rect = RectF32::new(bx + p.x * sx, by + p.y * sy, p.w * sx, p.h * sy);
                match p.kind.as_str() {
                    "panel" => {
                        let [r, g, b, a] = p.fill_rgba.unwrap_or([15, 23, 42, 210]);
                        draw_list.commands.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: 100,
                            entity_id: None,
                            seq: next_seq,
                            shape: DrawShape::FillRect {
                                rect,
                                color: Rgba8::new(r, g, b, a),
                            },
                        });
                        next_seq = next_seq.saturating_add(1);
                    }
                    "bar" => {
                        let [br, bg, bb, ba] = p.fill_rgba.unwrap_or([30, 41, 59, 255]);
                        draw_list.commands.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: 101,
                            entity_id: None,
                            seq: next_seq,
                            shape: DrawShape::FillRect {
                                rect,
                                color: Rgba8::new(br, bg, bb, ba),
                            },
                        });
                        next_seq = next_seq.saturating_add(1);
                        let ratio = p.ratio.unwrap_or(1.0).clamp(0.0, 1.0);
                        if ratio > 0.0 {
                            let [fr, fg, fb, fa] = p.fg_rgba.unwrap_or([239, 68, 68, 255]);
                            draw_list.commands.push(DrawCmd {
                                layer: DrawLayer::Ids,
                                z_order: 102,
                                entity_id: None,
                                seq: next_seq,
                                shape: DrawShape::FillRect {
                                    rect: RectF32::new(rect.x, rect.y, rect.w * ratio, rect.h),
                                    color: Rgba8::new(fr, fg, fb, fa),
                                },
                            });
                            next_seq = next_seq.saturating_add(1);
                        }
                    }
                    "label" => {
                        if let Some(text) = p.text {
                            let [fr, fg, fb, fa] = p.fg_rgba.unwrap_or([226, 232, 240, 255]);
                            draw_list.commands.push(DrawCmd {
                                layer: DrawLayer::Ids,
                                z_order: 103,
                                entity_id: None,
                                seq: next_seq,
                                shape: DrawShape::Label {
                                    x: rect.x,
                                    y: rect.y,
                                    text,
                                    color: Rgba8::new(fr, fg, fb, fa),
                                    bg: None,
                                },
                            });
                            next_seq = next_seq.saturating_add(1);
                        }
                    }
                    _ => {}
                }
            }
        }

        match render_frame(&draw_list, width, height) {
            Ok(fb) => {
                let len = fb.rgba.len();
                s.rgba_buf = fb.rgba;
                len
            }
            Err(_) => 0,
        }
    })
}
