//! Integration tests for first-class interactive widget kinds and the deterministic
//! `UiEventRouter` keyboard/pointer routing.

use aetheria_ui::{
    LayoutOptions, UiDiagnosticCode, UiDrawShape, UiEventRouter, UiKey, UiKeyEvent, UiPointerEvent,
    UiRoutedEvent, UiValidationConfig, UiWidgetKind, parse_ui_screen_toml, solve_layout,
    ui_screen_json_schema, validate_ui_screen,
};

const INTERACTIVE_KIT_TOML: &str = r##"
[screen]
id = "interactive_kit"
layer = "menu"
safe_margin_px = 8

[[widget]]
id = "scroll"
kind = "scroll_view"
anchor = "top_left"
offset = [16, 16]
size = [200, 120]
padding_px = 4
scroll_offset = [0, 0]
content_size = [400, 300]
bg_hex = "#111827"
border_hex = "#475569"
border_px = 1
corner_radius_px = 4

[[widget]]
id = "name"
kind = "text_input"
anchor = "top_left"
offset = [16, 150]
size = [200, 24]
text = ""
placeholder = "Player name"
padding_px = 4
max_length = 16

[[widget]]
id = "volume"
kind = "slider"
anchor = "top_left"
offset = [16, 184]
size = [200, 16]
min_value = 0.0
max_value = 100.0
value = 30.0
step = 10.0
action = "settings.volume"
"##;

#[test]
fn parses_layouts_draws_and_validates_scroll_view_text_input_slider() {
    let spec = parse_ui_screen_toml(INTERACTIVE_KIT_TOML).expect("interactive widget TOML parses");
    assert_eq!(spec.widget.len(), 3);
    assert_eq!(spec.widget[0].kind, UiWidgetKind::ScrollView);
    assert_eq!(spec.widget[1].kind, UiWidgetKind::TextInput);
    assert_eq!(spec.widget[2].kind, UiWidgetKind::Slider);
    assert!(spec.widget[0].is_focusable());
    assert!(spec.widget[1].is_focusable());
    assert!(spec.widget[2].is_focusable());
    assert!(!spec.widget[1].is_interactive_button());

    let layout = solve_layout(&spec, 640, 360, LayoutOptions::default());
    assert_eq!(layout.widgets["scroll"].rect.w, 200);
    assert_eq!(layout.widgets["scroll"].rect.h, 120);
    assert_eq!(layout.widgets["name"].rect.w, 200);
    assert_eq!(layout.widgets["volume"].rect.w, 200);
    assert_eq!(
        layout.widgets["name"].resolved_text.as_deref(),
        Some("Player name")
    );

    let scroll_panels = layout
        .commands
        .iter()
        .filter(|c| c.widget_id == "scroll" && matches!(c.shape, UiDrawShape::Panel { .. }))
        .count();
    assert_eq!(scroll_panels, 2, "scroll view frame + content viewport");
    assert!(
        layout
            .commands
            .iter()
            .any(|c| c.widget_id == "name" && matches!(c.shape, UiDrawShape::Panel { .. }))
    );
    assert!(
        layout
            .commands
            .iter()
            .any(|c| c.widget_id == "name" && matches!(c.shape, UiDrawShape::Text { .. }))
    );
    let slider_bar = layout
        .commands
        .iter()
        .find_map(|c| match (&c.shape, c.widget_id.as_str()) {
            (
                UiDrawShape::Bar {
                    ratio_bp,
                    fill_rect,
                    ..
                },
                "volume",
            ) => Some((*ratio_bp, *fill_rect)),
            _ => None,
        })
        .expect("slider emits a bar track");
    assert_eq!(slider_bar.0, 3_000);
    assert_eq!(slider_bar.1.w, 60);
    assert!(layout.commands.iter().any(|c| {
        c.widget_id == "volume" && matches!(c.shape, UiDrawShape::Panel { rect, .. } if rect.w == 8)
    }));

    let report = validate_ui_screen(&spec, None, None, UiValidationConfig::default());
    assert!(
        report.ok,
        "unexpected diagnostics: {:?}",
        report.diagnostics
    );

    let schema = ui_screen_json_schema();
    assert_eq!(
        schema.get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    let schema_text = schema.to_string();
    assert!(schema_text.contains("scroll_view"));
    assert!(schema_text.contains("text_input"));
    assert!(schema_text.contains("slider"));
}

#[test]
fn validates_new_widget_configs_and_rejects_non_finite_fields() {
    let mut spec = parse_ui_screen_toml(INTERACTIVE_KIT_TOML).unwrap();
    // Programmatic non-finite numeric field is caught by validation.
    spec.widget[2].step = Some(f32::NAN);
    let report = validate_ui_screen(&spec, None, None, UiValidationConfig::default());
    assert!(!report.ok);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == UiDiagnosticCode::NonFiniteValue)
    );

    let bad_slider = r#"
