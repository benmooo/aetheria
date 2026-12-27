//! Parameter and result types for the stateful interactive `ui.inspect` command.

use aetheria_ui::{
    IntRect, ScrollAxis, ScrollView, ScrollViewEvent, ScrollbarThumb, Slider, SliderEvent,
    SliderOrientation, TextInput, TextInputEvent, UiWidgetKind,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::UiScreenDiagnostic;

/// Params for `ui.inspect`.
///
/// All screen inputs are optional: with no `project_path`/`screen_toml`, a minimal built-in
/// `"inspect_default"` screen is laid out so simple calls succeed deterministically.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectParams {
    /// Optional project directory path containing `ui/*.toml` and `i18n/en.toml`.
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional relative path to a single UI screen TOML inside `project_path`.
    #[serde(default)]
    pub screen_path: Option<String>,
    /// Optional relative directory inside `project_path` to scan for screens (defaults to `"ui"`).
    #[serde(default)]
    pub ui_dir: Option<String>,
    /// Optional inline `ui/*.toml` screen TOML content (overrides disk reading).
    #[serde(default)]
    pub screen_toml: Option<String>,
    /// Optional inline primary locale TOML content.
    #[serde(default)]
    pub locale_toml: Option<String>,
    /// Optional inline fallback locale TOML content.
    #[serde(default)]
    pub fallback_locale_toml: Option<String>,
    /// Optional relative path to a primary locale TOML inside `project_path`.
    #[serde(default)]
    pub locale_path: Option<String>,
    /// Optional target viewport width in pixels (default `640`).
    #[serde(default)]
    pub viewport_w: Option<u32>,
    /// Optional target viewport height in pixels (default `360`).
    #[serde(default)]
    pub viewport_h: Option<u32>,
    /// Optional center gameplay safe-zone percentage (default `50`).
    #[serde(default)]
    pub center_zone_pct: Option<u8>,
    /// Optional maximum allowed center safe-zone occlusion percentage (default `15.0`).
    #[serde(default)]
    pub max_center_occlusion_pct: Option<f32>,
    /// Optional focused widget ID passed to layout solving.
    #[serde(default)]
    pub focused_widget: Option<String>,
    /// Optional focused slot index passed to layout solving.
    #[serde(default)]
    pub focused_slot: Option<usize>,
    /// Optional JSON data context string evaluated for dynamic bindings.
    #[serde(default)]
    pub context_json: Option<String>,
    /// Optional explicit interactive widget states and interaction sequences to apply.
    #[serde(default)]
    pub widgets: Vec<UiInteractiveWidgetSpec>,
}

/// Kind of stateful interactive widget described in [`UiInteractiveWidgetSpec`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiInteractiveWidgetKind {
    /// Clipped scroll viewport.
    #[default]
    ScrollView,
    /// Stateful single-line text input.
    TextInput,
    /// Stateful stepped slider.
    Slider,
}

/// Initial state and interactions for one interactive widget.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInteractiveWidgetSpec {
    /// Unique widget state identifier.
    pub id: String,
    /// Widget state kind.
    pub kind: UiInteractiveWidgetKind,
    /// Initial scroll view state (used when `kind == scroll_view`). Defaults to 200x120 viewport over 400x600 content.
    #[serde(default)]
    pub scroll_view: Option<UiScrollViewSpec>,
    /// Initial text input state (used when `kind == text_input`).
    #[serde(default)]
    pub text_input: Option<UiTextInputSpec>,
    /// Initial slider state (used when `kind == slider`).
    #[serde(default)]
    pub slider: Option<UiSliderSpec>,
    /// Ordered deterministic interactions applied to the widget state.
    #[serde(default)]
    pub actions: Vec<UiWidgetAction>,
}

/// Initial configuration for a [`ScrollView`] state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiScrollViewSpec {
    /// Viewport width in pixels (default `200`).
    #[serde(default = "default_scroll_viewport_w")]
    pub viewport_w: i32,
    /// Viewport height in pixels (default `120`).
    #[serde(default = "default_scroll_viewport_h")]
    pub viewport_h: i32,
    /// Scrollable content width in pixels (default `400`).
    #[serde(default = "default_scroll_content_w")]
    pub content_w: i32,
    /// Scrollable content height in pixels (default `600`).
    #[serde(default = "default_scroll_content_h")]
    pub content_h: i32,
    /// Initial horizontal scroll offset (clamped, default `0`).
    #[serde(default)]
    pub offset_x: i32,
    /// Initial vertical scroll offset (clamped, default `0`).
    #[serde(default)]
    pub offset_y: i32,
}

impl Default for UiScrollViewSpec {
    fn default() -> Self {
        Self {
            viewport_w: default_scroll_viewport_w(),
            viewport_h: default_scroll_viewport_h(),
            content_w: default_scroll_content_w(),
            content_h: default_scroll_content_h(),
            offset_x: 0,
            offset_y: 0,
        }
    }
}

