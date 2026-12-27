//! Integration tests for stateful interactive widgets: `ScrollView`, `TextInput`, `Slider`.

use aetheria_ui::{
    IntRect, ScrollAxis, ScrollView, ScrollViewEvent, Slider, SliderEvent, SliderOrientation,
    TextInput, TextInputEvent, UiSliderAction, UiTextAction,
};

#[test]
fn scroll_view_clamps_offsets_and_computes_visible_geometry() {
    let mut view = ScrollView::new(100, 80, 300, 200);
    assert_eq!(view.max_offset(), (200, 120));
    assert!(view.can_scroll_x());
    assert!(view.can_scroll_y());

    let ev = view.set_offset(999, -5);
    assert_eq!((view.offset_x, view.offset_y), (200, 0));
    assert_eq!(
        ev,
        vec![ScrollViewEvent::Scrolled {
            offset_x: 200,
            offset_y: 0,
            clamped: true,
        }]
    );

    let ev = view.scroll_by(-50, 30);
    assert_eq!((view.offset_x, view.offset_y), (150, 30));
    assert_eq!(
        ev,
        vec![ScrollViewEvent::Scrolled {
            offset_x: 150,
            offset_y: 30,
            clamped: false,
        }]
    );

    assert_eq!(view.visible_rect(), IntRect::new(150, 30, 100, 80));
    let (rx, ry) = view.content_ratio();
    assert!((rx - (100.0 / 300.0)).abs() < 1e-6);
    assert!((ry - 0.4).abs() < 1e-6);

    // Wheel helper delegates to clamped relative scrolling.
    let ev = view.handle_wheel(0, 1000);
    assert_eq!((view.offset_x, view.offset_y), (150, 120));
    assert_eq!(
        ev,
        vec![ScrollViewEvent::Scrolled {
            offset_x: 150,
            offset_y: 120,
            clamped: true,
        }]
    );
}

#[test]
fn scroll_view_scroll_to_visible_handles_items_and_oversized_content() {
    let mut view = ScrollView::with_offset(100, 80, 300, 200, 150, 30);

    // Item right edge 260 > offset right edge 250, so scroll minimally to x=160.
    let ev = view.scroll_to_visible(IntRect::new(200, 40, 60, 20));
    assert_eq!((view.offset_x, view.offset_y), (160, 30));
    assert_eq!(ev.len(), 1);

    // Item above viewport and left of viewport aligns to its leading edge.
    let _ = view.scroll_to_visible(IntRect::new(10, 5, 20, 10));
    assert_eq!((view.offset_x, view.offset_y), (10, 5));

    // Item larger than viewport aligns to its leading edge (clamped by max offset).
    let _ = view.scroll_to_visible(IntRect::new(40, 0, 150, 20));
    assert_eq!(view.offset_x, 40);
}

#[test]
fn scroll_view_thumb_geometry_and_drag_conversion() {
    let mut view = ScrollView::with_offset(100, 80, 300, 200, 150, 30);
    let h = view
        .scrollbar_thumb(ScrollAxis::Horizontal, 200)
        .expect("horizontal thumb");
    assert_eq!(h.length_px, 66);
    assert_eq!(h.offset_px, 100);

    let v = view
        .scrollbar_thumb(ScrollAxis::Vertical, 160)
        .expect("vertical thumb");
    assert_eq!(v.length_px, 64);
    assert_eq!(v.offset_px, 24);

    // Dragging half of the vertical thumb travel moves offset by half the max offset.
    let ev = view.drag_thumb(ScrollAxis::Vertical, 160, 48);
    assert_eq!(view.offset_y, 90);
    assert_eq!(ev.len(), 1);

    // Content that fits has no scrollbar thumb.
    let fitted = ScrollView::new(100, 80, 50, 40);
    assert_eq!(fitted.scrollbar_thumb(ScrollAxis::Horizontal, 200), None);
    assert_eq!(fitted.scrollbar_thumb(ScrollAxis::Vertical, 0), None);
    assert_eq!(fitted.content_ratio(), (1.0, 1.0));
}

