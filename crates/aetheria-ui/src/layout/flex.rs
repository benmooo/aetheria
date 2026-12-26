//! Two-phase integer flex row/column and CSS-style grid layout refinement.

use std::collections::BTreeMap;

use crate::schema::{UiAlignItems, UiContainerKind, UiJustifyContent, UiScreenSpec, UiWidgetDef};

use super::geometry::IntRect;
use super::types::UiWidgetLayout;
use super::widgets::update_text_clipped;

pub(super) fn apply_flex_or_grid_layout(
    spec: &UiScreenSpec,
    defs_by_id: &BTreeMap<&str, (usize, &UiWidgetDef)>,
    resolved_rects: &mut BTreeMap<String, IntRect>,
    widgets_out: &mut BTreeMap<String, UiWidgetLayout>,
) {
    // Collect direct children per container in deterministic `(decl_order, id)` order.
    let mut children_by_parent: BTreeMap<&str, Vec<(usize, &UiWidgetDef)>> = BTreeMap::new();
    for (idx, w) in spec.widget.iter().enumerate() {
        if let Some(pid) = w.parent.as_deref()
            && let Some((_, pdef)) = defs_by_id.get(pid)
            && matches!(
                pdef.container,
                Some(
                    UiContainerKind::FlexRow | UiContainerKind::FlexColumn | UiContainerKind::Grid
                )
            )
        {
            children_by_parent.entry(pid).or_default().push((idx, w));
        }
    }
    if children_by_parent.is_empty() {
        return;
    }

    // Solve containers top-down by ancestor depth so nested Flex/Grid containers compose cleanly.
    let max_d = spec.widget.len().saturating_add(1);
    let mut ordered_parents: Vec<(usize, &str)> = children_by_parent
        .keys()
        .map(|&pid| {
            let mut cur = pid;
            let mut depth = 0usize;
            while depth < max_d {
                let Some(&(_, def)) = defs_by_id.get(cur) else {
                    break;
                };
                let Some(next_pid) = def.parent.as_deref() else {
                    break;
                };
                cur = next_pid;
                depth += 1;
            }
            (depth, pid)
        })
        .collect();
    ordered_parents.sort();

    for (_, pid) in ordered_parents {
        let Some(&(_, pdef)) = defs_by_id.get(pid) else {
            continue;
        };
        let Some(outer) = resolved_rects.get(pid).copied() else {
            continue;
        };
        let inner = outer.inset_sides(pdef.effective_padding_sides());
        let mode = pdef.container.unwrap_or(UiContainerKind::Anchor);
        let justify = pdef.justify.unwrap_or(UiJustifyContent::Start);
        let align = pdef.align.unwrap_or(UiAlignItems::Start);

        let mut visible_children: Vec<(usize, &UiWidgetDef)> = children_by_parent
            .get(pid)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, cw)| widgets_out.get(&cw.id).is_some_and(|wl| wl.visible))
            .collect();
        visible_children.sort_by_key(|(idx, cw)| (*idx, cw.id.as_str()));

        let count = visible_children.len();
        if count == 0 {
            continue;
        }

        match mode {
            UiContainerKind::FlexRow | UiContainerKind::FlexColumn => {
                let is_row = mode == UiContainerKind::FlexRow;
                let base_gap = pdef.gap_px.max(0);
                let main_avail = if is_row { inner.w } else { inner.h }.max(0);
                let cross_avail = if is_row { inner.h } else { inner.w }.max(0);

                let mut base_sizes: Vec<(i32, i32)> = visible_children
                    .iter()
                    .map(|(_, cw)| {
                        let r = resolved_rects.get(&cw.id).copied().unwrap_or_default();
                        if is_row { (r.w, r.h) } else { (r.h, r.w) }
                    })
                    .collect();

                let total_gap = base_gap.saturating_mul((count.saturating_sub(1)) as i32);
                let total_base: i32 = base_sizes.iter().map(|(m, _)| (*m).max(0)).sum();
                let mut free_space = main_avail
                    .saturating_sub(total_base)
                    .saturating_sub(total_gap);

                // Distribute remaining main-axis space across children with flex_grow > 0.
                let total_grow: u64 = visible_children
                    .iter()
                    .map(|(_, cw)| u64::from(cw.flex_grow))
                    .sum();
                if free_space > 0 && total_grow > 0 {
                    let mut distributed = 0i32;
                    let mut grow_indices: Vec<usize> = visible_children
                        .iter()
                        .enumerate()
                        .filter(|(_, (_, cw))| cw.flex_grow > 0)
                        .map(|(i, _)| i)
                        .collect();
                    for &i in &grow_indices {
                        let weight = u64::from(visible_children[i].1.flex_grow);
                        let share = ((u64::from(free_space as u32).saturating_mul(weight))
                            / total_grow) as i32;
                        base_sizes[i].0 = base_sizes[i].0.saturating_add(share);
                        distributed = distributed.saturating_add(share);
                    }
                    let mut rem = free_space.saturating_sub(distributed);
                    grow_indices.sort_unstable();
                    for &i in &grow_indices {
                        if rem <= 0 {
                            break;
                        }
                        base_sizes[i].0 = base_sizes[i].0.saturating_add(1);
                        rem -= 1;
                    }
                    free_space = 0;
                }

                let (mut main_cursor, step_gap, extra_rem) = if free_space > 0 {
                    match justify {
                        UiJustifyContent::Start => (0, base_gap, 0),
                        UiJustifyContent::Center => (free_space / 2, base_gap, 0),
                        UiJustifyContent::End => (free_space, base_gap, 0),
                        UiJustifyContent::SpaceBetween if count > 1 => {
                            let slots = (count - 1) as i32;
                            (
                                0,
                                base_gap.saturating_add(free_space / slots),
                                free_space % slots,
                            )
                        }
                        UiJustifyContent::SpaceBetween => (0, base_gap, 0),
                        UiJustifyContent::SpaceAround => {
                            let slot = free_space / (count as i32);
                            let rem = free_space % (count as i32);
                            (slot / 2, base_gap.saturating_add(slot), rem)
                        }
                    }
                } else {
                    (0, base_gap, 0)
                };

                let mut rem_left = extra_rem;
                for (idx, (_, cw)) in visible_children.iter().enumerate() {
                    let (mut main_sz, mut cross_sz) = base_sizes[idx];
                    main_sz = main_sz.max(0);
                    cross_sz = match align {
                        UiAlignItems::Stretch => cross_avail,
                        _ => cross_sz.max(0),
                    };
                    let cross_off = match align {
                        UiAlignItems::Start | UiAlignItems::Stretch => 0,
                        UiAlignItems::Center => cross_avail.saturating_sub(cross_sz) / 2,
                        UiAlignItems::End => cross_avail.saturating_sub(cross_sz),
                    };
                    let new_rect = if is_row {
                        IntRect::new(
                            inner
                                .x
                                .saturating_add(main_cursor)
                                .saturating_add(cw.offset[0]),
                            inner
                                .y
                                .saturating_add(cross_off)
                                .saturating_add(cw.offset[1]),
                            main_sz,
                            cross_sz,
                        )
                    } else {
                        IntRect::new(
                            inner
                                .x
                                .saturating_add(cross_off)
                                .saturating_add(cw.offset[0]),
                            inner
                                .y
                                .saturating_add(main_cursor)
                                .saturating_add(cw.offset[1]),
                            cross_sz,
                            main_sz,
                        )
                    };
                    resolved_rects.insert(cw.id.clone(), new_rect);
                    if let Some(wl) = widgets_out.get_mut(&cw.id) {
                        wl.rect = new_rect;
                        update_text_clipped(cw, wl);
                    }
                    let bonus = if rem_left > 0 {
                        rem_left -= 1;
                        1
                    } else {
                        0
                    };
                    main_cursor = main_cursor
                        .saturating_add(main_sz)
                        .saturating_add(step_gap)
                        .saturating_add(bonus);
                }
            }
            UiContainerKind::Grid => {
                let cols = pdef
                    .grid_columns
                    .or(pdef.columns)
                    .unwrap_or(count as u32)
                    .max(1) as usize;
                let rows = pdef
                    .grid_rows
                    .or(pdef.rows)
                    .map(|r| r.max(1) as usize)
                    .unwrap_or_else(|| count.div_ceil(cols))
                    .max(1);
                let [col_gap, row_gap] = pdef
                    .grid_gap_px
                    .map(|[cg, rg]| [cg.max(0), rg.max(0)])
                    .unwrap_or([pdef.gap_px.max(0), pdef.gap_px.max(0)]);

                let total_col_gap = col_gap.saturating_mul((cols.saturating_sub(1)) as i32);
                let total_row_gap = row_gap.saturating_mul((rows.saturating_sub(1)) as i32);
                let avail_w = inner.w.saturating_sub(total_col_gap).max(0);
                let avail_h = inner.h.saturating_sub(total_row_gap).max(0);
                let base_cw = avail_w / (cols as i32);
                let rem_cw = avail_w % (cols as i32);
                let base_ch = avail_h / (rows as i32);
                let rem_ch = avail_h % (rows as i32);

                let mut col_x = vec![inner.x; cols];
                let mut col_w = vec![base_cw; cols];
                let mut cx = inner.x;
                for c in 0..cols {
                    let w = base_cw.saturating_add(i32::from((c as i32) < rem_cw));
                    col_x[c] = cx;
                    col_w[c] = w;
                    cx = cx.saturating_add(w).saturating_add(col_gap);
                }

                let mut row_y = vec![inner.y; rows];
                let mut row_h = vec![base_ch; rows];
                let mut ry = inner.y;
                for r in 0..rows {
                    let h = base_ch.saturating_add(i32::from((r as i32) < rem_ch));
                    row_y[r] = ry;
                    row_h[r] = h;
                    ry = ry.saturating_add(h).saturating_add(row_gap);
                }

                for (idx, (_, cw)) in visible_children.iter().enumerate() {
                    let r = idx / cols;
                    let c = idx % cols;
                    if r >= rows {
                        break;
                    }
                    let cell = IntRect::new(col_x[c], row_y[r], col_w[c], row_h[r]);
                    let old_rect = resolved_rects.get(&cw.id).copied().unwrap_or_default();
                    let w = if cw.size.is_some() {
                        old_rect.w.max(0)
                    } else if align == UiAlignItems::Stretch {
                        cell.w
                    } else {
                        old_rect.w.max(0).min(cell.w)
                    };
                    let h = if align == UiAlignItems::Stretch {
                        cell.h
                    } else {
                        old_rect.h.max(0).min(cell.h)
                    };
                    let ox = match justify {
                        UiJustifyContent::Start | UiJustifyContent::SpaceBetween => 0,
                        UiJustifyContent::Center | UiJustifyContent::SpaceAround => {
                            cell.w.saturating_sub(w) / 2
                        }
                        UiJustifyContent::End => cell.w.saturating_sub(w),
                    };
                    let oy = match align {
                        UiAlignItems::Start | UiAlignItems::Stretch => 0,
                        UiAlignItems::Center => cell.h.saturating_sub(h) / 2,
                        UiAlignItems::End => cell.h.saturating_sub(h),
                    };
                    let new_rect = IntRect::new(
                        cell.x.saturating_add(ox).saturating_add(cw.offset[0]),
                        cell.y.saturating_add(oy).saturating_add(cw.offset[1]),
                        w,
                        h,
                    );
                    resolved_rects.insert(cw.id.clone(), new_rect);
                    if let Some(wl) = widgets_out.get_mut(&cw.id) {
                        wl.rect = new_rect;
                        update_text_clipped(cw, wl);
                    }
                }
            }
            _ => {}
        }
    }
}