[screen]
id = "bad_slider"

[[widget]]
id = "s"
kind = "slider"
anchor = "top_left"
offset = [20, 20]
size = [100, 16]
min_value = 100.0
max_value = 50.0
"#;
    let spec = parse_ui_screen_toml(bad_slider).unwrap();
    let report = validate_ui_screen(&spec, None, None, UiValidationConfig::default());
    assert!(!report.ok);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == UiDiagnosticCode::InvalidSliderConfig)
    );

    let bad_text = r#"
[screen]
id = "bad_text"

[[widget]]
id = "t"
kind = "text_input"
anchor = "top_left"
offset = [20, 20]
size = [100, 24]
max_length = 0
"#;
    let spec = parse_ui_screen_toml(bad_text).unwrap();
    let report = validate_ui_screen(&spec, None, None, UiValidationConfig::default());
    assert!(!report.ok);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == UiDiagnosticCode::InvalidTextInputConfig)
    );

    let bad_scroll = r#"
[screen]
id = "bad_scroll"

[[widget]]
id = "sv"
kind = "scroll_view"
anchor = "top_left"
offset = [20, 20]
size = [100, 60]
content_size = [0, 40]
scroll_offset = [-1, 0]
"#;
    let spec = parse_ui_screen_toml(bad_scroll).unwrap();
    let report = validate_ui_screen(&spec, None, None, UiValidationConfig::default());
    assert!(!report.ok);
    let scroll_errors = report
        .diagnostics
        .iter()
        .filter(|d| d.code == UiDiagnosticCode::InvalidScrollViewConfig)
        .count();
    assert_eq!(scroll_errors, 2);

    let non_finite_toml = r#"
[screen]
id = "nan_slider"

[[widget]]
id = "s"
kind = "slider"
anchor = "top_left"
offset = [20, 20]
size = [100, 16]
min_value = nan
max_value = 10.0
"#;
    assert!(parse_ui_screen_toml(non_finite_toml).is_err());
}

const TAB_ORDER_TOML: &str = r#"
[screen]
id = "tabs"
layer = "menu"
default_focus = "b2"

[[widget]]
id = "b2"
kind = "button"
anchor = "top_left"
offset = [20, 20]
size = [100, 24]
tab_index = 1

[[widget]]
id = "b1"
kind = "button"
anchor = "top_left"
offset = [20, 60]
size = [100, 24]
tab_index = 2

[[widget]]
id = "b0"
kind = "button"
anchor = "top_left"
offset = [20, 100]
size = [100, 24]
tab_index = 1

[[widget]]
id = "disabled"
kind = "button"
anchor = "top_left"
offset = [20, 140]
size = [100, 24]
enabled = false

[[widget]]
id = "hidden"
kind = "button"
anchor = "top_left"
offset = [20, 180]
size = [100, 24]
visible = false

[[widget]]
id = "not_focusable"
kind = "button"
anchor = "top_left"
offset = [20, 220]
size = [100, 24]
focusable = false

[[widget]]
id = "nodefault"
kind = "button"
anchor = "top_left"
offset = [20, 260]
size = [100, 24]
tab_index = 0
"#;