#[test]
fn scroll_view_content_resize_reclamps_offset() {
    let mut view = ScrollView::with_offset(100, 80, 300, 200, 180, 110);
    let events = view.set_content_size(120, 90);
    assert_eq!(view.max_offset(), (20, 10));
    assert_eq!((view.offset_x, view.offset_y), (20, 10));
    assert_eq!(
        events.first(),
        Some(&ScrollViewEvent::ContentResized {
            content_w: 120,
            content_h: 90,
        })
    );
    assert_eq!(
        events.last(),
        Some(&ScrollViewEvent::Scrolled {
            offset_x: 20,
            offset_y: 10,
            clamped: true,
        })
    );
}

#[test]
fn text_input_focus_editing_and_events() {
    let mut input = TextInput::new("hello");
    assert_eq!(input.caret, 5);
    // Editing is ignored while blurred.
    assert!(input.insert_text("!").is_empty());
    assert_eq!(input.text, "hello");

    assert_eq!(input.focus(), vec![TextInputEvent::Focused]);
    assert_eq!(
        input.move_caret_left(false),
        vec![TextInputEvent::CaretMoved { caret: 4 }]
    );
    let ev = input.insert_text("X");
    assert_eq!(input.text, "hellXo");
    assert_eq!(input.caret, 5);
    assert_eq!(
        ev,
        vec![TextInputEvent::ValueChanged {
            value: "hellXo".to_string(),
            caret: 5,
        }]
    );

    let _ = input.backspace();
    assert_eq!(input.text, "hello");
    assert_eq!(input.caret, 4);
    let _ = input.delete_forward();
    assert_eq!(input.text, "hell");
    let _ = input.move_caret_home(false);
    let _ = input.delete_forward();
    assert_eq!(input.text, "ell");
    assert_eq!(input.blur(), vec![TextInputEvent::Blurred]);
    assert!(input.backspace().is_empty());
}

#[test]
fn text_input_utf8_char_indices_never_split_codepoints() {
    let mut input = TextInput::new("a🦀b");
    assert_eq!(input.char_count(), 3);
    let _ = input.focus();
    let _ = input.move_caret_end(false);
    let _ = input.move_caret_left(false);
    assert_eq!(input.caret, 2);
    assert_eq!(input.caret_byte_index(), 5);
    let ev = input.backspace();
    assert_eq!(input.text, "ab");
    assert_eq!(input.caret, 1);
    assert_eq!(
        ev,
        vec![TextInputEvent::ValueChanged {
            value: "ab".to_string(),
            caret: 1,
        }]
    );
    // Insert a multi-byte character at a char boundary.
    let _ = input.insert_text("界");
    assert_eq!(input.text, "a界b");
    assert_eq!(input.caret, 2);
    assert_eq!(input.caret_byte_index(), 4);
}

#[test]
fn text_input_selection_copy_cut_max_length_and_password() {
    let mut input = TextInput::new("abc").with_max_length(Some(4));
    let _ = input.focus();
    let _ = input.select_all();
    assert_eq!(input.selection(), Some((0, 3)));
    assert_eq!(
        input.copy(),
        vec![TextInputEvent::ClipboardCopied {
            text: "abc".to_string()
        }]
    );
    let ev = input.insert_text("wxyz");
    assert_eq!(input.text, "wxyz");
    assert_eq!(input.caret, 4);
    assert_eq!(input.selection_anchor, None);
    assert_eq!(ev.len(), 1);
    // Overflow beyond max_length is rejected.
    assert!(input.insert_text("!").is_empty());
    assert_eq!(input.text, "wxyz");

    let _ = input.move_caret_home(false);
    let _ = input.move_caret_right(true);
    let _ = input.move_caret_right(true);
    assert_eq!(input.selection(), Some((0, 2)));
    let cut_events = input.cut();
    assert_eq!(
        cut_events.first(),
        Some(&TextInputEvent::ClipboardCopied {
            text: "wx".to_string()
        })
    );
    assert_eq!(input.text, "yz");
    assert_eq!(input.caret, 0);

    let masked = TextInput::new("secret").with_password(true);
    assert_eq!(masked.display_text(), "******");
    assert_eq!(masked.text, "secret");
}

