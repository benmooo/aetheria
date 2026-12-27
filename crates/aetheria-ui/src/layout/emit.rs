//! Draw-command emission and tick-based tween application for resolved widgets.

use std::collections::BTreeMap;

use aetheria_perception::Rgba8;

use crate::rich_text::{RichTextSpan, parse_rich_text};
use crate::schema::{UiScreenSpec, UiTextAlign, UiWidgetDef, UiWidgetKind, parse_hex_rgba8};
use crate::shaping::TextShaper;
use crate::tween::{apply_tween_to_color, apply_tween_to_rect, evaluate_tweens};

use super::emit_extended::{
    emit_scroll_view_commands, emit_slider_commands, emit_text_input_commands,
};
use super::geometry::IntRect;
use super::nine_slice::compute_nine_slice_patches;
use super::types::{
    DEFAULT_BAR_BG, DEFAULT_BAR_FG, DEFAULT_BORDER_COLOR, DEFAULT_BUTTON_BG, DEFAULT_FOCUS_COLOR,
    DEFAULT_PANEL_BG, DEFAULT_SLOT_BG, DEFAULT_SLOT_GAP_PX, DEFAULT_SLOT_SIZE_PX,
    DEFAULT_TEXT_COLOR, LayoutOptions, UiDrawCmd, UiDrawShape, UiWidgetLayout,
};
use super::widgets::{aligned_text_pos, color_or, compute_ratio_bp};

