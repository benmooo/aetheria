//! Deterministic keyboard and pointer event routing against solved [`UiLayout`] geometry.
//!
//! Focus tab-order matches [`UiFocusState`] canonical sorting `(tab_index, decl_order, id)` and
//! pointer hit-testing chooses the topmost visible, enabled widget by `(z_index, decl_order, id)`.
//! Arrow keys delegate directional focus movement to [`UiFocusState`], while text input and
//! slider routing uses the declarative widget fields stored in the [`UiScreenSpec`].

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;

mod types;

pub use types::{UiKey, UiKeyCode, UiKeyEvent, UiPointerEvent, UiRoutedEvent};

use crate::focus::{UiFocusEvent, UiFocusState, UiNavAction};
use crate::layout::{IntRect, UiLayout, UiWidgetLayout};
use crate::schema::{UiScreenSpec, UiWidgetDef, UiWidgetKind};

#[derive(Clone, Debug, Eq, PartialEq)]
struct PointerCapture {
    widget_id: String,
    button: u8,
}

/// Deterministic focus, keyboard, and pointer router bound to a screen spec and solved layout.
#[derive(Clone, Debug)]
pub struct UiEventRouter {
    spec: UiScreenSpec,
    focus: UiFocusState,
    tab_order: Vec<String>,
    hovered_id: Option<String>,
    capture: Option<PointerCapture>,
    scroll_offsets: BTreeMap<String, [i32; 2]>,
}

impl UiEventRouter {
    /// Creates a router seeded with initial focus from `spec` / `layout`.
    pub fn new(spec: &UiScreenSpec, layout: &UiLayout) -> Self {
        let focus = UiFocusState::initialize(spec, layout);
        let tab_order = compute_tab_order(layout);
        let mut scroll_offsets = BTreeMap::new();
        for widget in &spec.widget {
            if widget.kind == UiWidgetKind::ScrollView {
                let [x, y] = widget.scroll_offset.unwrap_or([0, 0]);
                scroll_offsets.insert(widget.id.clone(), [x.max(0), y.max(0)]);
            }
        }
        Self {
            spec: spec.clone(),
            focus,
            tab_order,
            hovered_id: None,
            capture: None,
            scroll_offsets,
        }
    }

    /// Canonical focus order of visible, enabled, focusable widgets.
    #[inline]
    pub fn tab_order(&self) -> &[String] {
        &self.tab_order
    }

    /// Currently focused widget ID.
    #[inline]
    pub fn focused_id(&self) -> Option<&str> {
        self.focus.focused_id.as_deref()
    }

    /// Currently focused slot index for a focused `SlotGrid`.
    #[inline]
    pub fn focused_slot(&self) -> Option<usize> {
        self.focus.focused_slot
    }

    /// Currently hovered widget ID.
    #[inline]
    pub fn hovered_id(&self) -> Option<&str> {
        self.hovered_id.as_deref()
    }

    /// Currently pointer-captured widget ID, if any.
    #[inline]
    pub fn captured_id(&self) -> Option<&str> {
        self.capture.as_ref().map(|c| c.widget_id.as_str())
    }

    /// Recomputes tab order from a newly solved layout and drops invalid focus.
    pub fn rebuild_tab_order(&mut self, layout: &UiLayout) {
        self.tab_order = compute_tab_order(layout);
        self.ensure_focus_valid(layout);
    }

