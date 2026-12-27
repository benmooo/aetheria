//! Declarative `ui/*.toml` schema, i18n lookup, deterministic pixel layout solver,
//! keyboard/gamepad focus navigation, and occlusion/bounds validation (ADR-0009 §5).
//!
//! Zero GPU, windowing, audio, or async runtime dependencies; compiles cleanly for
//! `wasm32-unknown-unknown` and never mutates simulation state.

pub mod bindings;
pub mod event_router;
pub mod focus;
pub mod layout;
pub mod rich_text;
pub mod schema;
pub mod shaping;
pub mod tween;
pub mod validate;
pub mod widgets_interactive;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_rich;

pub use bindings::{UiDataContext, UiSlotItem};
pub use event_router::{
    UiEventRouter, UiKey, UiKeyCode, UiKeyEvent, UiPointerEvent, UiRoutedEvent, compute_tab_order,
};
pub use focus::{UiFocusEvent, UiFocusState, UiNavAction};
pub use layout::{
    IntRect, LayoutOptions, UiDrawCmd, UiDrawShape, UiLayout, UiWidgetLayout,
    compute_nine_slice_patches, measure_text_px_scaled, solve_layout, solve_layout_at_tick,
};
pub use rich_text::{RICH_TEXT_ICON_GAP_PX, RichText, RichTextSpan, parse_rich_text};
pub use schema::{
    LocaleCatalog, LocaleTable, NineSliceDef, UiAlignItems, UiAnchor, UiContainerKind, UiError,
    UiJustifyContent, UiLayer, UiNavLinks, UiScreenHeader, UiScreenSpec, UiTextAlign, UiWidgetDef,
    UiWidgetKind, parse_hex_rgba8, parse_ui_screen_toml, ui_screen_json_schema,
};
pub use shaping::{
    FontFaceId, FontFallbackChain, GlyphAtlas, GlyphCacheKey, GlyphMetrics, RasterizedGlyph,
    ShapedGlyph, ShapedLine, ShapedText, TextDirection, TextShaper,
};
pub use tween::{
    TWEEN_UNIT_BP, UiEasing, UiTweenDef, UiTweenKind, UiTweenSample, UiTweenState,
    apply_tween_to_color, apply_tween_to_rect, evaluate_tween, evaluate_tweens,
};
pub use validate::{
    UiDiagnostic, UiDiagnosticCode, UiDiagnosticSeverity, UiValidationConfig, UiValidationReport,
    validate_ui_screen,
};
pub use widgets_interactive::{
    ScrollAxis, ScrollView, ScrollViewEvent, ScrollbarThumb, Slider, SliderEvent,
    SliderOrientation, TextInput, TextInputEvent, UiSliderAction, UiTextAction,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-ui"
}