#[test]
fn router_tab_order_is_canonical_and_cycles_with_wrap_and_shift() {
    let spec = parse_ui_screen_toml(TAB_ORDER_TOML).unwrap();
    let layout = solve_layout(&spec, 640, 360, LayoutOptions::default());
    let mut router = UiEventRouter::new(&spec, &layout);

    assert_eq!(
        router.tab_order(),
        &[
            "nodefault".to_string(),
            "b2".to_string(),
            "b0".to_string(),
            "b1".to_string()
        ]
    );
    assert_eq!(router.focused_id(), Some("b2"));

    let tab = UiKeyEvent::new(UiKey::Tab);
    assert_eq!(
        router.handle_key(tab, &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: Some("b2".to_string()),
            to: "b0".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(
        router.handle_key(tab, &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: Some("b0".to_string()),
            to: "b1".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(
        router.handle_key(tab, &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: Some("b1".to_string()),
            to: "nodefault".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(
        router.handle_key(tab, &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: Some("nodefault".to_string()),
            to: "b2".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::shifted(UiKey::Tab), &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: Some("b2".to_string()),
            to: "nodefault".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(router.focused_id(), Some("nodefault"));

    // A single candidate produces a stable unchanged event.
    let single = r#"
[screen]
id = "single"

[[widget]]
id = "only"
kind = "button"
anchor = "top_left"
offset = [20, 20]
size = [100, 24]
"#;
    let spec = parse_ui_screen_toml(single).unwrap();
    let layout = solve_layout(&spec, 320, 180, LayoutOptions::default());
    let mut one = UiEventRouter::new(&spec, &layout);
    assert_eq!(
        one.handle_key(tab, &layout),
        vec![UiRoutedEvent::FocusUnchanged {
            focused: Some("only".to_string()),
        }]
    );
}

const KEY_ROUTING_TOML: &str = r#"
[screen]
id = "keys"
layer = "menu"
default_focus = "btn_ok"

[[widget]]
id = "btn_ok"
kind = "button"
anchor = "top_left"
offset = [16, 16]
size = [100, 24]
action = "menu.ok"
nav = { down = "name", right = "btn_right" }

[[widget]]
id = "name"
kind = "text_input"
anchor = "top_left"
offset = [16, 60]
size = [160, 24]
max_length = 8
action = "form.submit"

[[widget]]
id = "btn_right"
kind = "button"
anchor = "top_left"
offset = [150, 16]
size = [100, 24]
action = "menu.right"
"#;

#[test]
fn router_routes_keyboard_focus_confirm_cancel_nav_and_text_editing() {
    let spec = parse_ui_screen_toml(KEY_ROUTING_TOML).unwrap();
    let layout = solve_layout(&spec, 640, 360, LayoutOptions::default());
    let mut router = UiEventRouter::new(&spec, &layout);
    assert_eq!(router.focused_id(), Some("btn_ok"));

    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Enter), &layout),
        vec![UiRoutedEvent::Activated {
            widget_id: "btn_ok".to_string(),
            action: Some("menu.ok".to_string()),
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::ArrowDown), &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: Some("btn_ok".to_string()),
            to: "name".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(router.focused_id(), Some("name"));
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Character('a')), &layout),
        vec![UiRoutedEvent::TextInputChar {
            widget_id: "name".to_string(),
            ch: 'a',
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Backspace), &layout),
        vec![UiRoutedEvent::TextInputEdit {
            widget_id: "name".to_string(),
            key: UiKey::Backspace,
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Delete), &layout),
        vec![UiRoutedEvent::TextInputEdit {
            widget_id: "name".to_string(),
            key: UiKey::Delete,
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Home), &layout),
        vec![UiRoutedEvent::TextInputEdit {
            widget_id: "name".to_string(),
            key: UiKey::Home,
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::End), &layout),
        vec![UiRoutedEvent::TextInputEdit {
            widget_id: "name".to_string(),
            key: UiKey::End,
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Space), &layout),
        vec![UiRoutedEvent::Activated {
            widget_id: "name".to_string(),
            action: Some("form.submit".to_string()),
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Escape), &layout),
        vec![UiRoutedEvent::Cancelled {
            focused: Some("name".to_string()),
        }]
    );
    assert_eq!(router.focused_id(), None);

    // Tab from no focus lands on first tab-order widget.
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Tab), &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: None,
            to: "btn_ok".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::ArrowRight), &layout),
        vec![UiRoutedEvent::FocusChanged {
            from: Some("btn_ok".to_string()),
            to: "btn_right".to_string(),
            slot_index: None,
        }]
    );
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::Character('z')), &layout),
        vec![UiRoutedEvent::KeyDelivered {
            widget_id: "btn_right".to_string(),
            key: UiKey::Character('z'),
        }]
    );
    // No directional neighbor upward from the aligned button pair.
    assert_eq!(
        router.handle_key(UiKeyEvent::new(UiKey::ArrowUp), &layout),
        vec![UiRoutedEvent::FocusUnchanged {
            focused: Some("btn_right".to_string()),
        }]
    );
}

const POINTER_TOML: &str = r#"
[screen]
id = "pointer"
layer = "menu"
safe_margin_px = 8
default_focus = "vol"

[[widget]]
id = "btn"
kind = "button"
anchor = "top_left"
offset = [20, 20]
size = [100, 30]
action = "menu.play"