    /// Routes one keyboard event deterministically.
    pub fn handle_key(&mut self, event: UiKeyEvent, layout: &UiLayout) -> Vec<UiRoutedEvent> {
        self.tab_order = compute_tab_order(layout);
        self.ensure_focus_valid(layout);
        let mut out = Vec::new();

        if event.key == UiKey::Tab {
            out.push(self.handle_tab(event.shift, layout));
            return out;
        }

        if let Some(action) = directional_action(event.key) {
            let routed = match self.focus.handle_action(action, layout) {
                UiFocusEvent::FocusChanged {
                    from,
                    to,
                    slot_index,
                } => UiRoutedEvent::FocusChanged {
                    from,
                    to,
                    slot_index,
                },
                UiFocusEvent::Unchanged { focused } => UiRoutedEvent::FocusUnchanged { focused },
                UiFocusEvent::Confirmed {
                    widget_id, action, ..
                } => UiRoutedEvent::Activated { widget_id, action },
                UiFocusEvent::Cancelled { focused } => UiRoutedEvent::Cancelled { focused },
            };
            out.push(routed);
            return out;
        }

        if event.key == UiKey::Escape {
            let focused = self.focus.focused_id.take();
            self.focus.focused_slot = None;
            self.capture = None;
            out.push(UiRoutedEvent::Cancelled { focused });
            return out;
        }

        if matches!(event.key, UiKey::Enter | UiKey::Space) {
            if let Some(id) = self.focus.focused_id.clone()
                && let Some(wl) = layout.widgets.get(&id)
                && wl.visible
                && wl.enabled
                && wl.focusable
            {
                out.push(UiRoutedEvent::Activated {
                    widget_id: id,
                    action: wl.action.clone(),
                });
            }
            return out;
        }

        let Some(id) = self.focus.focused_id.clone() else {
            return out;
        };
        let Some(wl) = layout.widgets.get(&id) else {
            return out;
        };
        if !(wl.visible && wl.enabled && wl.focusable) {
            return out;
        }
        match event.key {
            UiKey::Character(ch) => {
                if wl.kind == UiWidgetKind::TextInput {
                    out.push(UiRoutedEvent::TextInputChar { widget_id: id, ch });
                } else {
                    out.push(UiRoutedEvent::KeyDelivered {
                        widget_id: id,
                        key: event.key,
                    });
                }
            }
            UiKey::Backspace | UiKey::Delete | UiKey::Home | UiKey::End => {
                if wl.kind == UiWidgetKind::TextInput {
                    out.push(UiRoutedEvent::TextInputEdit {
                        widget_id: id,
                        key: event.key,
                    });
                } else {
                    out.push(UiRoutedEvent::KeyDelivered {
                        widget_id: id,
                        key: event.key,
                    });
                }
            }
            _ => {}
        }
        out
    }

