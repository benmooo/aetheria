//! Draw-command emission for `ScrollView`, `TextInput`, and `Slider` widgets.

use crate::bindings::UiDataContext;
use crate::schema::{UiTextAlign, UiWidgetDef};

use super::emit::emit_shaped_text_cmds;
use super::geometry::IntRect;
use super::types::{
    DEFAULT_BAR_BG, DEFAULT_BAR_FG, DEFAULT_BORDER_COLOR, DEFAULT_BUTTON_BG, DEFAULT_FOCUS_COLOR,
    DEFAULT_PANEL_BG, DEFAULT_TEXT_COLOR, UiDrawShape, UiWidgetLayout,
};
use super::widgets::{color_or, compute_ratio_bp};

fn frame_border(widget: &UiWidgetDef, focused: bool) -> Option<aetheria_perception::Rgba8> {
    if focused {
        Some(color_or(widget.focus_hex.as_deref(), DEFAULT_FOCUS_COLOR))
    } else {
        widget
            .border_hex
            .as_deref()
            .and_then(|s| crate::schema::parse_hex_rgba8(s).ok())
            .or(Some(DEFAULT_BORDER_COLOR))
    }
}

pub(super) fn emit_scroll_view_commands(
    widget: &UiWidgetDef,
    layout: &UiWidgetLayout,
    is_focused: bool,
    push_cmd: &mut impl FnMut(&UiWidgetDef, UiDrawShape),
) {
    let rect = layout.rect;
    let fill = color_or(widget.bg_hex.as_deref(), DEFAULT_PANEL_BG);
    push_cmd(
        widget,
        UiDrawShape::Panel {
            rect,
            fill,
            border: frame_border(widget, is_focused),
            border_px: widget.border_px.max(1),
            corner_radius_px: widget.corner_radius_px,
            nine_slice_px: widget.nine_slice_px,
            focused: is_focused,
        },
    );

    let padding = widget.padding_px.max(2);
    let viewport = rect.inset(padding);
    if viewport.is_non_empty() {
        let content = widget.content_size.unwrap_or([viewport.w.max(0) as u32, 0]);
        let content_w = i32::try_from(content[0]).unwrap_or(i32::MAX).max(1);
        let content_h = i32::try_from(content[1]).unwrap_or(i32::MAX).max(1);
        let [scroll_x, scroll_y] = widget.scroll_offset.unwrap_or([0, 0]);
        let max_x = content_w.saturating_sub(viewport.w).max(0);
        let max_y = content_h.saturating_sub(viewport.h).max(0);
        let offset_x = scroll_x.clamp(0, max_x);
        let offset_y = scroll_y.clamp(0, max_y);
        let inner = IntRect::new(
            viewport.x.saturating_sub(offset_x),
            viewport.y.saturating_sub(offset_y),
            viewport.w,
            viewport.h,
        );
        push_cmd(
            widget,
            UiDrawShape::Panel {
                rect: inner,
                fill: DEFAULT_BUTTON_BG,
                border: Some(DEFAULT_BORDER_COLOR),
                border_px: 1,
                corner_radius_px: widget.corner_radius_px.min(4),
                nine_slice_px: None,
                focused: false,
            },
        );
    }

    if let Some(text) = layout.resolved_text.as_deref() {
        emit_shaped_text_cmds(
            widget,
            rect,
            padding,
            layout,
            text,
            color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR),
            widget.text_align,
            push_cmd,
        );
    }
}

