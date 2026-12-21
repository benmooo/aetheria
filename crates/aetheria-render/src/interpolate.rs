//! Read-only visual snapshot interpolation over immutable [`DrawList`] pairs.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use aetheria_math::canonicalize_f32;
use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, RectF32};

/// Key used to match primitives between consecutive [`DrawList`] snapshots.
type MatchKey = (DrawLayer, i32, EntityId, u8);

/// Purely visual interpolation between two immutable [`DrawList`] snapshots.
///
/// Clamps `alpha` into `[0.0, 1.0]` (non-finite `alpha` defaults to `1.0`) and
/// smoothly interpolates matched entity primitives and viewport bounds without
/// modifying either input or any simulation state.
#[must_use]
pub fn interpolate_draw_lists(prev: &DrawList, curr: &DrawList, alpha: f32) -> DrawList {
    let t = clamp_alpha(alpha);

    let viewport = lerp_rect(prev.viewport, curr.viewport, t);

    let mut prev_buckets: BTreeMap<MatchKey, Vec<&DrawCmd>> = BTreeMap::new();
    for cmd in &prev.commands {
        if let Some(entity_id) = cmd.entity_id {
            prev_buckets
                .entry((
                    cmd.layer,
                    cmd.z_order,
                    entity_id,
                    shape_kind_tag(&cmd.shape),
                ))
                .or_default()
                .push(cmd);
        }
    }

    let mut cursors: BTreeMap<MatchKey, usize> = BTreeMap::new();
    let mut commands = Vec::with_capacity(curr.commands.len());

    for cmd in &curr.commands {
        let shape = if let Some(entity_id) = cmd.entity_id {
            let key = (
                cmd.layer,
                cmd.z_order,
                entity_id,
                shape_kind_tag(&cmd.shape),
            );
            let cursor = cursors.entry(key).or_insert(0);
            let matched_prev = prev_buckets
                .get(&key)
                .and_then(|list| list.get(*cursor))
                .copied();
            *cursor += 1;
            if let Some(prev_cmd) = matched_prev {
                lerp_shape(&prev_cmd.shape, &cmd.shape, t)
            } else {
                cmd.shape.clone()
            }
        } else {
            cmd.shape.clone()
        };

        commands.push(DrawCmd {
            layer: cmd.layer,
            z_order: cmd.z_order,
            entity_id: cmd.entity_id,
            seq: cmd.seq,
            shape,
        });
    }

    commands.sort_by_key(DrawCmd::sort_key);

    DrawList {
        viewport,
        background: curr.background,
        commands,
        legend: curr.legend.clone(),
    }
}

#[inline]
fn clamp_alpha(alpha: f32) -> f32 {
    if !alpha.is_finite() {
        return 1.0;
    }
    canonicalize_f32(alpha.clamp(0.0, 1.0))
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    canonicalize_f32(a + (b - a) * t)
}

#[inline]
fn lerp_rect(a: RectF32, b: RectF32, t: f32) -> RectF32 {
    RectF32::new(
        lerp_f32(a.x, b.x, t),
        lerp_f32(a.y, b.y, t),
        lerp_f32(a.w, b.w, t),
        lerp_f32(a.h, b.h, t),
    )
}

#[inline]
const fn shape_kind_tag(shape: &DrawShape) -> u8 {
    match shape {
        DrawShape::FillRect { .. } => 0,
        DrawShape::StrokeRect { .. } => 1,
        DrawShape::FillCircle { .. } => 2,
        DrawShape::StrokeCircle { .. } => 3,
        DrawShape::Line { .. } => 4,
        DrawShape::Arrow { .. } => 5,
        DrawShape::Label { .. } => 6,
    }
}

fn lerp_shape(prev: &DrawShape, curr: &DrawShape, t: f32) -> DrawShape {
    match (prev, curr) {
        (DrawShape::FillRect { rect: a, .. }, DrawShape::FillRect { rect: b, color }) => {
            DrawShape::FillRect {
                rect: lerp_rect(*a, *b, t),
                color: *color,
            }
        }
        (
            DrawShape::StrokeRect { rect: a, .. },
            DrawShape::StrokeRect {
                rect: b,
                color,
                width,
            },
        ) => DrawShape::StrokeRect {
            rect: lerp_rect(*a, *b, t),
            color: *color,
            width: *width,
        },
        (
            DrawShape::FillCircle {
                cx: ax,
                cy: ay,
                radius: ar,
                ..
            },
            DrawShape::FillCircle {
                cx: bx,
                cy: by,
                radius: br,
                color,
            },
        ) => DrawShape::FillCircle {
            cx: lerp_f32(*ax, *bx, t),
            cy: lerp_f32(*ay, *by, t),
            radius: lerp_f32(*ar, *br, t),
            color: *color,
        },
        (
            DrawShape::StrokeCircle {
                cx: ax,
                cy: ay,
                radius: ar,
                ..
            },
            DrawShape::StrokeCircle {
                cx: bx,
                cy: by,
                radius: br,
                color,
                width,
            },
        ) => DrawShape::StrokeCircle {
            cx: lerp_f32(*ax, *bx, t),
            cy: lerp_f32(*ay, *by, t),
            radius: lerp_f32(*ar, *br, t),
            color: *color,
            width: *width,
        },
        (
            DrawShape::Line {
                x0: ax0,
                y0: ay0,
                x1: ax1,
                y1: ay1,
                ..
            },
            DrawShape::Line {
                x0: bx0,
                y0: by0,
                x1: bx1,
                y1: by1,
                color,
                width,
            },
        ) => DrawShape::Line {
            x0: lerp_f32(*ax0, *bx0, t),
            y0: lerp_f32(*ay0, *by0, t),
            x1: lerp_f32(*ax1, *bx1, t),
            y1: lerp_f32(*ay1, *by1, t),
            color: *color,
            width: *width,
        },
        (
            DrawShape::Arrow {
                x0: ax0,
                y0: ay0,
                x1: ax1,
                y1: ay1,
                ..
            },
            DrawShape::Arrow {
                x0: bx0,
                y0: by0,
                x1: bx1,
                y1: by1,
                color,
                width,
            },
        ) => DrawShape::Arrow {
            x0: lerp_f32(*ax0, *bx0, t),
            y0: lerp_f32(*ay0, *by0, t),
            x1: lerp_f32(*ax1, *bx1, t),
            y1: lerp_f32(*ay1, *by1, t),
            color: *color,
            width: *width,
        },
        (
            DrawShape::Label { x: ax, y: ay, .. },
            DrawShape::Label {
                x: bx,
                y: by,
                text,
                color,
                bg,
            },
        ) => DrawShape::Label {
            x: lerp_f32(*ax, *bx, t),
            y: lerp_f32(*ay, *by, t),
            text: text.clone(),
            color: *color,
            bg: *bg,
        },
        _ => curr.clone(),
    }
}
