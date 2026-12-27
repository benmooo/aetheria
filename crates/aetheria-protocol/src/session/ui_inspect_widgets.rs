//! Interactive widget state construction and action dispatch for `ui.inspect`.

use std::collections::BTreeMap;

use aetheria_ui::{IntRect, ScrollAxis, ScrollView, Slider, TextInput, UiWidgetLayout};
use serde_json::Value;

use crate::commands::{
    UiInspectScrollViewState, UiInspectSliderState, UiInspectTextInputState,
    UiInteractiveWidgetKind, UiInteractiveWidgetSpec, UiWidgetAction,
};
use crate::error::ProtocolError;

pub(super) type ExplicitWidgetParts = (
    UiInteractiveWidgetKind,
    Option<UiInspectScrollViewState>,
    Option<UiInspectTextInputState>,
    Option<UiInspectSliderState>,
    Vec<aetheria_ui::ScrollViewEvent>,
    Vec<aetheria_ui::TextInputEvent>,
    Vec<aetheria_ui::SliderEvent>,
);

pub(super) fn build_explicit_widget(
    spec: &UiInteractiveWidgetSpec,
    layout_widgets: &BTreeMap<String, UiWidgetLayout>,
) -> Result<ExplicitWidgetParts, ProtocolError> {
    match spec.kind {
        UiInteractiveWidgetKind::ScrollView => {
            if spec.text_input.is_some() || spec.slider.is_some() {
                return Err(ProtocolError::invalid_params(format!(
                    "ui.inspect scroll_view widget `{}` must not set text_input/slider config",
                    spec.id
                )));
            }
            let cfg = spec.scroll_view.clone().unwrap_or_default();
            let mut state = ScrollView::with_offset(
                cfg.viewport_w,
                cfg.viewport_h,
                cfg.content_w,
                cfg.content_h,
                cfg.offset_x,
                cfg.offset_y,
            );
            let mut events = Vec::new();
            for action in &spec.actions {
                match action {
                    UiWidgetAction::ScrollBy { dx, dy } => {
                        events.extend(state.scroll_by(*dx, *dy));
                    }
                    UiWidgetAction::SetOffset { x, y } => {
                        events.extend(state.set_offset(*x, *y));
                    }
                    UiWidgetAction::SetContentSize { width, height } => {
                        events.extend(state.set_content_size(*width, *height));
                    }
                    UiWidgetAction::Wheel { dx, dy } => {
                        events.extend(state.handle_wheel(*dx, *dy));
                    }
                    UiWidgetAction::ScrollToVisible {
                        x,
                        y,
                        width,
                        height,
                    } => {
                        events
                            .extend(state.scroll_to_visible(IntRect::new(*x, *y, *width, *height)));
                    }
                    UiWidgetAction::DragThumb {
                        axis,
                        track_px,
                        delta_px,
                    } => {
                        events.extend(state.drag_thumb(*axis, *track_px, *delta_px));
                    }
                    other => return Err(invalid_action(&spec.id, "scroll_view", other)),
                }
            }
            let snapshot = UiInspectScrollViewState {
                max_offset_x: state.max_offset_x(),
                max_offset_y: state.max_offset_y(),
                visible_rect: state.visible_rect(),
                content_ratio: state.content_ratio(),
                vertical_thumb: state.scrollbar_thumb(ScrollAxis::Vertical, state.viewport_h),
                horizontal_thumb: state.scrollbar_thumb(ScrollAxis::Horizontal, state.viewport_w),
                state,
            };
            Ok((
                UiInteractiveWidgetKind::ScrollView,
                Some(snapshot),
                None,
                None,
                events,
                Vec::new(),
                Vec::new(),
            ))
        }
        UiInteractiveWidgetKind::TextInput => {
            if spec.scroll_view.is_some() || spec.slider.is_some() {
                return Err(ProtocolError::invalid_params(format!(
                    "ui.inspect text_input widget `{}` must not set scroll_view/slider config",
                    spec.id
                )));
            }
            let cfg = spec.text_input.clone().unwrap_or_default();
            let mut state = TextInput::new(cfg.text)
                .with_max_length(cfg.max_length)
                .with_password(cfg.password);
            let count = state.char_count();
            state.focused = cfg.focused;
            state.caret = cfg.caret.unwrap_or(state.caret).min(count);
            state.selection_anchor = cfg.selection_anchor.map(|a| a.min(count));
            let mut events = Vec::new();
            for action in &spec.actions {
                match action {
                    UiWidgetAction::Focus => events.extend(state.focus()),
                    UiWidgetAction::Blur => events.extend(state.blur()),
                    UiWidgetAction::InsertText { text } => events.extend(state.insert_text(text)),
                    UiWidgetAction::Backspace => events.extend(state.backspace()),
                    UiWidgetAction::DeleteForward => events.extend(state.delete_forward()),
                    UiWidgetAction::MoveCaretLeft { select } => {
                        events.extend(state.move_caret_left(*select));
                    }
                    UiWidgetAction::MoveCaretRight { select } => {
                        events.extend(state.move_caret_right(*select));
                    }
                    UiWidgetAction::MoveCaretHome { select } => {
                        events.extend(state.move_caret_home(*select));
                    }
                    UiWidgetAction::MoveCaretEnd { select } => {
                        events.extend(state.move_caret_end(*select));
                    }
                    UiWidgetAction::SelectAll => events.extend(state.select_all()),
                    UiWidgetAction::Clear => events.extend(state.clear()),
                    UiWidgetAction::SetText { text } => events.extend(state.set_text(text)),
                    UiWidgetAction::Copy => events.extend(state.copy()),
                    UiWidgetAction::Cut => events.extend(state.cut()),
                    other => return Err(invalid_action(&spec.id, "text_input", other)),
                }
            }
            let char_count = state.char_count();
            let caret_byte_index = state.caret_byte_index();
            let selection = state.selection();
            let selected_text = state.selected_text();
            let display_text = state.display_text();
            let snapshot = UiInspectTextInputState {
                state,
                char_count,
                caret_byte_index,
                selection,
                selected_text,
                display_text,
            };
            Ok((
                UiInteractiveWidgetKind::TextInput,
                None,
                Some(snapshot),
                None,
                Vec::new(),
                events,
                Vec::new(),
            ))
        }
        UiInteractiveWidgetKind::Slider => {
            if spec.scroll_view.is_some() || spec.text_input.is_some() {
                return Err(ProtocolError::invalid_params(format!(
                    "ui.inspect slider widget `{}` must not set scroll_view/text_input config",
                    spec.id
                )));
            }
            let cfg = spec.slider.clone().unwrap_or_default();
            let mut state = Slider::with_state(
                cfg.min,
                cfg.max,
                cfg.value,
                cfg.step,
                cfg.orientation,
                cfg.dragging,
                cfg.focused,
            );
            let mut events = Vec::new();
            for action in &spec.actions {
                match action {
                    UiWidgetAction::Focus => events.extend(state.set_focused(true)),
                    UiWidgetAction::Blur => events.extend(state.set_focused(false)),
                    UiWidgetAction::SetValue { value } => events.extend(state.set_value(*value)),
                    UiWidgetAction::StepBy { steps } => events.extend(state.step_by(*steps)),
                    UiWidgetAction::SetRatio { ratio } => events.extend(state.set_ratio(*ratio)),
                    UiWidgetAction::SetPercent { percent } => {
                        events.extend(state.set_percent(*percent));
                    }
                    UiWidgetAction::Increment => events.extend(state.increment()),
                    UiWidgetAction::Decrement => events.extend(state.decrement()),
                    UiWidgetAction::BeginDrag => events.extend(state.begin_drag()),
                    UiWidgetAction::DragTo { ratio } => events.extend(state.drag_to(*ratio)),
                    UiWidgetAction::EndDrag => events.extend(state.end_drag()),
                    UiWidgetAction::Home => events.extend(state.home()),
                    UiWidgetAction::End => events.extend(state.end()),
                    other => return Err(invalid_action(&spec.id, "slider", other)),
                }
            }
            let ratio = state.ratio();
            let percent = state.percent();
            let bounds = layout_widgets.get(&spec.id).map(|w| w.rect);
            let snapshot = UiInspectSliderState {
                state,
                ratio,
                percent,
                bounds,
            };
            Ok((
                UiInteractiveWidgetKind::Slider,
                None,
                None,
                Some(snapshot),
                Vec::new(),
                Vec::new(),
                events,
            ))
        }
    }
}

fn invalid_action(widget_id: &str, kind: &str, action: &UiWidgetAction) -> ProtocolError {
    let label = serde_json::to_value(action)
        .ok()
        .and_then(|v| {
            v.get("action")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| "unknown".to_string());
    ProtocolError::invalid_params(format!(
        "ui.inspect action `{label}` is not valid for {kind} widget `{widget_id}`"
    ))
}