pub(super) fn emit_text_input_commands(
    widget: &UiWidgetDef,
    layout: &UiWidgetLayout,
    is_focused: bool,
    push_cmd: &mut impl FnMut(&UiWidgetDef, UiDrawShape),
) {
    let rect = layout.rect;
    let fill = color_or(widget.bg_hex.as_deref(), DEFAULT_BUTTON_BG);
    push_cmd(
        widget,
        UiDrawShape::Panel {
            rect,
            fill,
            border: frame_border(widget, is_focused),
            border_px: widget.border_px.max(1),
            corner_radius_px: widget.corner_radius_px,
            nine_slice_px: widget.nine_slice_px,
            focused: is_focused,
        },
    );

    if let Some(text) = layout.resolved_text.as_deref() {
        let text_color = if text == widget.placeholder.as_deref().unwrap_or("") {
            DEFAULT_TEXT_COLOR.with_alpha(160)
        } else {
            color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR)
        };
        emit_shaped_text_cmds(
            widget,
            rect,
            widget.padding_px.max(4),
            layout,
            text,
            text_color,
            widget.text_align,
            push_cmd,
        );
    }

    if is_focused && rect.h > 8 {
        let caret_x = rect
            .x
            .saturating_add(widget.padding_px.max(4))
            .saturating_add(layout.measured_text_px.0.min(rect.w.max(1) as u32) as i32);
        let caret = IntRect::new(
            caret_x.min(rect.right().saturating_sub(1)),
            rect.y.saturating_add(4),
            1,
            rect.h.saturating_sub(8),
        );
        push_cmd(
            widget,
            UiDrawShape::Panel {
                rect: caret,
                fill: color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR),
                border: None,
                border_px: 0,
                corner_radius_px: 0,
                nine_slice_px: None,
                focused: false,
            },
        );
    }
}

fn slider_ratio_bp(widget: &UiWidgetDef, data: Option<&UiDataContext>) -> u16 {
    if widget.bind_value.is_some() {
        return compute_ratio_bp(widget, data);
    }
    let min = widget.min_value.filter(|v| v.is_finite()).unwrap_or(0.0);
    let max = widget.max_value.filter(|v| v.is_finite()).unwrap_or(100.0);
    let value = widget.value.filter(|v| v.is_finite()).unwrap_or(min);
    if max <= min {
        return 0;
    }
    let ratio = ((value - min) / (max - min)).clamp(0.0, 1.0);
    (ratio * 10_000.0).round().clamp(0.0, 10_000.0) as u16
}

pub(super) fn emit_slider_commands(
    widget: &UiWidgetDef,
    layout: &UiWidgetLayout,
    is_focused: bool,
    data: Option<&UiDataContext>,
    push_cmd: &mut impl FnMut(&UiWidgetDef, UiDrawShape),
) {
    let rect = layout.rect;
    let ratio_bp = slider_ratio_bp(widget, data);
    let inner_w = rect.w.max(0) as u64;
    let fill_w = ((inner_w.saturating_mul(u64::from(ratio_bp))) / 10_000) as i32;
    let fill_rect = IntRect::new(rect.x, rect.y, fill_w, rect.h);
    let fg = color_or(widget.fg_hex.as_deref(), DEFAULT_BAR_FG);
    let bg = color_or(widget.bg_hex.as_deref(), DEFAULT_BAR_BG);
    let border = widget
        .border_hex
        .as_deref()
        .and_then(|s| crate::schema::parse_hex_rgba8(s).ok())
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

    let track_w = rect.w.max(1);
    let thumb_w = 8i32.min(track_w);
    let travel = track_w.saturating_sub(thumb_w);
    let thumb_x = rect
        .x
        .saturating_add((travel.saturating_mul(i32::from(ratio_bp))) / 10_000);
    let thumb = IntRect::new(
        thumb_x,
        rect.y.saturating_sub(2),
        thumb_w,
        rect.h.saturating_add(4).max(4),
    );
    push_cmd(
        widget,
        UiDrawShape::Panel {
            rect: thumb,
            fill: color_or(widget.fg_hex.as_deref(), DEFAULT_FOCUS_COLOR),
            border: Some(if is_focused {
                color_or(widget.focus_hex.as_deref(), DEFAULT_FOCUS_COLOR)
            } else {
                DEFAULT_BORDER_COLOR
            }),
            border_px: 1,
            corner_radius_px: widget.corner_radius_px.min(4),
            nine_slice_px: None,
            focused: is_focused,
        },
    );

    if let Some(text) = layout.resolved_text.as_deref() {
        emit_shaped_text_cmds(
            widget,
            rect,
            2,
            layout,
            text,
            DEFAULT_TEXT_COLOR,
            UiTextAlign::Center,
            push_cmd,
        );
    }
}
