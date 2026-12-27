//! Widget text resolution, sizing, anchoring, alignment, and binding helpers.

use aetheria_perception::Rgba8;

use crate::bindings::UiDataContext;
use crate::rich_text::parse_rich_text;
use crate::schema::{UiAnchor, UiTextAlign, UiWidgetDef, UiWidgetKind, parse_hex_rgba8};
use crate::shaping::TextShaper;

use super::geometry::{IntRect, measure_text_px_wrapped};
use super::types::{
    DEFAULT_BAR_SIZE, DEFAULT_BUTTON_MIN_HEIGHT, DEFAULT_ICON_SIZE, DEFAULT_PANEL_SIZE,
    DEFAULT_SCROLL_VIEW_SIZE, DEFAULT_SLIDER_SIZE, DEFAULT_SLOT_GAP_PX, DEFAULT_SLOT_SIZE_PX,
    DEFAULT_TEXT_INPUT_SIZE, LayoutOptions, UiWidgetLayout,
};

pub(super) fn anchor_position(
    parent: IntRect,
    size: [i32; 2],
    anchor: UiAnchor,
    offset: [i32; 2],
) -> (i32, i32) {
    let [ww, wh] = size;
    let [ox, oy] = offset;
    let x = match anchor {
        UiAnchor::TopLeft | UiAnchor::CenterLeft | UiAnchor::BottomLeft => parent.x,
        UiAnchor::TopCenter | UiAnchor::Center | UiAnchor::BottomCenter => {
            parent.x.saturating_add(parent.w.saturating_sub(ww) / 2)
        }
        UiAnchor::TopRight | UiAnchor::CenterRight | UiAnchor::BottomRight => {
            parent.x.saturating_add(parent.w.saturating_sub(ww))
        }
    };
    let y = match anchor {
        UiAnchor::TopLeft | UiAnchor::TopCenter | UiAnchor::TopRight => parent.y,
        UiAnchor::CenterLeft | UiAnchor::Center | UiAnchor::CenterRight => {
            parent.y.saturating_add(parent.h.saturating_sub(wh) / 2)
        }
        UiAnchor::BottomLeft | UiAnchor::BottomCenter | UiAnchor::BottomRight => {
            parent.y.saturating_add(parent.h.saturating_sub(wh))
        }
    };
    (x.saturating_add(ox), y.saturating_add(oy))
}

pub(super) fn resolve_widget_text(
    widget: &UiWidgetDef,
    opts: &LayoutOptions<'_>,
) -> Option<String> {
    if let Some(bind_path) = &widget.bind_text
        && let Some(data) = opts.data
        && let Some(val) = data.get_text(bind_path)
    {
        return Some(val);
    }
    let key = match widget.kind {
        UiWidgetKind::Label | UiWidgetKind::Button => {
            widget.text_key.as_deref().or(widget.label_key.as_deref())
        }
        _ => widget.label_key.as_deref().or(widget.text_key.as_deref()),
    };
    if let Some(k) = key {
        if let Some(locale) = opts.locale {
            return Some(locale.resolve(k, opts.fallback_locale).0);
        }
        if let Some(fb) = opts.fallback_locale {
            return Some(fb.resolve(k, None).0);
        }
        return Some(widget.text.clone().unwrap_or_else(|| k.to_string()));
    }
    if widget.kind == UiWidgetKind::TextInput && widget.text.as_deref().is_none_or(str::is_empty) {
        return widget.placeholder.clone();
    }
    widget.text.clone()
}

pub(super) fn measure_widget_text(
    widget: &UiWidgetDef,
    text: &str,
    font_size_px: u32,
) -> (u32, u32) {
    measure_widget_text_wrapped(widget, text, font_size_px, None)
}

pub(super) fn measure_widget_text_wrapped(
    widget: &UiWidgetDef,
    text: &str,
    font_size_px: u32,
    max_width_px: Option<u32>,
) -> (u32, u32) {
    if widget.rich_text {
        parse_rich_text(text).measure_px(font_size_px)
    } else if max_width_px.is_some() {
        let shaper = TextShaper::default();
        let dir = TextShaper::detect_direction(text);
        let shaped = shaper.shape(text, font_size_px, max_width_px, dir);
        (shaped.width_px, shaped.height_px)
    } else {
        measure_text_px_wrapped(text, font_size_px, None)
    }
}