    /// Routes one pointer event deterministically using solved widget rectangles.
    pub fn handle_pointer(
        &mut self,
        event: UiPointerEvent,
        layout: &UiLayout,
    ) -> Vec<UiRoutedEvent> {
        self.tab_order = compute_tab_order(layout);
        self.ensure_focus_valid(layout);
        let mut out = Vec::new();
        match event {
            UiPointerEvent::Move { x, y } => {
                let hit = hit_test(layout, x, y).map(|w| w.id.clone());
                if hit != self.hovered_id {
                    out.push(UiRoutedEvent::HoverChanged {
                        from: self.hovered_id.clone(),
                        to: hit.clone(),
                    });
                    self.hovered_id = hit;
                }
                if let Some(capture) = self.capture.clone()
                    && let Some(wl) = layout.widgets.get(&capture.widget_id)
                    && wl.kind == UiWidgetKind::Slider
                    && wl.visible
                    && wl.enabled
                    && let Some(def) = self.widget_def(&capture.widget_id)
                {
                    let (value, ratio) = slider_value(def, wl.rect, x);
                    out.push(UiRoutedEvent::ValueChanged {
                        widget_id: capture.widget_id,
                        value,
                        ratio,
                    });
                }
            }
            UiPointerEvent::Down { x, y, button } => {
                let hit = hit_test(layout, x, y)
                    .map(|w| (w.id.clone(), w.kind, w.focusable, w.rect, w.grid_dims));
                if let Some((id, kind, focusable, rect, grid_dims)) = hit {
                    if self.hovered_id.as_deref() != Some(id.as_str()) {
                        out.push(UiRoutedEvent::HoverChanged {
                            from: self.hovered_id.clone(),
                            to: Some(id.clone()),
                        });
                        self.hovered_id = Some(id.clone());
                    }
                    if focusable {
                        let from = self.focus.focused_id.clone();
                        if from.as_deref() != Some(id.as_str()) {
                            let slot = grid_dims.map(|_| 0);
                            self.focus.focused_id = Some(id.clone());
                            self.focus.focused_slot = slot;
                            out.push(UiRoutedEvent::FocusChanged {
                                from,
                                to: id.clone(),
                                slot_index: slot.map(|i| i as u32),
                            });
                        }
                    }
                    self.capture = Some(PointerCapture {
                        widget_id: id.clone(),
                        button,
                    });
                    out.push(UiRoutedEvent::PointerDown {
                        widget_id: id.clone(),
                        button,
                    });
                    if kind == UiWidgetKind::Slider
                        && let Some(def) = self.widget_def(&id)
                    {
                        let (value, ratio) = slider_value(def, rect, x);
                        out.push(UiRoutedEvent::ValueChanged {
                            widget_id: id,
                            value,
                            ratio,
                        });
                    }
                } else {
                    self.capture = None;
                    if let Some(from) = self.focus.focused_id.take() {
                        self.focus.focused_slot = None;
                        out.push(UiRoutedEvent::FocusCleared { from });
                    }
                }
            }
            UiPointerEvent::Up { x, y, button: _ } => {
                let hit = hit_test(layout, x, y).map(|w| w.id.clone());
                if let Some(capture) = self.capture.take() {
                    if hit.as_deref() == Some(capture.widget_id.as_str()) {
                        let action = layout
                            .widgets
                            .get(&capture.widget_id)
                            .and_then(|w| w.action.clone());
                        out.push(UiRoutedEvent::Clicked {
                            widget_id: capture.widget_id.clone(),
                            action,
                        });
                    }
                    out.push(UiRoutedEvent::PointerUp {
                        widget_id: Some(capture.widget_id),
                    });
                } else {
                    out.push(UiRoutedEvent::PointerUp { widget_id: None });
                }
            }
            UiPointerEvent::Wheel {
                x,
                y,
                delta_x,
                delta_y,
            } => {
                let target = hit_test(layout, x, y).map(|w| (w.id.clone(), w.kind, w.rect));
                if let Some((id, kind, rect)) = target
                    && kind == UiWidgetKind::ScrollView
                {
                    let (initial_offset, content_size) = match self.widget_def(&id) {
                        Some(def) => (def.scroll_offset.unwrap_or([0, 0]), def.content_size),
                        None => ([0, 0], None),
                    };
                    let [content_w, content_h] = content_size.unwrap_or([0, 0]);
                    let max_x = i32::try_from(content_w)
                        .unwrap_or(i32::MAX)
                        .saturating_sub(rect.w.max(0))
                        .max(0);
                    let max_y = i32::try_from(content_h)
                        .unwrap_or(i32::MAX)
                        .saturating_sub(rect.h.max(0))
                        .max(0);
                    let offset = self
                        .scroll_offsets
                        .entry(id.clone())
                        .or_insert([initial_offset[0].max(0), initial_offset[1].max(0)]);
                    offset[0] = offset[0].saturating_add(delta_x).clamp(0, max_x);
                    offset[1] = offset[1].saturating_add(delta_y).clamp(0, max_y);
                    out.push(UiRoutedEvent::Scrolled {
                        widget_id: id,
                        delta_x,
                        delta_y,
                        offset_x: offset[0],
                        offset_y: offset[1],
                    });
                }
            }
            UiPointerEvent::Leave => {
                if let Some(from) = self.hovered_id.take() {
                    out.push(UiRoutedEvent::HoverChanged {
                        from: Some(from),
                        to: None,
                    });
                }
            }
        }
        out
    }