[[widget]]
id = "overlay"
kind = "panel"
anchor = "top_left"
offset = [60, 20]
size = [100, 30]
z_index = 5

[[widget]]
id = "scroll"
kind = "scroll_view"
anchor = "top_left"
offset = [20, 80]
size = [100, 60]
content_size = [300, 260]
scroll_offset = [0, 0]

[[widget]]
id = "vol"
kind = "slider"
anchor = "top_left"
offset = [20, 160]
size = [100, 16]
min_value = 0.0
max_value = 100.0
value = 0.0
step = 10.0
action = "settings.volume"
"#;

#[test]
fn router_pointer_hit_testing_focus_click_wheel_and_slider_drag() {
    let spec = parse_ui_screen_toml(POINTER_TOML).unwrap();
    let layout = solve_layout(&spec, 640, 360, LayoutOptions::default());
    let mut router = UiEventRouter::new(&spec, &layout);
    assert_eq!(router.focused_id(), Some("vol"));

    // Clicking the unobstructed button focuses it, captures, then emits Clicked on release.
    let down = router.handle_pointer(UiPointerEvent::down(30, 30), &layout);
    assert_eq!(
        down,
        vec![
            UiRoutedEvent::HoverChanged {
                from: None,
                to: Some("btn".to_string()),
            },
            UiRoutedEvent::FocusChanged {
                from: Some("vol".to_string()),
                to: "btn".to_string(),
                slot_index: None,
            },
            UiRoutedEvent::PointerDown {
                widget_id: "btn".to_string(),
                button: 0,
            },
        ]
    );
    assert_eq!(router.captured_id(), Some("btn"));
    assert_eq!(
        router.handle_pointer(UiPointerEvent::up(30, 30), &layout),
        vec![
            UiRoutedEvent::Clicked {
                widget_id: "btn".to_string(),
                action: Some("menu.play".to_string()),
            },
            UiRoutedEvent::PointerUp {
                widget_id: Some("btn".to_string()),
            },
        ]
    );
    assert_eq!(router.captured_id(), None);

    // Higher z-index overlay wins hit-testing over overlapping button.
    let overlay_down = router.handle_pointer(UiPointerEvent::down(70, 30), &layout);
    assert!(overlay_down.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::PointerDown { widget_id, .. } if widget_id == "overlay"
    )));
    assert!(overlay_down.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::HoverChanged { to: Some(id), .. } if id == "overlay"
    )));
    assert_eq!(router.captured_id(), Some("overlay"));
    assert_eq!(router.focused_id(), Some("btn"));
    let overlay_up = router.handle_pointer(UiPointerEvent::up(70, 30), &layout);
    assert!(overlay_up.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::Clicked { widget_id, action: None } if widget_id == "overlay"
    )));

    // Click outside clears focus and capture.
    let outside = router.handle_pointer(UiPointerEvent::down(5, 5), &layout);
    assert!(outside.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::FocusCleared { from } if from == "btn"
    )));
    assert_eq!(router.focused_id(), None);
    assert_eq!(router.captured_id(), None);

    // Wheel scrolls the scroll view and clamps against content size.
    assert_eq!(
        router.handle_pointer(UiPointerEvent::wheel(30, 90, 40, 30), &layout),
        vec![UiRoutedEvent::Scrolled {
            widget_id: "scroll".to_string(),
            delta_x: 40,
            delta_y: 30,
            offset_x: 40,
            offset_y: 30,
        }]
    );
    assert_eq!(
        router.handle_pointer(UiPointerEvent::wheel(30, 90, 500, 500), &layout),
        vec![UiRoutedEvent::Scrolled {
            widget_id: "scroll".to_string(),
            delta_x: 500,
            delta_y: 500,
            offset_x: 200,
            offset_y: 200,
        }]
    );
    assert!(
        router
            .handle_pointer(UiPointerEvent::wheel(30, 30, 10, 10), &layout)
            .is_empty()
    );

    // Slider press + drag + release produces snapped deterministic values.
    let slider_down = router.handle_pointer(UiPointerEvent::down(50, 165), &layout);
    assert!(slider_down.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::FocusChanged { to, .. } if to == "vol"
    )));
    assert!(slider_down.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::ValueChanged { widget_id, value, ratio }
            if widget_id == "vol" && (*value - 30.0).abs() < 1e-6 && (*ratio - 0.3).abs() < 1e-6
    )));
    assert_eq!(router.captured_id(), Some("vol"));

    let slider_move = router.handle_pointer(UiPointerEvent::move_to(90, 165), &layout);
    assert_eq!(slider_move.len(), 1);
    assert!(matches!(
        &slider_move[0],
        UiRoutedEvent::ValueChanged { widget_id, value, ratio }
            if widget_id == "vol" && (*value - 70.0).abs() < 1e-6 && (*ratio - 0.7).abs() < 1e-6
    ));
    assert_eq!(
        router.handle_pointer(UiPointerEvent::up(90, 165), &layout),
        vec![
            UiRoutedEvent::Clicked {
                widget_id: "vol".to_string(),
                action: Some("settings.volume".to_string()),
            },
            UiRoutedEvent::PointerUp {
                widget_id: Some("vol".to_string()),
            },
        ]
    );
    assert_eq!(router.captured_id(), None);

    // Dragging outside the slider rect clamps to max.
    let clamp_down = router.handle_pointer(UiPointerEvent::down(60, 165), &layout);
    assert!(clamp_down.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::ValueChanged { value, .. } if (*value - 40.0).abs() < 1e-6
    )));
    let clamp_move = router.handle_pointer(UiPointerEvent::move_to(200, 165), &layout);
    assert!(clamp_move.iter().any(|ev| matches!(
        ev,
        UiRoutedEvent::ValueChanged { widget_id, value, ratio }
            if widget_id == "vol" && (*value - 100.0).abs() < 1e-6 && (*ratio - 1.0).abs() < 1e-6
    )));
    assert!(
        clamp_move
            .iter()
            .any(|ev| matches!(ev, UiRoutedEvent::HoverChanged { to: None, .. }))
    );
    let clamp_up = router.handle_pointer(UiPointerEvent::up(200, 165), &layout);
    assert_eq!(
        clamp_up,
        vec![UiRoutedEvent::PointerUp {
            widget_id: Some("vol".to_string()),
        }]
    );
    assert_eq!(router.captured_id(), None);

    // Hover transitions are deterministic and Leave clears hover.
    assert_eq!(
        router.handle_pointer(UiPointerEvent::move_to(30, 30), &layout),
        vec![UiRoutedEvent::HoverChanged {
            from: None,
            to: Some("btn".to_string()),
        }]
    );
    assert_eq!(
        router.handle_pointer(UiPointerEvent::Leave, &layout),
        vec![UiRoutedEvent::HoverChanged {
            from: Some("btn".to_string()),
            to: None,
        }]
    );
}

