//! Keyboard & gamepad focus navigation graph (ADR-0009 §5).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::layout::{UiLayout, UiWidgetLayout};
use crate::schema::UiScreenSpec;

/// Abstract directional / activation input consumed by [`UiFocusState`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiNavAction {
    /// Move focus upward.
    NavUp,
    /// Move focus downward.
    NavDown,
    /// Move focus left.
    NavLeft,
    /// Move focus right.
    NavRight,
    /// Activate the focused widget or slot.
    Confirm,
    /// Cancel / back out of the current screen.
    Cancel,
}

/// Event emitted when processing a [`UiNavAction`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum UiFocusEvent {
    /// Focus moved to a different widget or slot.
    FocusChanged {
        /// Previously focused widget ID (if any).
        from: Option<String>,
        /// Newly focused widget ID.
        to: String,
        /// Newly focused slot index when `to` is a `SlotGrid`.
        slot_index: Option<u32>,
    },
    /// No valid neighbor existed in the requested direction.
    Unchanged {
        /// Currently focused widget ID (if any).
        focused: Option<String>,
    },
    /// Focused widget was activated via [`UiNavAction::Confirm`].
    Confirmed {
        /// Activated widget ID.
        widget_id: String,
        /// Optional logical action string declared on the widget.
        action: Option<String>,
        /// Activated slot index when `widget_id` is a `SlotGrid`.
        slot_index: Option<u32>,
    },
    /// Cancel / back action was triggered.
    Cancelled {
        /// Currently focused widget ID (if any).
        focused: Option<String>,
    },
}

/// Tracks keyboard / gamepad focus across a declarative UI screen.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiFocusState {
    /// Currently focused widget ID, if any.
    pub focused_id: Option<String>,
    /// Currently focused slot index when `focused_id` references a `SlotGrid`.
    pub focused_slot: Option<usize>,
}

impl UiFocusState {
    /// Creates an empty focus state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Initializes focus from `spec.screen.default_focus` or the first focusable widget.
    pub fn initialize(spec: &UiScreenSpec, layout: &UiLayout) -> Self {
        let mut state = Self::new();
        state.ensure_valid(spec, layout);
        state
    }

    /// Ensures `focused_id` points to a currently visible, enabled, focusable widget.
    pub fn ensure_valid(&mut self, spec: &UiScreenSpec, layout: &UiLayout) {
        if let Some(id) = self.focused_id.as_deref()
            && is_focus_candidate(layout.widgets.get(id))
        {
            self.clamp_slot(layout.widgets.get(id));
            return;
        }

        if let Some(default_id) = spec.screen.default_focus.as_deref()
            && is_focus_candidate(layout.widgets.get(default_id))
        {
            self.focused_id = Some(default_id.to_string());
            self.focused_slot = layout
                .widgets
                .get(default_id)
                .and_then(|w| w.grid_dims.map(|_| 0));
            return;
        }

        let mut candidates: Vec<&UiWidgetLayout> = layout
            .widgets
            .values()
            .filter(|w| w.visible && w.enabled && w.focusable)
            .collect();
        candidates.sort_by_key(|w| (w.tab_index.unwrap_or(i32::MAX), w.decl_order, w.id.as_str()));
        if let Some(first) = candidates.first() {
            self.focused_id = Some(first.id.clone());
            self.focused_slot = first.grid_dims.map(|_| 0);
        } else {
            self.focused_id = None;
            self.focused_slot = None;
        }
    }

