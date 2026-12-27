//! Top-level deterministic UI layout solver entrypoints.

use std::collections::BTreeMap;

use crate::schema::{UiContainerKind, UiScreenSpec, UiWidgetDef, UiWidgetKind};

use super::emit::emit_widget_commands;
use super::flex::apply_flex_or_grid_layout;
use super::geometry::IntRect;
use super::types::{DEFAULT_FONT_SIZE_PX, LayoutOptions, UiLayout, UiWidgetLayout};
use super::widgets::{
    anchor_position, compute_visibility, infer_widget_size, measure_widget_text_wrapped,
    resolve_widget_text,
};

/// Deterministically solves widget rectangles and emits backend-agnostic [`UiDrawCmd`]s.
pub fn solve_layout(
    spec: &UiScreenSpec,
    viewport_w: u32,
    viewport_h: u32,
    opts: LayoutOptions<'_>,
) -> UiLayout {
    solve_layout_inner(spec, viewport_w, viewport_h, opts, None)
}

/// Deterministically solves widget rectangles and applies tick-based `tweens` evaluated at
/// `elapsed_ticks` past screen open.
pub fn solve_layout_at_tick(
    spec: &UiScreenSpec,
    viewport_w: u32,
    viewport_h: u32,
    opts: LayoutOptions<'_>,
    elapsed_ticks: u64,
) -> UiLayout {
    solve_layout_inner(spec, viewport_w, viewport_h, opts, Some(elapsed_ticks))
}