pub(super) fn infer_widget_size(
    widget: &UiWidgetDef,
    resolved_text: Option<&str>,
    font_size_px: u32,
) -> [i32; 2] {
    if let Some(size) = widget.size {
        return size;
    }
    match widget.kind {
        UiWidgetKind::ScrollView => DEFAULT_SCROLL_VIEW_SIZE,
        UiWidgetKind::TextInput => DEFAULT_TEXT_INPUT_SIZE,
        UiWidgetKind::Slider => DEFAULT_SLIDER_SIZE,
        UiWidgetKind::Panel => DEFAULT_PANEL_SIZE,
        UiWidgetKind::Bar => DEFAULT_BAR_SIZE,
        UiWidgetKind::Icon => DEFAULT_ICON_SIZE,
        UiWidgetKind::Label => {
            let (tw, th) = resolved_text
                .map(|t| measure_widget_text(widget, t, font_size_px))
                .unwrap_or((0, font_size_px));
            let [pt, pr, pb, pl] = widget.effective_padding_sides();
            [
                (tw as i32).saturating_add(pl).saturating_add(pr),
                (th as i32).saturating_add(pt).saturating_add(pb),
            ]
        }
        UiWidgetKind::Button => {
            let (tw, th) = resolved_text
                .map(|t| measure_widget_text(widget, t, font_size_px))
                .unwrap_or((48, font_size_px));
            let pad_x = widget.padding_px.max(8).saturating_mul(2);
            let pad_y = widget.padding_px.max(4).saturating_mul(2);
            [
                (tw as i32).saturating_add(pad_x).max(64),
                (th as i32)
                    .saturating_add(pad_y)
                    .max(DEFAULT_BUTTON_MIN_HEIGHT),
            ]
        }
        UiWidgetKind::SlotGrid => {
            let cols = widget.columns.unwrap_or(1).max(1);
            let rows = widget.rows.unwrap_or(1).max(1);
            let [sw, sh] = widget.slot_size_px.unwrap_or(DEFAULT_SLOT_SIZE_PX);
            let gap = widget.slot_gap_px.unwrap_or(DEFAULT_SLOT_GAP_PX);
            let pad = widget.padding_px.max(0).saturating_mul(2);
            let w = cols
                .saturating_mul(sw)
                .saturating_add(cols.saturating_sub(1).saturating_mul(gap))
                as i32;
            let h = rows
                .saturating_mul(sh)
                .saturating_add(rows.saturating_sub(1).saturating_mul(gap))
                as i32;
            [w.saturating_add(pad), h.saturating_add(pad)]
        }
    }
}

pub(super) fn color_or(hex: Option<&str>, default: Rgba8) -> Rgba8 {
    hex.and_then(|s| parse_hex_rgba8(s).ok()).unwrap_or(default)
}

pub(super) fn aligned_text_pos(
    rect: IntRect,
    padding_px: i32,
    tw: u32,
    th: u32,
    align: UiTextAlign,
) -> (i32, i32) {
    let inner = rect.inset(padding_px.max(0));
    let x = match align {
        UiTextAlign::Left => inner.x,
        UiTextAlign::Center => inner
            .x
            .saturating_add(inner.w.saturating_sub(tw as i32) / 2),
        UiTextAlign::Right => inner.right().saturating_sub(tw as i32),
    };
    let y = inner
        .y
        .saturating_add(inner.h.saturating_sub(th as i32) / 2);
    (x, y)
}

pub(super) fn compute_ratio_bp(widget: &UiWidgetDef, data: Option<&UiDataContext>) -> u16 {
    let (Some(data), Some(val_path)) = (data, widget.bind_value.as_deref()) else {
        return 10_000;
    };
    let val = data.get_i64(val_path).unwrap_or(0).max(0) as u128;
    let max = widget
        .bind_max
        .as_deref()
        .and_then(|p| data.get_i64(p))
        .unwrap_or(10_000)
        .max(0) as u128;
    if max == 0 {
        return 0;
    }
    ((val.saturating_mul(10_000)) / max).min(10_000) as u16
}

pub(super) fn compute_visibility(
    widget: &UiWidgetDef,
    parent_visible: bool,
    data: Option<&UiDataContext>,
) -> bool {
    if !parent_visible || !widget.visible {
        return false;
    }
    if let (Some(data), Some(path)) = (data, widget.bind_visible.as_deref())
        && let Some(vis) = data.get_bool(path)
    {
        return vis;
    }
    true
}

pub(super) fn update_text_clipped(widget: &UiWidgetDef, wl: &mut UiWidgetLayout) {
    let text_avail = match widget.kind {
        UiWidgetKind::Label | UiWidgetKind::Button => {
            wl.rect.inset_sides(widget.effective_padding_sides())
        }
        _ => wl.rect,
    };
    if !widget.rich_text
        && widget.kind != UiWidgetKind::Bar
        && text_avail.w > 0
        && (widget.size.is_some() || wl.measured_text_px.0 as i32 > text_avail.w)
        && let Some(text) = wl.resolved_text.as_deref()
    {
        wl.measured_text_px =
            measure_widget_text_wrapped(widget, text, wl.font_size_px, Some(text_avail.w as u32));
    }
    wl.text_clipped = wl.resolved_text.is_some()
        && (wl.measured_text_px.0 as i32 > text_avail.w
            || (widget.kind != UiWidgetKind::Bar && wl.measured_text_px.1 as i32 > text_avail.h));
}