#[test]
fn text_input_apply_action_round_trip() {
    let mut input = TextInput::default();
    let mut events = Vec::new();
    for action in [
        UiTextAction::Focus,
        UiTextAction::InsertText {
            text: "ab".to_string(),
        },
        UiTextAction::MoveCaretHome { select: false },
        UiTextAction::MoveCaretRight { select: true },
        UiTextAction::InsertText {
            text: "Z".to_string(),
        },
    ] {
        events.extend(input.apply(&action));
    }
    assert_eq!(input.text, "Zb");
    assert_eq!(input.caret, 1);
    assert!(matches!(events[0], TextInputEvent::Focused));
    assert!(matches!(events[1], TextInputEvent::ValueChanged { .. }));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TextInputEvent::SelectionChanged { .. }))
    );

    let ev = input.apply(&UiTextAction::SetText {
        text: "xy".to_string(),
    });
    assert_eq!(
        ev,
        vec![TextInputEvent::ValueChanged {
            value: "xy".to_string(),
            caret: 2,
        }]
    );
    let ev = input.apply(&UiTextAction::Clear);
    assert_eq!(
        ev,
        vec![TextInputEvent::ValueChanged {
            value: String::new(),
            caret: 0,
        }]
    );
}

#[test]
fn slider_snaps_clamps_and_navigates_deterministically() {
    let mut slider = Slider::new(0.0, 100.0, 24.0, 10.0);
    assert_eq!(slider.value, 20.0);
    assert_eq!(slider.ratio(), 0.2);

    let ev = slider.set_value(150.0);
    assert_eq!(slider.value, 100.0);
    assert_eq!(slider.ratio(), 1.0);
    assert_eq!(
        ev,
        vec![SliderEvent::ValueChanged {
            value: 100.0,
            ratio: 1.0,
            clamped: true,
        }]
    );

    let _ = slider.home();
    assert_eq!(slider.value, 0.0);
    let _ = slider.increment();
    assert_eq!(slider.value, 10.0);
    let _ = slider.step_by(2);
    assert_eq!(slider.value, 30.0);
    let _ = slider.decrement();
    assert_eq!(slider.value, 20.0);
    let _ = slider.set_ratio(0.25);
    assert_eq!(slider.value, 30.0);
    let _ = slider.set_percent(80.0);
    assert_eq!(slider.value, 80.0);
    let _ = slider.end();
    assert_eq!(slider.value, 100.0);
    assert_eq!(slider.percent(), 100.0);
}

#[test]
fn slider_drag_state_and_keyboard_actions() {
    let mut slider = Slider::new(0.0, 100.0, 0.0, 10.0);
    let events = slider.drag_to(0.4);
    assert_eq!(
        events,
        vec![
            SliderEvent::DragStarted,
            SliderEvent::ValueChanged {
                value: 40.0,
                ratio: 0.4,
                clamped: false,
            },
        ]
    );
    assert!(slider.dragging);
    let events = slider.drag_to(0.6);
    assert_eq!(events.len(), 1);
    assert_eq!(slider.value, 60.0);
    assert_eq!(slider.end_drag(), vec![SliderEvent::DragEnded]);
    assert!(slider.end_drag().is_empty());

    let events = slider.apply(&UiSliderAction::Increment);
    assert_eq!(slider.value, 70.0);
    assert_eq!(events.len(), 1);
    let _ = slider.apply(&UiSliderAction::Focus);
    assert!(slider.focused);
    let _ = slider.apply(&UiSliderAction::SetValue { value: 5.0 });
    assert_eq!(slider.value, 10.0);
}

#[test]
fn slider_thumb_geometry_horizontal_and_vertical() {
    let mut slider = Slider::new(0.0, 100.0, 75.0, 0.0);
    let horizontal = slider.thumb_rect(IntRect::new(0, 0, 100, 10), 20);
    assert_eq!(horizontal, IntRect::new(60, 0, 20, 10));

    slider.orientation = SliderOrientation::Vertical;
    let vertical = slider.thumb_rect(IntRect::new(10, 20, 8, 100), 20);
    assert_eq!(vertical, IntRect::new(10, 40, 8, 20));
}

#[test]
fn slider_continuous_mode_uses_one_percent_keyboard_steps() {
    let mut slider = Slider::new(0.0, 1.0, 0.0, 0.0);
    let _ = slider.increment();
    assert_eq!(slider.value, 0.01);
    let _ = slider.decrement();
    assert_eq!(slider.value, 0.0);
    assert!(slider.set_value(f32::NAN).is_empty());
}