    /// Processes a single directional or activation input deterministically.
    pub fn handle_action(&mut self, action: UiNavAction, layout: &UiLayout) -> UiFocusEvent {
        if action == UiNavAction::Cancel {
            return UiFocusEvent::Cancelled {
                focused: self.focused_id.clone(),
            };
        }

        let Some(current_id) = self.focused_id.clone() else {
            return UiFocusEvent::Unchanged { focused: None };
        };
        let Some(current) = layout.widgets.get(&current_id) else {
            self.focused_id = None;
            self.focused_slot = None;
            return UiFocusEvent::Unchanged { focused: None };
        };

        if action == UiNavAction::Confirm {
            if current.visible && current.enabled && current.focusable {
                return UiFocusEvent::Confirmed {
                    widget_id: current.id.clone(),
                    action: current.action.clone(),
                    slot_index: self.focused_slot.map(|i| i as u32),
                };
            }
            return UiFocusEvent::Unchanged {
                focused: Some(current_id),
            };
        }

        // 1. Inside a SlotGrid, try moving between adjacent cells before leaving the widget.
        if let Some((cols, rows)) = current.grid_dims
            && cols > 0
            && rows > 0
        {
            let cur_slot = self.focused_slot.unwrap_or(0) as u32;
            let row = cur_slot / cols;
            let col = cur_slot % cols;
            let next_slot = match action {
                UiNavAction::NavLeft if col > 0 => Some((row * cols + (col - 1)) as usize),
                UiNavAction::NavRight if col + 1 < cols => Some((row * cols + (col + 1)) as usize),
                UiNavAction::NavUp if row > 0 => Some(((row - 1) * cols + col) as usize),
                UiNavAction::NavDown if row + 1 < rows => Some(((row + 1) * cols + col) as usize),
                _ => None,
            };
            if let Some(ns) = next_slot {
                self.focused_slot = Some(ns);
                return UiFocusEvent::FocusChanged {
                    from: Some(current_id.clone()),
                    to: current_id,
                    slot_index: Some(ns as u32),
                };
            }
        }

        // 2. Explicit directional nav graph edge takes priority.
        if let Some(explicit_target) = explicit_nav_target(current, action)
            && let Some(target) = layout.widgets.get(explicit_target)
            && target.visible
            && target.enabled
            && target.focusable
        {
            let slot = target.grid_dims.map(|_| 0);
            self.focused_id = Some(target.id.clone());
            self.focused_slot = slot;
            return UiFocusEvent::FocusChanged {
                from: Some(current_id),
                to: target.id.clone(),
                slot_index: slot.map(|i| i as u32),
            };
        }

        // 3. Deterministic spatial fallback (integer Manhattan-weighted distance).
        let (cx, cy) = current.rect.center();
        let mut best: Option<(i64, &str, &UiWidgetLayout)> = None;
        for cand in layout.widgets.values() {
            if cand.id == current.id || !cand.visible || !cand.enabled || !cand.focusable {
                continue;
            }
            let (tx, ty) = cand.rect.center();
            let dx = i64::from(tx.saturating_sub(cx));
            let dy = i64::from(ty.saturating_sub(cy));
            let (primary, cross) = match action {
                UiNavAction::NavUp if dy < 0 => (-dy, dx.abs()),
                UiNavAction::NavDown if dy > 0 => (dy, dx.abs()),
                UiNavAction::NavLeft if dx < 0 => (-dx, dy.abs()),
                UiNavAction::NavRight if dx > 0 => (dx, dy.abs()),
                _ => continue,
            };
            let score = primary.saturating_add(cross.saturating_mul(2));
            let key = (score, cand.id.as_str());
            if best.is_none_or(|(bs, bid, _)| key < (bs, bid)) {
                best = Some((score, cand.id.as_str(), cand));
            }
        }

        if let Some((_, _, target)) = best {
            let slot = target.grid_dims.map(|_| 0);
            self.focused_id = Some(target.id.clone());
            self.focused_slot = slot;
            UiFocusEvent::FocusChanged {
                from: Some(current_id),
                to: target.id.clone(),
                slot_index: slot.map(|i| i as u32),
            }
        } else {
            UiFocusEvent::Unchanged {
                focused: Some(current_id),
            }
        }
    }

    fn clamp_slot(&mut self, widget: Option<&UiWidgetLayout>) {
        match widget.and_then(|w| w.grid_dims) {
            Some((cols, rows)) => {
                let total = (cols.saturating_mul(rows)) as usize;
                if total == 0 {
                    self.focused_slot = None;
                } else {
                    self.focused_slot = Some(self.focused_slot.unwrap_or(0).min(total - 1));
                }
            }
            None => self.focused_slot = None,
        }
    }
}

fn is_focus_candidate(widget: Option<&UiWidgetLayout>) -> bool {
    widget.is_some_and(|w| w.visible && w.enabled && w.focusable)
}

fn explicit_nav_target(widget: &UiWidgetLayout, action: UiNavAction) -> Option<&str> {
    let nav = widget.nav.as_ref()?;
    match action {
        UiNavAction::NavUp => nav.up.as_deref(),
        UiNavAction::NavDown => nav.down.as_deref(),
        UiNavAction::NavLeft => nav.left.as_deref(),
        UiNavAction::NavRight => nav.right.as_deref(),
        UiNavAction::Confirm | UiNavAction::Cancel => None,
    }
}
