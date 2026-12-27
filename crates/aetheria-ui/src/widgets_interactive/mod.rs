//! Stateful interactive UI widgets: [`ScrollView`], [`TextInput`], and [`Slider`].
//!
//! Every widget is deterministic, engine-agnostic, and `serde`/`schemars` friendly so
//! protocol handlers and tests can snapshot state and replay interactions.

mod scroll_view;
mod slider;
mod text_input;

pub use scroll_view::{ScrollAxis, ScrollView, ScrollViewEvent, ScrollbarThumb};
pub use slider::{Slider, SliderEvent, SliderOrientation, UiSliderAction};
pub use text_input::{TextInput, TextInputEvent, UiTextAction};