const fn default_scroll_viewport_w() -> i32 {
    200
}
const fn default_scroll_viewport_h() -> i32 {
    120
}
const fn default_scroll_content_w() -> i32 {
    400
}
const fn default_scroll_content_h() -> i32 {
    600
}

/// Initial configuration for a [`TextInput`] state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiTextInputSpec {
    /// Initial raw text value (default empty).
    #[serde(default)]
    pub text: String,
    /// Initial caret char index (defaults to end of text when omitted).
    #[serde(default)]
    pub caret: Option<usize>,
    /// Optional initial selection anchor char index.
    #[serde(default)]
    pub selection_anchor: Option<usize>,
    /// Optional maximum length in Unicode chars.
    #[serde(default)]
    pub max_length: Option<usize>,
    /// Whether the input starts focused (default `true` to make action sequences ergonomic).
    #[serde(default = "default_true")]
    pub focused: bool,
    /// Whether display output is masked with `*`.
    #[serde(default)]
    pub password: bool,
}

impl Default for UiTextInputSpec {
    fn default() -> Self {
        Self {
            text: String::new(),
            caret: None,
            selection_anchor: None,
            max_length: None,
            focused: true,
            password: false,
        }
    }
}

/// Initial configuration for a [`Slider`] state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiSliderSpec {
    /// Minimum value (default `0.0`).
    #[serde(default)]
    pub min: f32,
    /// Maximum value (default `100.0`).
    #[serde(default = "default_slider_max")]
    pub max: f32,
    /// Initial value clamped and snapped to `step` (default `0.0`).
    #[serde(default)]
    pub value: f32,
    /// Snap increment (`0.0` = continuous, default `1.0`).
    #[serde(default = "default_slider_step")]
    pub step: f32,
    /// Travel orientation (default `horizontal`).
    #[serde(default)]
    pub orientation: SliderOrientation,
    /// Whether a pointer drag starts in progress.
    #[serde(default)]
    pub dragging: bool,
    /// Whether the slider starts focused.
    #[serde(default)]
    pub focused: bool,
}

impl Default for UiSliderSpec {
    fn default() -> Self {
        Self {
            min: 0.0,
            max: default_slider_max(),
            value: 0.0,
            step: default_slider_step(),
            orientation: SliderOrientation::Horizontal,
            dragging: false,
            focused: false,
        }
    }
}

const fn default_slider_max() -> f32 {
    100.0
}
const fn default_slider_step() -> f32 {
    1.0
}
const fn default_true() -> bool {
    true
}

/// Single deterministic interaction applied to an interactive widget state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UiWidgetAction {
    /// Give keyboard focus to a text input or slider.
    Focus,
    /// Remove keyboard focus from a text input or slider.
    Blur,
    /// Scroll a scroll view relatively by `(dx, dy)` pixels.
    ScrollBy {
        /// Horizontal delta in pixels.
        dx: i32,
        /// Vertical delta in pixels.
        dy: i32,
    },
    /// Set a scroll view offset (clamped).
    SetOffset {
        /// Requested horizontal offset.
        x: i32,
        /// Requested vertical offset.
        y: i32,
    },
    /// Resize scroll view content (clamps offset).
    SetContentSize {
        /// New content width in pixels.
        width: i32,
        /// New content height in pixels.
        height: i32,
    },
    /// Apply a mouse-wheel delta to a scroll view.
    Wheel {
        /// Horizontal wheel delta in pixels.
        dx: i32,
        /// Vertical wheel delta in pixels.
        dy: i32,
    },
    /// Scroll the minimal distance to bring a content rectangle into view.
    ScrollToVisible {
        /// Item X in content coordinates.
        x: i32,
        /// Item Y in content coordinates.
        y: i32,
        /// Item width in pixels.
        width: i32,
        /// Item height in pixels.
        height: i32,
    },
    /// Drag a scroll view scrollbar thumb.
    DragThumb {
        /// Axis of the scrollbar track.
        #[serde(default)]
        axis: ScrollAxis,
        /// Track length in pixels.
        track_px: i32,
        /// Thumb delta in pixels.
        delta_px: i32,
    },
    /// Insert literal text into a focused text input.
    InsertText {
        /// Text to insert.
        text: String,
    },
    /// Backspace in a focused text input.
    Backspace,
    /// Delete forward in a focused text input.
    DeleteForward,
    /// Move text input caret left (optionally extending selection).
    MoveCaretLeft {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Move text input caret right (optionally extending selection).
    MoveCaretRight {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Move text input caret home (optionally extending selection).
    MoveCaretHome {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Move text input caret end (optionally extending selection).
    MoveCaretEnd {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Select all text in a focused text input.
    SelectAll,
    /// Clear a text input programmatically.
    Clear,
    /// Replace a text input value programmatically (clamped to max length).
    SetText {
        /// New raw text value.
        text: String,
    },
    /// Copy a text input selection.
    Copy,
    /// Cut a text input selection.
    Cut,
    /// Set a slider value (clamped and snapped).
    SetValue {
        /// Requested value.
        value: f32,
    },
    /// Step a slider by signed discrete steps.
    StepBy {
        /// Signed step count.
        steps: i32,
    },
    /// Set a slider normalized ratio in `0.0..=1.0`.
    SetRatio {
        /// Requested ratio.
        ratio: f32,
    },
    /// Set a slider percentage in `0.0..=100.0`.
    SetPercent {
        /// Requested percentage.
        percent: f32,
    },
    /// Increment a slider by one step.
    Increment,
    /// Decrement a slider by one step.
    Decrement,
    /// Begin dragging a slider.
    BeginDrag,
    /// Drag a slider pointer to a normalized ratio.
    DragTo {
        /// Requested ratio.
        ratio: f32,
    },
    /// End dragging a slider.
    EndDrag,
    /// Snap a slider to its minimum.
    Home,
    /// Snap a slider to its maximum.
    End,
}

/// Viewport dimensions returned by `ui.inspect`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectViewport {
    /// Viewport width in pixels.
    pub width: u32,
    /// Viewport height in pixels.
    pub height: u32,
}

/// Resolved layout bounds for one screen widget.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectWidgetBounds {
    /// Widget identifier.
    pub id: String,
    /// Declared widget kind.
    pub kind: UiWidgetKind,
    /// Resolved pixel rectangle.
    pub rect: IntRect,
    /// Effective visibility after bindings.
    pub visible: bool,
    /// Effective focusability.
    pub focusable: bool,
    /// Resolved display text (if any).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Whether resolved text clips outside `rect`.
    pub text_clipped: bool,
}

/// Snapshot of a [`ScrollView`] interactive state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectScrollViewState {
    /// Scroll view state.
    pub state: ScrollView,
    /// Maximum horizontal offset.
    pub max_offset_x: i32,
    /// Maximum vertical offset.
    pub max_offset_y: i32,
    /// Visible content rectangle in content coordinates.
    pub visible_rect: IntRect,
    /// Visible fraction `(x, y)` of content.
    pub content_ratio: (f32, f32),
    /// Vertical thumb geometry over a track as tall as the viewport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_thumb: Option<ScrollbarThumb>,
    /// Horizontal thumb geometry over a track as wide as the viewport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_thumb: Option<ScrollbarThumb>,
}