    fn handle_tab(&mut self, shift: bool, layout: &UiLayout) -> UiRoutedEvent {
        let from = self.focus.focused_id.clone();
        if self.tab_order.is_empty() {
            self.focus.focused_id = None;
            self.focus.focused_slot = None;
            return UiRoutedEvent::FocusUnchanged { focused: None };
        }
        let current_idx = from
            .as_deref()
            .and_then(|id| self.tab_order.iter().position(|c| c == id));
        let len = self.tab_order.len();
        let next_idx = match current_idx {
            Some(idx) if shift => (idx + len - 1) % len,
            Some(idx) => (idx + 1) % len,
            None if shift => len - 1,
            None => 0,
        };
        let target_id = self.tab_order[next_idx].clone();
        if from.as_deref() == Some(target_id.as_str()) {
            return UiRoutedEvent::FocusUnchanged {
                focused: Some(target_id),
            };
        }
        let slot = layout
            .widgets
            .get(&target_id)
            .and_then(|w| w.grid_dims.map(|_| 0));
        self.focus.focused_id = Some(target_id.clone());
        self.focus.focused_slot = slot;
        UiRoutedEvent::FocusChanged {
            from,
            to: target_id,
            slot_index: slot.map(|i| i as u32),
        }
    }

    fn ensure_focus_valid(&mut self, layout: &UiLayout) {
        if let Some(id) = self.focus.focused_id.as_deref() {
            let valid = layout
                .widgets
                .get(id)
                .is_some_and(|w| w.visible && w.enabled && w.focusable);
            if !valid {
                self.focus.focused_id = None;
                self.focus.focused_slot = None;
            }
        }
    }

    fn widget_def(&self, id: &str) -> Option<&UiWidgetDef> {
        self.spec.widget.iter().find(|w| w.id == id)
    }
}

/// Computes canonical focus order for all visible, enabled, focusable widgets.
pub fn compute_tab_order(layout: &UiLayout) -> Vec<String> {
    let mut candidates: Vec<&UiWidgetLayout> = layout
        .widgets
        .values()
        .filter(|w| w.visible && w.enabled && w.focusable)
        .collect();
    candidates.sort_by_key(|w| (w.tab_index.unwrap_or(i32::MAX), w.decl_order, w.id.as_str()));
    candidates.into_iter().map(|w| w.id.clone()).collect()
}

fn directional_action(key: UiKey) -> Option<UiNavAction> {
    match key {
        UiKey::ArrowUp => Some(UiNavAction::NavUp),
        UiKey::ArrowDown => Some(UiNavAction::NavDown),
        UiKey::ArrowLeft => Some(UiNavAction::NavLeft),
        UiKey::ArrowRight => Some(UiNavAction::NavRight),
        _ => None,
    }
}

fn point_in_rect(rect: IntRect, x: i32, y: i32) -> bool {
    rect.w > 0 && rect.h > 0 && x >= rect.x && y >= rect.y && x < rect.right() && y < rect.bottom()
}

fn hit_test(layout: &UiLayout, x: i32, y: i32) -> Option<&UiWidgetLayout> {
    layout
        .widgets
        .values()
        .filter(|w| w.visible && w.enabled && point_in_rect(w.rect, x, y))
        .max_by(|a, b| {
            (a.z_index, a.decl_order, a.id.as_str()).cmp(&(b.z_index, b.decl_order, b.id.as_str()))
        })
}

fn slider_value(def: &UiWidgetDef, rect: IntRect, x: i32) -> (f32, f32) {
    let min = def.min_value.filter(|v| v.is_finite()).unwrap_or(0.0);
    let max_raw = def.max_value.filter(|v| v.is_finite()).unwrap_or(100.0);
    let max = if max_raw > min { max_raw } else { min + 1.0 };
    let ratio = if rect.w > 0 {
        ((i64::from(x) - i64::from(rect.x)) as f32 / rect.w as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut value = min + ratio * (max - min);
    if let Some(step) = def.step.filter(|s| s.is_finite() && *s > 0.0) {
        let steps = ((value - min) / step).round();
        value = min + steps * step;
    }
    let value = value.clamp(min, max);
    let ratio = ((value - min) / (max - min)).clamp(0.0, 1.0);
    (canonicalize_f32(value), canonicalize_f32(ratio))
}
