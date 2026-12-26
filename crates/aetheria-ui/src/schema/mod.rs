//! Declarative `ui/*.toml` schema and localization (`LocaleTable`) definitions (ADR-0009 §5).

mod style;
#[cfg(test)]
mod tests;
mod widgets;

pub use style::{
    LocaleCatalog, LocaleTable, UiAlignItems, UiAnchor, UiError, UiJustifyContent, UiLayer,
    UiTextAlign, parse_hex_rgba8,
};
pub use widgets::{
    NineSliceDef, UiContainerKind, UiNavLinks, UiScreenHeader, UiScreenSpec, UiWidgetDef,
    UiWidgetKind, parse_ui_screen_toml, ui_screen_json_schema,
};