/// Snapshot of a [`TextInput`] interactive state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectTextInputState {
    /// Text input state.
    pub state: TextInput,
    /// Number of Unicode scalar values in `state.text`.
    pub char_count: usize,
    /// UTF-8 byte index of the caret.
    pub caret_byte_index: usize,
    /// Sorted active selection char range, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<(usize, usize)>,
    /// Selected raw text, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_text: Option<String>,
    /// Display text (masked with `*` for password inputs).
    pub display_text: String,
}

/// Snapshot of a [`Slider`] interactive state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectSliderState {
    /// Slider state.
    pub state: Slider,
    /// Normalized value ratio in `0.0..=1.0`.
    pub ratio: f32,
    /// Normalized value percentage in `0.0..=100.0`.
    pub percent: f32,
    /// Matching layout bounds when the slider ID matches a screen widget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<IntRect>,
}

/// Post-action snapshot for one interactive widget state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectWidgetState {
    /// Widget state identifier.
    pub id: String,
    /// Widget state kind.
    pub kind: UiInteractiveWidgetKind,
    /// `true` when derived from a screen `Bar` widget instead of explicit `widgets`.
    pub derived_from_layout: bool,
    /// Scroll view snapshot when `kind == scroll_view`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_view: Option<UiInspectScrollViewState>,
    /// Text input snapshot when `kind == text_input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_input: Option<UiInspectTextInputState>,
    /// Slider snapshot when `kind == slider`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slider: Option<UiInspectSliderState>,
    /// Emitted scroll view events in application order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scroll_view_events: Vec<ScrollViewEvent>,
    /// Emitted text input events in application order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_input_events: Vec<TextInputEvent>,
    /// Emitted slider events in application order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slider_events: Vec<SliderEvent>,
}

/// Result for `ui.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiInspectResult {
    /// `true` iff no blocking diagnostics or parse errors occurred.
    pub ok: bool,
    /// Inspected screen identifier (when parsing succeeded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_id: Option<String>,
    /// Inspected viewport dimensions.
    pub viewport: UiInspectViewport,
    /// Resolved widget bounds sorted deterministically by widget ID.
    pub widget_bounds: Vec<UiInspectWidgetBounds>,
    /// Number of draw commands emitted by layout solving.
    pub draw_command_count: usize,
    /// Post-action interactive widget state snapshots in deterministic order.
    pub interactive_widgets: Vec<UiInspectWidgetState>,
    /// Validation and parse diagnostics sorted deterministically.
    pub diagnostics: Vec<UiScreenDiagnostic>,
}
