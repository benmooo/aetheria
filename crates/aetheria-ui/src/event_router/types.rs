//! Public keyboard, pointer, and routed event types for [`super::UiEventRouter`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Logical keyboard key consumed by [`super::UiEventRouter::handle_key`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiKey {
    /// Cycle focus forward (or backward with Shift).
    Tab,
    /// Confirm / activate focused widget.
    Enter,
    /// Confirm / activate focused widget or insert text in a focused input.
    Space,
    /// Cancel and clear focus.
    Escape,
    /// Directional focus navigation up.
    ArrowUp,
    /// Directional focus navigation down.
    ArrowDown,
    /// Directional focus navigation left.
    ArrowLeft,
    /// Directional focus navigation right.
    ArrowRight,
    /// Move caret to start / slider to minimum.
    Home,
    /// Move caret to end / slider to maximum.
    End,
    /// Delete backwards in a text input.
    Backspace,
    /// Delete forwards in a text input.
    Delete,
    /// Printable character key.
    Character(char),
}

/// Backwards-compatible alias for [`UiKey`].
pub type UiKeyCode = UiKey;

/// Keyboard event with modifier flags.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiKeyEvent {
    /// Pressed logical key.
    pub key: UiKey,
    /// Shift modifier state.
    #[serde(default)]
    pub shift: bool,
    /// Control modifier state.
    #[serde(default)]
    pub ctrl: bool,
    /// Alt / option modifier state.
    #[serde(default)]
    pub alt: bool,
}

impl UiKeyEvent {
    /// Creates an unmodified key event.
    pub const fn new(key: UiKey) -> Self {
        Self {
            key,
            shift: false,
            ctrl: false,
            alt: false,
        }
    }

    /// Creates a key event with the Shift modifier set (e.g., Shift+Tab).
    pub const fn shifted(key: UiKey) -> Self {
        Self {
            key,
            shift: true,
            ctrl: false,
            alt: false,
        }
    }

    /// Returns a copy of this event with the Shift modifier set to `shift`.
    pub const fn with_shift(mut self, shift: bool) -> Self {
        self.shift = shift;
        self
    }
}

impl From<UiKey> for UiKeyEvent {
    fn from(key: UiKey) -> Self {
        Self::new(key)
    }
}

/// Pointer event in viewport pixel coordinates.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiPointerEvent {
    /// Pointer moved to `(x, y)`.
    Move {
        /// Viewport X pixel coordinate.
        x: i32,
        /// Viewport Y pixel coordinate.
        y: i32,
    },
    /// Primary or numbered pointer button pressed at `(x, y)`.
    Down {
        /// Viewport X pixel coordinate.
        x: i32,
        /// Viewport Y pixel coordinate.
        y: i32,
        /// Deterministic button index (`0` = primary).
        button: u8,
    },
    /// Pointer button released at `(x, y)`.
    Up {
        /// Viewport X pixel coordinate.
        x: i32,
        /// Viewport Y pixel coordinate.
        y: i32,
        /// Deterministic button index (`0` = primary).
        button: u8,
    },
    /// Mouse wheel / touchpad scroll delta at `(x, y)`.
    Wheel {
        /// Viewport X pixel coordinate.
        x: i32,
        /// Viewport Y pixel coordinate.
        y: i32,
        /// Horizontal scroll delta in pixels.
        delta_x: i32,
        /// Vertical scroll delta in pixels.
        delta_y: i32,
    },
    /// Pointer left the viewport.
    Leave,
}

impl UiPointerEvent {
    /// Creates a pointer move event.
    pub const fn move_to(x: i32, y: i32) -> Self {
        Self::Move { x, y }
    }

    /// Creates a primary-button down event.
    pub const fn down(x: i32, y: i32) -> Self {
        Self::Down { x, y, button: 0 }
    }

    /// Creates a primary-button up event.
    pub const fn up(x: i32, y: i32) -> Self {
        Self::Up { x, y, button: 0 }
    }

    /// Creates a wheel event at `(x, y)`.
    pub const fn wheel(x: i32, y: i32, delta_x: i32, delta_y: i32) -> Self {
        Self::Wheel {
            x,
            y,
            delta_x,
            delta_y,
        }
    }
}

/// Deterministic event emitted by [`super::UiEventRouter`] after routing an input event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiRoutedEvent {
    /// Focus moved from one widget to another.
    FocusChanged {
        /// Previously focused widget ID, if any.
        from: Option<String>,
        /// Newly focused widget ID.
        to: String,
        /// Focused slot index when targeting a `SlotGrid`.
        slot_index: Option<u32>,
    },
    /// Navigation or tab cycling left focus unchanged.
    FocusUnchanged {
        /// Currently focused widget ID, if any.
        focused: Option<String>,
    },
    /// Focus was cleared by an outside pointer press.
    FocusCleared {
        /// Previously focused widget ID.
        from: String,
    },
    /// Focused widget was activated via Enter or Space.
    Activated {
        /// Activated widget ID.
        widget_id: String,
        /// Optional logical action declared on the widget.
        action: Option<String>,
    },
    /// Escape was pressed; focus and pointer capture were cleared.
    Cancelled {
        /// Previously focused widget ID, if any.
        focused: Option<String>,
    },
    /// Non-editing key delivered to a focused non-text widget.
    KeyDelivered {
        /// Target widget ID.
        widget_id: String,
        /// Delivered key.
        key: UiKey,
    },
    /// Printable character routed to a focused `TextInput`.
    TextInputChar {
        /// Target text input widget ID.
        widget_id: String,
        /// Inserted character.
        ch: char,
    },
    /// Editing key routed to a focused `TextInput`.
    TextInputEdit {
        /// Target text input widget ID.
        widget_id: String,
        /// Editing key (`Backspace`, `Delete`, `Home`, or `End`).
        key: UiKey,
    },
    /// Hovered widget changed.
    HoverChanged {
        /// Previously hovered widget ID.
        from: Option<String>,
        /// Newly hovered widget ID.
        to: Option<String>,
    },
    /// Pointer button pressed on a widget; router captures the pointer.
    PointerDown {
        /// Target widget ID.
        widget_id: String,
        /// Button index.
        button: u8,
    },
    /// Pointer button released, clearing capture.
    PointerUp {
        /// Captured widget ID if a capture was active.
        widget_id: Option<String>,
    },
    /// Pointer released on the same widget captured on press.
    Clicked {
        /// Clicked widget ID.
        widget_id: String,
        /// Optional logical action declared on the widget.
        action: Option<String>,
    },
    /// Wheel scroll routed to a `ScrollView` with clamped offsets.
    Scrolled {
        /// Scroll view widget ID.
        widget_id: String,
        /// Requested horizontal delta in pixels.
        delta_x: i32,
        /// Requested vertical delta in pixels.
        delta_y: i32,
        /// Resulting clamped horizontal offset.
        offset_x: i32,
        /// Resulting clamped vertical offset.
        offset_y: i32,
    },
    /// Pointer interaction updated a `Slider` value.
    ValueChanged {
        /// Slider widget ID.
        widget_id: String,
        /// Snapped value in `[min_value, max_value]`.
        value: f32,
        /// Normalized ratio in `0.0..=1.0`.
        ratio: f32,
    },
}
