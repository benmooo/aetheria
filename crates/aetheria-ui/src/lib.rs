//! Declarative `ui/*.toml` schema, i18n lookup, deterministic pixel layout solver,
//! keyboard/gamepad focus navigation, and occlusion/bounds validation (ADR-0009 §5).
//!
//! Zero GPU, windowing, audio, or async runtime dependencies; compiles cleanly for
//! `wasm32-unknown-unknown` and never mutates simulation state.

pub mod bindings;
pub mod focus;
pub mod layout;
pub mod schema;
pub mod validate;

#[cfg(test)]
mod tests;

pub use bindings::{UiDataContext, UiSlotItem};
pub use focus::{UiFocusEvent, UiFocusState, UiNavAction};
pub use layout::{
    IntRect, LayoutOptions, UiDrawCmd, UiDrawShape, UiLayout, UiWidgetLayout,
    measure_text_px_scaled, solve_layout,
};
pub use schema::{
    LocaleCatalog, LocaleTable, UiAnchor, UiContainerKind, UiError, UiLayer, UiNavLinks,
    UiScreenHeader, UiScreenSpec, UiTextAlign, UiWidgetDef, UiWidgetKind, parse_hex_rgba8,
    parse_ui_screen_toml, ui_screen_json_schema,
};
pub use validate::{
    UiDiagnostic, UiDiagnosticCode, UiDiagnosticSeverity, UiValidationConfig, UiValidationReport,
    validate_ui_screen,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-ui"
}