#[test]
fn router_repeated_replay_is_bit_identical() {
    let spec = parse_ui_screen_toml(POINTER_TOML).unwrap();
    let layout = solve_layout(&spec, 640, 360, LayoutOptions::default());
    let key_spec = parse_ui_screen_toml(KEY_ROUTING_TOML).unwrap();
    let key_layout = solve_layout(&key_spec, 640, 360, LayoutOptions::default());

    let key_script = [
        UiKeyEvent::new(UiKey::Enter),
        UiKeyEvent::new(UiKey::ArrowDown),
        UiKeyEvent::new(UiKey::Character('x')),
        UiKeyEvent::new(UiKey::Backspace),
        UiKeyEvent::new(UiKey::Escape),
        UiKeyEvent::new(UiKey::Tab),
        UiKeyEvent::shifted(UiKey::Tab),
    ];
    let pointer_script = [
        UiPointerEvent::move_to(70, 30),
        UiPointerEvent::down(30, 30),
        UiPointerEvent::up(30, 30),
        UiPointerEvent::down(50, 165),
        UiPointerEvent::move_to(90, 165),
        UiPointerEvent::up(90, 165),
        UiPointerEvent::wheel(30, 90, 120, 90),
        UiPointerEvent::down(5, 5),
        UiPointerEvent::Leave,
    ];

    let run = || {
        let mut key_router = UiEventRouter::new(&key_spec, &key_layout);
        let mut pointer_router = UiEventRouter::new(&spec, &layout);
        let mut trace = Vec::new();
        for ev in key_script {
            trace.push(key_router.handle_key(ev, &key_layout));
        }
        for ev in pointer_script {
            trace.push(pointer_router.handle_pointer(ev, &layout));
        }
        trace
    };

    let first = run();
    let second = run();
    assert_eq!(first, second);
    let first_json = serde_json::to_string(&first).unwrap();
    let second_json = serde_json::to_string(&second).unwrap();
    assert_eq!(first_json, second_json);
}
