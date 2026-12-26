//! Lowering backend-agnostic [`UiLayout`] commands into `aetheria-perception` draw commands.

use aetheria_perception::{DrawCmd, DrawLayer, DrawShape, Rgba8};

use crate::rich_text::{RICH_TEXT_ICON_GAP_PX, RichTextSpan};

use super::geometry::{IntRect, measure_text_px_scaled};
use super::types::{DEFAULT_FOCUS_COLOR, UiDrawShape, UiLayout};

impl UiLayout {
    /// Lowers all [`UiDrawCmd`]s into [`aetheria_perception::DrawCmd`] overlays for Tier-1/Tier-2 parity.
    pub fn to_perception_draw_cmds(&self, start_seq: u64) -> Vec<DrawCmd> {
        let mut out = Vec::with_capacity(self.commands.len().saturating_mul(2));
        let mut seq = start_seq;
        let mut next_seq = || {
            let s = seq;
            seq = seq.saturating_add(1);
            s
        };
        let layer_bias = (self.layer as i32).saturating_mul(1000);

        for cmd in &self.commands {
            let z_order = layer_bias.saturating_add(cmd.z_index);
            match &cmd.shape {
                UiDrawShape::Panel {
                    rect,
                    fill,
                    border,
                    border_px,
                    focused,
                    ..
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: *fill,
                        },
                    });
                    if *focused {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: DEFAULT_FOCUS_COLOR,
                                width: (*border_px).max(2) as f32,
                            },
                        });
                    } else if let Some(bcolor) = border
                        && *border_px > 0
                    {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: *bcolor,
                                width: *border_px as f32,
                            },
                        });
                    }
                }
                UiDrawShape::NineSlice {
                    rect,
                    patches,
                    fill,
                    border,
                    focused,
                    ..
                } => {
                    // Draw center fill and edge/corner strips so Tier-1 renders crisp nine-slice frames.
                    let center = patches[4];
                    if center.is_non_empty() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order,
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::FillRect {
                                rect: center.to_rect_f32(),
                                color: *fill,
                            },
                        });
                    }
                    let frame_color = if *focused {
                        DEFAULT_FOCUS_COLOR
                    } else {
                        border.unwrap_or(fill.with_alpha(fill.a.saturating_add(24)))
                    };
                    for (idx, patch) in patches.iter().enumerate() {
                        if idx == 4 || !patch.is_non_empty() {
                            continue;
                        }
                        let is_corner = matches!(idx, 0 | 2 | 6 | 8);
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::FillRect {
                                rect: patch.to_rect_f32(),
                                color: if is_corner {
                                    frame_color
                                } else {
                                    fill.with_alpha(frame_color.a.min(fill.a.saturating_add(16)))
                                },
                            },
                        });
                    }
                    if *focused || border.is_some() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: frame_color,
                                width: if *focused { 2.0 } else { 1.0 },
                            },
                        });
                    }
                }
                UiDrawShape::Bar {
                    rect,
                    fill_rect,
                    fg,
                    bg,
                    border,
                    border_px,
                    ..
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: *bg,
                        },
                    });
                    if fill_rect.is_non_empty() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::FillRect {
                                rect: fill_rect.to_rect_f32(),
                                color: *fg,
                            },
                        });
                    }
                    if let Some(bcolor) = border
                        && *border_px > 0
                    {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: *bcolor,
                                width: *border_px as f32,
                            },
                        });
                    }
                }
                UiDrawShape::Text {
                    x, y, text, color, ..
                } => {
                    if !text.is_empty() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(3),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::Label {
                                x: *x as f32,
                                y: *y as f32,
                                text: text.clone(),
                                color: *color,
                                bg: None,
                            },
                        });
                    }
                }
                UiDrawShape::RichText {
                    x,
                    y,
                    spans,
                    font_size_px,
                    default_color,
                    ..
                } => {
                    let mut cursor_x = *x;
                    for span in spans {
                        match span {
                            RichTextSpan::Text { text, color, bold } => {
                                if text.is_empty() {
                                    continue;
                                }
                                let c = color.unwrap_or(*default_color);
                                out.push(DrawCmd {
                                    layer: DrawLayer::Ids,
                                    z_order: z_order.saturating_add(3),
                                    entity_id: None,
                                    seq: next_seq(),
                                    shape: DrawShape::Label {
                                        x: cursor_x as f32,
                                        y: *y as f32,
                                        text: text.clone(),
                                        color: c,
                                        bg: None,
                                    },
                                });
                                if *bold {
                                    // Deterministic +1px faux-bold pass for Tier-1 rasterizers.
                                    out.push(DrawCmd {
                                        layer: DrawLayer::Ids,
                                        z_order: z_order.saturating_add(4),
                                        entity_id: None,
                                        seq: next_seq(),
                                        shape: DrawShape::Label {
                                            x: (cursor_x.saturating_add(1)) as f32,
                                            y: *y as f32,
                                            text: text.clone(),
                                            color: c,
                                            bg: None,
                                        },
                                    });
                                }
                                let (sw, _) = measure_text_px_scaled(text, *font_size_px);
                                cursor_x = cursor_x.saturating_add(sw as i32);
                                if *bold {
                                    cursor_x = cursor_x.saturating_add(1);
                                }
                            }
                            RichTextSpan::Icon { icon_id, tint } => {
                                let icon_sz = (*font_size_px).max(1) as i32;
                                let icon_rect = IntRect::new(cursor_x, *y, icon_sz, icon_sz);
                                let c = tint.unwrap_or(*default_color);
                                out.push(DrawCmd {
                                    layer: DrawLayer::Ids,
                                    z_order: z_order.saturating_add(3),
                                    entity_id: None,
                                    seq: next_seq(),
                                    shape: DrawShape::FillRect {
                                        rect: icon_rect.to_rect_f32(),
                                        color: c.with_alpha(96),
                                    },
                                });
                                out.push(DrawCmd {
                                    layer: DrawLayer::Ids,
                                    z_order: z_order.saturating_add(4),
                                    entity_id: None,
                                    seq: next_seq(),
                                    shape: DrawShape::StrokeRect {
                                        rect: icon_rect.to_rect_f32(),
                                        color: c,
                                        width: 1.0,
                                    },
                                });
                                if !icon_id.is_empty() {
                                    let glyph: String = icon_id.chars().take(1).collect();
                                    out.push(DrawCmd {
                                        layer: DrawLayer::Ids,
                                        z_order: z_order.saturating_add(5),
                                        entity_id: None,
                                        seq: next_seq(),
                                        shape: DrawShape::Label {
                                            x: (icon_rect.x.saturating_add(1)) as f32,
                                            y: (icon_rect.y.saturating_add(1)) as f32,
                                            text: glyph,
                                            color: Rgba8::WHITE,
                                            bg: None,
                                        },
                                    });
                                }
                                cursor_x = cursor_x
                                    .saturating_add(icon_sz)
                                    .saturating_add(RICH_TEXT_ICON_GAP_PX as i32);
                            }
                        }
                    }
                }
                UiDrawShape::Icon {
                    rect,
                    icon_id,
                    tint,
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: tint.with_alpha(96),
                        },
                    });
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order: z_order.saturating_add(1),
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::StrokeRect {
                            rect: rect.to_rect_f32(),
                            color: *tint,
                            width: 1.0,
                        },
                    });
                    if !icon_id.is_empty() {
                        let glyph: String = icon_id.chars().take(2).collect();
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::Label {
                                x: (rect.x + 2) as f32,
                                y: (rect.y + 2) as f32,
                                text: glyph,
                                color: Rgba8::WHITE,
                                bg: None,
                            },
                        });
                    }
                }
                UiDrawShape::Slot {
                    rect,
                    item_id,
                    count,
                    bg,
                    border,
                    focused,
                    ..
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: *bg,
                        },
                    });
                    let stroke_color = if *focused {
                        Some(DEFAULT_FOCUS_COLOR)
                    } else {
                        *border
                    };
                    if let Some(sc) = stroke_color {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: sc,
                                width: if *focused { 2.0 } else { 1.0 },
                            },
                        });
                    }
                    if let Some(id) = item_id {
                        let badge = match count {
                            Some(c) if *c > 1 => format!("{c}"),
                            _ => id.chars().take(2).collect(),
                        };
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::Label {
                                x: (rect.x + 2) as f32,
                                y: (rect.y + 2) as f32,
                                text: badge,
                                color: Rgba8::WHITE,
                                bg: None,
                            },
                        });
                    }
                }
            }
        }
        out
    }
}