fn apply_tween_to_shape(shape: &mut UiDrawShape, rect_sample: crate::tween::UiTweenSample) {
    let alpha = rect_sample.alpha_bp;
    match shape {
        UiDrawShape::Panel {
            rect, fill, border, ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *fill = apply_tween_to_color(*fill, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
        UiDrawShape::NineSlice {
            rect,
            border_px,
            patches,
            fill,
            border,
            ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *patches = compute_nine_slice_patches(*rect, *border_px);
            *fill = apply_tween_to_color(*fill, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
        UiDrawShape::Bar {
            rect,
            fill_rect,
            fg,
            bg,
            border,
            ratio_bp,
            ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            let inner_w = rect.w.max(0) as u64;
            let fill_w = ((inner_w.saturating_mul(u64::from(*ratio_bp))) / 10_000) as i32;
            *fill_rect = IntRect::new(rect.x, rect.y, fill_w, rect.h);
            *fg = apply_tween_to_color(*fg, alpha);
            *bg = apply_tween_to_color(*bg, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
        UiDrawShape::Text {
            x,
            y,
            bounds,
            color,
            ..
        } => {
            *x = x.saturating_add(rect_sample.offset_px[0]);
            *y = y.saturating_add(rect_sample.offset_px[1]);
            *bounds = apply_tween_to_rect(*bounds, rect_sample);
            *color = apply_tween_to_color(*color, alpha);
        }
        UiDrawShape::RichText {
            x,
            y,
            bounds,
            spans,
            default_color,
            ..
        } => {
            *x = x.saturating_add(rect_sample.offset_px[0]);
            *y = y.saturating_add(rect_sample.offset_px[1]);
            *bounds = apply_tween_to_rect(*bounds, rect_sample);
            *default_color = apply_tween_to_color(*default_color, alpha);
            for span in spans {
                match span {
                    RichTextSpan::Text { color: Some(c), .. } => {
                        *c = apply_tween_to_color(*c, alpha)
                    }
                    RichTextSpan::Icon { tint: Some(c), .. } => {
                        *c = apply_tween_to_color(*c, alpha)
                    }
                    _ => {}
                }
            }
        }
        UiDrawShape::Icon { rect, tint, .. } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *tint = apply_tween_to_color(*tint, alpha);
        }
        UiDrawShape::Slot {
            rect, bg, border, ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *bg = apply_tween_to_color(*bg, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_shaped_text_cmds(
    widget: &UiWidgetDef,
    rect: IntRect,
    padding_px: i32,
    layout: &UiWidgetLayout,
    text: &str,
    color: Rgba8,
    align: UiTextAlign,
    push_cmd: &mut impl FnMut(&UiWidgetDef, UiDrawShape),
) {
    if text.is_empty() {
        let (tx, ty) = aligned_text_pos(
            rect,
            padding_px,
            layout.measured_text_px.0,
            layout.measured_text_px.1,
            align,
        );
        push_cmd(
            widget,
            UiDrawShape::Text {
                x: tx,
                y: ty,
                bounds: rect,
                text: String::new(),
                font_size_px: layout.font_size_px,
                color,
                align,
                clipped: layout.text_clipped,
            },
        );
        return;
    }

    let avail = match widget.kind {
        UiWidgetKind::Label | UiWidgetKind::Button => {
            rect.inset_sides(widget.effective_padding_sides())
        }
        _ => rect.inset(padding_px.max(0)),
    };
    let max_width_px = if widget.kind != UiWidgetKind::Bar
        && (widget.size.is_some() || layout.measured_text_px.1 > layout.font_size_px)
        && avail.w > 0
    {
        Some(avail.w as u32)
    } else {
        None
    };

    let shaper = TextShaper::default();
    let dir = TextShaper::detect_direction(text);
    let shaped = shaper.shape(text, layout.font_size_px, max_width_px, dir);
    let (_, base_y) = aligned_text_pos(rect, padding_px, shaped.width_px, shaped.height_px, align);

    for line in &shaped.lines {
        let (line_x, _) = aligned_text_pos(rect, padding_px, line.width_px, line.height_px, align);
        let line_y = base_y.saturating_add(line.glyphs.first().map(|g| g.y_px).unwrap_or(0));
        let line_text: String = line.glyphs.iter().map(|g| g.ch).collect();
        push_cmd(
            widget,
            UiDrawShape::Text {
                x: line_x,
                y: line_y,
                bounds: rect,
                text: line_text,
                font_size_px: layout.font_size_px,
                color,
                align,
                clipped: layout.text_clipped,
            },
        );
    }
}

pub(super) fn emit_widget_commands(
    spec: &UiScreenSpec,
    opts: &LayoutOptions<'_>,
    elapsed_ticks: Option<u64>,
    widgets_out: &mut BTreeMap<String, UiWidgetLayout>,
) -> Vec<UiDrawCmd> {
    // Emit commands in deterministic `(z_index, decl_order)` order.
    let mut emit_order: Vec<&UiWidgetDef> = spec.widget.iter().collect();
    let decl_map: BTreeMap<&str, usize> = widgets_out
        .values()
        .map(|w| (w.id.as_str(), w.decl_order))
        .collect();
    emit_order.sort_by_key(|w| {
        (
            w.z_index,
            decl_map.get(w.id.as_str()).copied().unwrap_or(usize::MAX),
            w.id.as_str(),
        )
    });

    let mut commands = Vec::new();
    let mut seq: u64 = 0;
    let mut tween_rect_updates: Vec<(String, IntRect)> = Vec::new();
    let mut push_cmd = |widget: &UiWidgetDef, mut shape: UiDrawShape| {
        if let Some(ticks) = elapsed_ticks
            && !widget.tweens.is_empty()
        {
            let sample = evaluate_tweens(&widget.tweens, ticks);
            apply_tween_to_shape(&mut shape, sample);
        }
        commands.push(UiDrawCmd {
            widget_id: widget.id.clone(),
            layer: spec.screen.layer,
            z_index: widget.z_index,
            seq,
            shape,
        });
        seq = seq.saturating_add(1);
    };

    for widget in emit_order {
        let Some(layout) = widgets_out.get(&widget.id) else {
            continue;
        };
        if !layout.visible {
            continue;
        }
        let is_focused = opts.focused_widget == Some(widget.id.as_str());
        let rect = layout.rect;
        if let Some(ticks) = elapsed_ticks
            && !widget.tweens.is_empty()
        {
            let sample = evaluate_tweens(&widget.tweens, ticks);
            tween_rect_updates.push((widget.id.clone(), apply_tween_to_rect(rect, sample)));
        }

        match widget.kind {
            UiWidgetKind::Panel => {
                let fill = color_or(widget.bg_hex.as_deref(), DEFAULT_PANEL_BG);
                let border = widget
                    .border_hex
                    .as_deref()
                    .and_then(|s| parse_hex_rgba8(s).ok())
                    .or(if widget.border_px > 0 {
                        Some(DEFAULT_BORDER_COLOR)
                    } else {
                        None
                    });
                if let Some(ns) = &widget.nine_slice {
                    push_cmd(
                        widget,
                        UiDrawShape::NineSlice {
                            rect,
                            border_px: ns.border_px,
                            patches: compute_nine_slice_patches(rect, ns.border_px),
                            texture: ns.texture.clone(),
                            tile_center: ns.tile_center,
                            fill,
                            border,
                            focused: is_focused,
                        },
                    );
                } else {
                    push_cmd(
                        widget,
                        UiDrawShape::Panel {
                            rect,
                            fill,
                            border,
                            border_px: widget.border_px,
                            corner_radius_px: widget.corner_radius_px,
                            nine_slice_px: widget.nine_slice_px,
                            focused: is_focused,
                        },
                    );
                }
                if let Some(text) = &layout.resolved_text {
                    let default_color = color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR);
                    if widget.rich_text {
                        let (tx, ty) = aligned_text_pos(
                            rect,
                            widget.padding_px.max(4),
                            layout.measured_text_px.0,
                            layout.measured_text_px.1,
                            widget.text_align,
                        );
                        push_cmd(
                            widget,
                            UiDrawShape::RichText {
                                x: tx,
                                y: ty,
                                bounds: rect,
                                spans: parse_rich_text(text).spans,
                                font_size_px: layout.font_size_px,
                                default_color,
                                align: widget.text_align,
                                clipped: layout.text_clipped,
                            },
                        );
                    } else {
                        emit_shaped_text_cmds(
                            widget,
                            rect,
                            widget.padding_px.max(4),
                            layout,
                            text,
                            default_color,
                            widget.text_align,
                            &mut push_cmd,
                        );
                    }
                }
            }
            UiWidgetKind::Label => {
                if let Some(text) = &layout.resolved_text {
                    let default_color = color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR);
                    if widget.rich_text {
                        let (tx, ty) = aligned_text_pos(
                            rect,
                            widget.padding_px,
                            layout.measured_text_px.0,
                            layout.measured_text_px.1,
                            widget.text_align,
                        );
                        push_cmd(
                            widget,
                            UiDrawShape::RichText {
                                x: tx,
                                y: ty,
                                bounds: rect,
                                spans: parse_rich_text(text).spans,
                                font_size_px: layout.font_size_px,
                                default_color,
                                align: widget.text_align,
                                clipped: layout.text_clipped,
                            },
                        );
                    } else {
                        emit_shaped_text_cmds(
                            widget,
                            rect,
                            widget.padding_px,
                            layout,
                            text,
                            default_color,
                            widget.text_align,
                            &mut push_cmd,
                        );
                    }
                }
            }
            UiWidgetKind::Bar => {
                let ratio_bp = compute_ratio_bp(widget, opts.data);
                let inner_w = rect.w.max(0) as u64;
                let fill_w = ((inner_w.saturating_mul(u64::from(ratio_bp))) / 10_000) as i32;
                let fill_rect = IntRect::new(rect.x, rect.y, fill_w, rect.h);
                let fg = color_or(widget.fg_hex.as_deref(), DEFAULT_BAR_FG);
                let bg = color_or(widget.bg_hex.as_deref(), DEFAULT_BAR_BG);
                let border = widget
                    .border_hex
                    .as_deref()
                    .and_then(|s| parse_hex_rgba8(s).ok())
                    .or(if widget.border_px > 0 {
                        Some(DEFAULT_BORDER_COLOR)
                    } else {
                        None
                    });
                push_cmd(
                    widget,
                    UiDrawShape::Bar {
                        rect,
                        fill_rect,
                        fg,
                        bg,
                        border,
                        border_px: widget.border_px,
                        ratio_bp,
                    },
                );
                if let Some(text) = &layout.resolved_text {
                    emit_shaped_text_cmds(
                        widget,
                        rect,
                        2,
                        layout,
                        text,
                        DEFAULT_TEXT_COLOR,
                        widget.text_align,
                        &mut push_cmd,
                    );
                }
            }
            UiWidgetKind::Icon => {
                let icon_id = widget.icon.clone().unwrap_or_default();
                let tint = color_or(widget.fg_hex.as_deref(), Rgba8::WHITE);
                push_cmd(
                    widget,
                    UiDrawShape::Icon {
                        rect,
                        icon_id,
                        tint,
                    },
                );
            }
            UiWidgetKind::Button => {
                let fill = color_or(widget.bg_hex.as_deref(), DEFAULT_BUTTON_BG);
                let border = if is_focused {
                    Some(color_or(widget.focus_hex.as_deref(), DEFAULT_FOCUS_COLOR))
                } else {
                    widget
                        .border_hex
                        .as_deref()
                        .and_then(|s| parse_hex_rgba8(s).ok())
                        .or(Some(DEFAULT_BORDER_COLOR))
                };
                push_cmd(
                    widget,
                    UiDrawShape::Panel {
                        rect,
                        fill,
                        border,
                        border_px: widget.border_px.max(1),
                        corner_radius_px: widget.corner_radius_px,
                        nine_slice_px: widget.nine_slice_px,
                        focused: is_focused,
                    },
                );
                if let Some(text) = &layout.resolved_text {
                    emit_shaped_text_cmds(
                        widget,
                        rect,
                        widget.padding_px,
                        layout,
                        text,
                        color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR),
                        UiTextAlign::Center,
                        &mut push_cmd,
                    );
                }
            }
            UiWidgetKind::ScrollView => {
                emit_scroll_view_commands(widget, layout, is_focused, &mut push_cmd);
            }
            UiWidgetKind::TextInput => {
                emit_text_input_commands(widget, layout, is_focused, &mut push_cmd);
            }
            UiWidgetKind::Slider => {
                emit_slider_commands(widget, layout, is_focused, opts.data, &mut push_cmd);
            }
            UiWidgetKind::SlotGrid => {
                let (cols, rows) = layout.grid_dims.unwrap_or((1, 1));
                let [sw, sh] = widget.slot_size_px.unwrap_or(DEFAULT_SLOT_SIZE_PX);
                let gap = widget.slot_gap_px.unwrap_or(DEFAULT_SLOT_GAP_PX) as i32;
                let pad = widget.padding_px.max(0);
                let bg = color_or(widget.bg_hex.as_deref(), DEFAULT_SLOT_BG);
                let border = widget
                    .border_hex
                    .as_deref()
                    .and_then(|s| parse_hex_rgba8(s).ok())
                    .or(Some(DEFAULT_BORDER_COLOR));
                let items = widget
                    .bind_items
                    .as_deref()
                    .and_then(|p| opts.data.and_then(|d| d.get_slot_items(p)));

                let mut slot_index: u32 = 0;
                for r in 0..rows {
                    for c in 0..cols {
                        let sx = rect.x.saturating_add(pad).saturating_add(
                            (c as i32).saturating_mul((sw as i32).saturating_add(gap)),
                        );
                        let sy = rect.y.saturating_add(pad).saturating_add(
                            (r as i32).saturating_mul((sh as i32).saturating_add(gap)),
                        );
                        let slot_rect = IntRect::new(sx, sy, sw as i32, sh as i32);
                        let item = items
                            .as_ref()
                            .and_then(|list| list.get(slot_index as usize))
                            .and_then(|entry| entry.as_ref());
                        let slot_focused =
                            is_focused && opts.focused_slot == Some(slot_index as usize);
                        push_cmd(
                            widget,
                            UiDrawShape::Slot {
                                rect: slot_rect,
                                slot_index,
                                item_id: item.map(|i| i.item_id.clone()),
                                count: item.and_then(|i| i.count),
                                bg,
                                border,
                                focused: slot_focused,
                            },
                        );
                        slot_index = slot_index.saturating_add(1);
                    }
                }
            }
        }
    }

    for (id, rect) in tween_rect_updates {
        if let Some(wl) = widgets_out.get_mut(&id) {
            wl.rect = rect;
        }
    }

    commands
}