fn solve_layout_inner(
    spec: &UiScreenSpec,
    viewport_w: u32,
    viewport_h: u32,
    opts: LayoutOptions<'_>,
    elapsed_ticks: Option<u64>,
) -> UiLayout {
    let viewport = IntRect::new(0, 0, viewport_w as i32, viewport_h as i32);
    let safe_rect = viewport.inset(spec.screen.safe_margin_px.max(0));

    let mut defs_by_id: BTreeMap<&str, (usize, &UiWidgetDef)> = BTreeMap::new();
    for (idx, w) in spec.widget.iter().enumerate() {
        defs_by_id.entry(w.id.as_str()).or_insert((idx, w));
    }

    // Track row/column sequential flow cursor per parent container.
    let mut flow_cursors: BTreeMap<&str, (i32, i32)> = BTreeMap::new();
    let mut resolved_rects: BTreeMap<String, IntRect> = BTreeMap::new();
    let mut resolved_vis: BTreeMap<String, bool> = BTreeMap::new();
    let mut widgets_out: BTreeMap<String, UiWidgetLayout> = BTreeMap::new();

    // First resolve root widgets, then nested children in passes to guarantee parent-before-child
    // regardless of declaration order (bounded by widget count to guard against cycles).
    let mut pending: Vec<(usize, &UiWidgetDef)> = spec.widget.iter().enumerate().collect();
    let max_passes = pending.len().saturating_add(1);
    for _pass in 0..max_passes {
        if pending.is_empty() {
            break;
        }
        let mut next_pending = Vec::new();
        let mut progressed = false;

        for (decl_order, widget) in pending {
            let parent_ready = match widget.parent.as_deref() {
                None => true,
                Some(pid) => resolved_rects.contains_key(pid) || !defs_by_id.contains_key(pid),
            };
            if !parent_ready && _pass + 1 < max_passes {
                next_pending.push((decl_order, widget));
                continue;
            }
            progressed = true;

            let font_size_px = widget.font_size_px.unwrap_or(DEFAULT_FONT_SIZE_PX).max(1);
            let resolved_text = resolve_widget_text(widget, &opts);
            let size = infer_widget_size(widget, resolved_text.as_deref(), font_size_px);

            let (parent_rect, parent_container, parent_gap, parent_vis, parent_key) =
                match widget.parent.as_deref().and_then(|pid| {
                    let pr = resolved_rects.get(pid)?;
                    let (_, pdef) = defs_by_id.get(pid)?;
                    let pv = resolved_vis.get(pid).copied().unwrap_or(true);
                    Some((
                        pr.inset_sides(pdef.effective_padding_sides()),
                        pdef.container.unwrap_or(UiContainerKind::Anchor),
                        pdef.gap_px.max(0),
                        pv,
                        pdef.id.as_str(),
                    ))
                }) {
                    Some(tuple) => tuple,
                    None => (viewport, UiContainerKind::Anchor, 0, true, ""),
                };

            let (x, y) = if !parent_key.is_empty()
                && matches!(
                    parent_container,
                    UiContainerKind::Row | UiContainerKind::Column
                ) {
                let cursor = flow_cursors
                    .entry(parent_key)
                    .or_insert((parent_rect.x, parent_rect.y));
                let pos = (
                    cursor.0.saturating_add(widget.offset[0]),
                    cursor.1.saturating_add(widget.offset[1]),
                );
                match parent_container {
                    UiContainerKind::Row => {
                        cursor.0 = cursor.0.saturating_add(size[0]).saturating_add(parent_gap);
                    }
                    UiContainerKind::Column => {
                        cursor.1 = cursor.1.saturating_add(size[1]).saturating_add(parent_gap);
                    }
                    _ => {}
                }
                pos
            } else {
                anchor_position(parent_rect, size, widget.anchor, widget.offset)
            };

            let rect = IntRect::new(x, y, size[0], size[1]);
            let visible = compute_visibility(widget, parent_vis, opts.data);
            let text_avail = match widget.kind {
                UiWidgetKind::Label | UiWidgetKind::Button => {
                    rect.inset_sides(widget.effective_padding_sides())
                }
                _ => rect,
            };
            let wrap_max_w = if !widget.rich_text
                && widget.kind != UiWidgetKind::Bar
                && widget.size.is_some()
                && text_avail.w > 0
            {
                Some(text_avail.w as u32)
            } else {
                None
            };
            let measured_text_px = resolved_text
                .as_deref()
                .map(|t| measure_widget_text_wrapped(widget, t, font_size_px, wrap_max_w))
                .unwrap_or((0, 0));
            let text_clipped = resolved_text.is_some()
                && (measured_text_px.0 as i32 > text_avail.w
                    || (widget.kind != UiWidgetKind::Bar
                        && measured_text_px.1 as i32 > text_avail.h));

            let grid_dims = if widget.kind == UiWidgetKind::SlotGrid {
                Some((
                    widget.columns.unwrap_or(1).max(1),
                    widget.rows.unwrap_or(1).max(1),
                ))
            } else {
                None
            };

            resolved_rects.insert(widget.id.clone(), rect);
            resolved_vis.insert(widget.id.clone(), visible);
            widgets_out.insert(
                widget.id.clone(),
                UiWidgetLayout {
                    id: widget.id.clone(),
                    kind: widget.kind,
                    rect,
                    visible,
                    enabled: widget.enabled,
                    focusable: widget.is_focusable(),
                    tab_index: widget.tab_index,
                    action: widget.action.clone(),
                    nav: widget.nav.clone(),
                    resolved_text,
                    font_size_px,
                    measured_text_px,
                    text_clipped,
                    grid_dims,
                    z_index: widget.z_index,
                    decl_order,
                },
            );
        }

        pending = next_pending;
        if !progressed {
            // Cyclic parent reference: remaining items are placed on the next final pass.
            continue;
        }
    }

    // Two-phase layout refinement for FlexRow, FlexColumn, and Grid containers.
    apply_flex_or_grid_layout(spec, &defs_by_id, &mut resolved_rects, &mut widgets_out);

    let commands = emit_widget_commands(spec, &opts, elapsed_ticks, &mut widgets_out);

    UiLayout {
        screen_id: spec.screen.id.clone(),
        layer: spec.screen.layer,
        viewport,
        safe_rect,
        widgets: widgets_out,
        commands,
    }
}
