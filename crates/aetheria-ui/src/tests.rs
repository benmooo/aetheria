use std::collections::BTreeMap;

use aetheria_perception::{DrawLayer, DrawShape, FONT_HEIGHT, Rgba8, measure_text_px};
use serde_json::json;

use crate::{
    IntRect, LayoutOptions, LocaleCatalog, LocaleTable, UiAnchor, UiDataContext, UiDiagnosticCode,
    UiDrawShape, UiFocusEvent, UiFocusState, UiLayer, UiNavAction, UiValidationConfig,
    UiWidgetKind, measure_text_px_scaled, parse_hex_rgba8, parse_ui_screen_toml, solve_layout,
    ui_screen_json_schema, validate_ui_screen,
};

const SPEC_HUD_TOML: &str = r##"
[screen]
id = "hud"
layer = "hud"
safe_margin_px = 12
blocks_gameplay_input = false

[[widget]]
id = "hp_bar"
kind = "bar"
anchor = "top_left"
offset = [12, 12]
size = [160, 16]
bind_value = "player.hp_bp"
bind_max = "player.max_hp_bp"
label_key = "hud.hp"
fg_hex = "#EF4444"
bg_hex = "#1E293B"

[[widget]]
id = "pause_hint"
kind = "label"
anchor = "top_right"
offset = [-12, 12]
text_key = "hud.pause_hint"
font_size_px = 12
"##;

#[test]
fn parses_spec_hud_toml_and_schema() {
    let spec = parse_ui_screen_toml(SPEC_HUD_TOML).expect("spec HUD TOML must parse");
    assert_eq!(spec.screen.id, "hud");
    assert_eq!(spec.screen.layer, UiLayer::Hud);
    assert_eq!(spec.screen.safe_margin_px, 12);
    assert!(!spec.screen.blocks_gameplay_input);
    assert_eq!(spec.widget.len(), 2);
    assert_eq!(spec.widget[0].kind, UiWidgetKind::Bar);
    assert_eq!(spec.widget[0].anchor, UiAnchor::TopLeft);
    assert_eq!(spec.widget[1].kind, UiWidgetKind::Label);
    assert_eq!(spec.widget[1].anchor, UiAnchor::TopRight);
    assert_eq!(spec.widget[1].offset, [-12, 12]);

    let schema = ui_screen_json_schema();
    assert_eq!(
        schema.get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert!(
        schema
            .get("properties")
            .and_then(|v| v.get("screen"))
            .is_some()
    );
}

#[test]
fn rejects_unknown_fields_in_screen_and_widget() {
    let bad_screen = r#"
[screen]
id = "hud"
bogus = true
"#;
    assert!(parse_ui_screen_toml(bad_screen).is_err());

    let bad_widget = r#"
[screen]
id = "hud"

[[widget]]
id = "w1"
kind = "label"
unknown_prop = 42
"#;
    assert!(parse_ui_screen_toml(bad_widget).is_err());

    let bad_nav = r#"
[screen]
id = "hud"

[[widget]]
id = "b1"
kind = "button"
nav = { up = "b1", diagonal = "b2" }
"#;
    assert!(parse_ui_screen_toml(bad_nav).is_err());
}

#[test]
fn hex_color_parsing() {
    assert_eq!(
        parse_hex_rgba8("#F0A").unwrap(),
        Rgba8::new(255, 0, 170, 255)
    );
    assert_eq!(
        parse_hex_rgba8("#F0A8").unwrap(),
        Rgba8::new(255, 0, 170, 136)
    );
    assert_eq!(
        parse_hex_rgba8("#EF4444").unwrap(),
        Rgba8::new(0xEF, 0x44, 0x44, 255)
    );
    assert_eq!(
        parse_hex_rgba8("1E293B80").unwrap(),
        Rgba8::new(0x1E, 0x29, 0x3B, 0x80)
    );
    assert!(parse_hex_rgba8("#12345").is_err());
    assert!(parse_hex_rgba8("#GGGGGG").is_err());
}

#[test]
fn locale_table_flatten_fallback_and_args() {
    let en = LocaleTable::from_toml_str(
        r#"
[hud]
hp = "HP"
pause_hint = "ESC Pause"
score = "Score: {val}"
"#,
    )
    .expect("en locale");
    let zh = LocaleTable::from_toml_str(
        r#"
[hud]
hp = "生命"
"#,
    )
    .expect("zh locale");

    assert_eq!(zh.resolve("hud.hp", Some(&en)), ("生命".to_string(), true));
    assert_eq!(
        zh.resolve("hud.pause_hint", Some(&en)),
        ("ESC Pause".to_string(), true)
    );
    assert_eq!(
        zh.resolve("hud.missing", Some(&en)),
        ("hud.missing".to_string(), false)
    );

    let mut args = BTreeMap::new();
    args.insert("val".to_string(), "1200".to_string());
    assert_eq!(
        zh.resolve_with_args("hud.score", &args, Some(&en)),
        ("Score: 1200".to_string(), true)
    );

    let mut catalog = LocaleCatalog::new("zh-CN", "en");
    catalog.insert_table("en", en);
    catalog.insert_table("zh-CN", zh);
    assert_eq!(catalog.resolve("hud.hp"), ("生命".to_string(), true));
    assert_eq!(
        catalog.resolve("hud.pause_hint"),
        ("ESC Pause".to_string(), true)
    );
    assert_eq!(catalog.resolve("nope"), ("nope".to_string(), false));
}

#[test]
fn text_measurement_matches_perception_font_at_native_height() {
    for sample in ["", "HP", "e12", "PRESS START", "100/100"] {
        assert_eq!(
            measure_text_px_scaled(sample, FONT_HEIGHT),
            measure_text_px(sample)
        );
    }
    let (ascii_w, _) = measure_text_px_scaled("AA", 14);
    let (cjk_w, h) = measure_text_px_scaled("生命", 14);
    assert!(cjk_w > ascii_w);
    assert_eq!(h, 14);
}

#[test]
fn solve_layout_anchors_containers_and_draw_cmd_lowering() {
    let toml_src = r##"
[screen]
id = "all_widgets"
layer = "hud"
safe_margin_px = 8

[[widget]]
id = "child_a"
kind = "icon"
parent = "toolbar"
size = [20, 20]
icon = "sword"
fg_hex = "#38BDF8"

[[widget]]
id = "child_b"
kind = "icon"
parent = "toolbar"
size = [20, 20]
icon = "shield"

[[widget]]
id = "toolbar"
kind = "panel"
anchor = "bottom_center"
offset = [0, -8]
size = [60, 28]
container = "row"
padding_px = 4
gap_px = 6
border_px = 1
nine_slice_px = 4

[[widget]]
id = "hp"
kind = "bar"
anchor = "top_left"
offset = [8, 8]
size = [100, 14]
bind_value = "player.hp_bp"
bind_max = "player.max_hp_bp"
label_key = "hud.hp"

[[widget]]
id = "inv"
kind = "slot_grid"
anchor = "bottom_right"
offset = [-8, -8]
columns = 2
rows = 1
slot_size_px = [24, 24]
slot_gap_px = 4
bind_items = "inventory"

[[widget]]
id = "btn_play"
kind = "button"
anchor = "center"
size = [96, 28]
text_key = "menu.play"
action = "game.start"
"##;

    let spec = parse_ui_screen_toml(toml_src).expect("parse");
    let locale = LocaleTable::from_toml_str(
        r#"
"hud.hp" = "HP"
"menu.play" = "PLAY"
"#,
    )
    .expect("locale");

    let mut data = UiDataContext::new();
    data.set_path("player.hp_bp", json!(2500));
    data.set_path("player.max_hp_bp", json!(10000));
    data.set_path(
        "inventory",
        json!([
            { "item_id": "potion", "count": 3 },
            null
        ]),
    );

    let layout = solve_layout(
        &spec,
        640,
        360,
        LayoutOptions {
            locale: Some(&locale),
            fallback_locale: None,
            data: Some(&data),
            focused_widget: Some("inv"),
            focused_slot: Some(0),
        },
    );

    // Determinism: running twice yields identical layout & command list.
    let layout2 = solve_layout(
        &spec,
        640,
        360,
        LayoutOptions {
            locale: Some(&locale),
            fallback_locale: None,
            data: Some(&data),
            focused_widget: Some("inv"),
            focused_slot: Some(0),
        },
    );
    assert_eq!(layout, layout2);

    // Verify bottom_center toolbar & row container children resolved even though declared earlier.
    assert_eq!(
        layout.widgets["toolbar"].rect,
        IntRect::new(290, 324, 60, 28)
    );
    assert_eq!(
        layout.widgets["child_a"].rect,
        IntRect::new(294, 328, 20, 20)
    );
    assert_eq!(
        layout.widgets["child_b"].rect,
        IntRect::new(320, 328, 20, 20)
    );

    // Verify bar fill ratio is exact 2500 bp (25px of 100px).
    let bar_cmd = layout
        .commands
        .iter()
        .find(|c| c.widget_id == "hp" && matches!(c.shape, UiDrawShape::Bar { .. }))
        .expect("bar cmd");
    match &bar_cmd.shape {
        UiDrawShape::Bar {
            fill_rect,
            ratio_bp,
            ..
        } => {
            assert_eq!(*ratio_bp, 2500);
            assert_eq!(fill_rect.w, 25);
        }
        _ => unreachable!(),
    }

    // Verify SlotGrid size & focused slot 0.
    assert_eq!(layout.widgets["inv"].rect, IntRect::new(580, 328, 52, 24));
    let slots: Vec<_> = layout
        .commands
        .iter()
        .filter_map(|c| match &c.shape {
            UiDrawShape::Slot {
                slot_index,
                item_id,
                count,
                focused,
                ..
            } => Some((*slot_index, item_id.clone(), *count, *focused)),
            _ => None,
        })
        .collect();
    assert_eq!(
        slots,
        vec![
            (0, Some("potion".to_string()), Some(3), true),
            (1, None, None, false),
        ]
    );

    // Verify conversion to aetheria_perception::DrawCmd.
    let perception_cmds = layout.to_perception_draw_cmds(100);
    assert!(!perception_cmds.is_empty());
    assert!(perception_cmds.iter().all(|c| c.layer == DrawLayer::Ids));
    assert!(
        perception_cmds
            .iter()
            .any(|c| matches!(c.shape, DrawShape::Label { .. }))
    );
    assert_eq!(perception_cmds[0].seq, 100);
    assert_eq!(
        perception_cmds.last().unwrap().seq,
        100 + (perception_cmds.len() as u64 - 1)
    );
}

#[test]
fn all_nine_anchors_compute_exact_coordinates() {
    let toml_src = r#"
[screen]
id = "anchors"
safe_margin_px = 0

[[widget]]
id = "tl"
kind = "panel"
anchor = "top_left"
size = [20, 10]

[[widget]]
id = "tc"
kind = "panel"
anchor = "top_center"
size = [20, 10]

[[widget]]
id = "tr"
kind = "panel"
anchor = "top_right"
size = [20, 10]

[[widget]]
id = "cl"
kind = "panel"
anchor = "center_left"
size = [20, 10]

[[widget]]
id = "cc"
kind = "panel"
anchor = "center"
size = [20, 10]

[[widget]]
id = "cr"
kind = "panel"
anchor = "center_right"
size = [20, 10]

[[widget]]
id = "bl"
kind = "panel"
anchor = "bottom_left"
size = [20, 10]

[[widget]]
id = "bc"
kind = "panel"
anchor = "bottom_center"
size = [20, 10]

[[widget]]
id = "br"
kind = "panel"
anchor = "bottom_right"
size = [20, 10]
"#;
    let spec = parse_ui_screen_toml(toml_src).unwrap();
    let layout = solve_layout(&spec, 200, 100, LayoutOptions::default());

    assert_eq!(layout.widgets["tl"].rect, IntRect::new(0, 0, 20, 10));
    assert_eq!(layout.widgets["tc"].rect, IntRect::new(90, 0, 20, 10));
    assert_eq!(layout.widgets["tr"].rect, IntRect::new(180, 0, 20, 10));
    assert_eq!(layout.widgets["cl"].rect, IntRect::new(0, 45, 20, 10));
    assert_eq!(layout.widgets["cc"].rect, IntRect::new(90, 45, 20, 10));
    assert_eq!(layout.widgets["cr"].rect, IntRect::new(180, 45, 20, 10));
    assert_eq!(layout.widgets["bl"].rect, IntRect::new(0, 90, 20, 10));
    assert_eq!(layout.widgets["bc"].rect, IntRect::new(90, 90, 20, 10));
    assert_eq!(layout.widgets["br"].rect, IntRect::new(180, 90, 20, 10));
}

#[test]
fn focus_navigation_explicit_spatial_slot_grid_and_confirm_cancel() {
    let toml_src = r#"
[screen]
id = "pause"
layer = "menu"
default_focus = "btn_resume"

[[widget]]
id = "btn_resume"
kind = "button"
anchor = "center"
offset = [0, -40]
size = [120, 24]
action = "menu.resume"
nav = { down = "btn_settings", right = "grid" }

[[widget]]
id = "btn_settings"
kind = "button"
anchor = "center"
offset = [0, 0]
size = [120, 24]
action = "menu.settings"

[[widget]]
id = "btn_disabled"
kind = "button"
anchor = "center"
offset = [0, 32]
size = [120, 24]
enabled = false
action = "menu.disabled"

[[widget]]
id = "btn_quit"
kind = "button"
anchor = "center"
offset = [0, 64]
size = [120, 24]
action = "menu.quit"

[[widget]]
id = "grid"
kind = "slot_grid"
anchor = "center"
offset = [140, -20]
columns = 2
rows = 2
slot_size_px = [20, 20]
slot_gap_px = 4
action = "inventory.use"
"#;
    let spec = parse_ui_screen_toml(toml_src).unwrap();
    let layout = solve_layout(&spec, 640, 360, LayoutOptions::default());
    let mut focus = UiFocusState::initialize(&spec, &layout);
    assert_eq!(focus.focused_id.as_deref(), Some("btn_resume"));

    // Explicit nav down.
    assert_eq!(
        focus.handle_action(UiNavAction::NavDown, &layout),
        UiFocusEvent::FocusChanged {
            from: Some("btn_resume".to_string()),
            to: "btn_settings".to_string(),
            slot_index: None,
        }
    );

    // Spatial fallback skips disabled button and lands on btn_quit.
    assert_eq!(
        focus.handle_action(UiNavAction::NavDown, &layout),
        UiFocusEvent::FocusChanged {
            from: Some("btn_settings".to_string()),
            to: "btn_quit".to_string(),
            slot_index: None,
        }
    );

    // Confirm emits logical action.
    assert_eq!(
        focus.handle_action(UiNavAction::Confirm, &layout),
        UiFocusEvent::Confirmed {
            widget_id: "btn_quit".to_string(),
            action: Some("menu.quit".to_string()),
            slot_index: None,
        }
    );

    // Move back up twice -> btn_resume, then explicit right -> grid slot 0.
    focus.handle_action(UiNavAction::NavUp, &layout);
    focus.handle_action(UiNavAction::NavUp, &layout);
    assert_eq!(
        focus.handle_action(UiNavAction::NavRight, &layout),
        UiFocusEvent::FocusChanged {
            from: Some("btn_resume".to_string()),
            to: "grid".to_string(),
            slot_index: Some(0),
        }
    );

    // Internal SlotGrid navigation: right -> slot 1, down -> slot 3, left -> slot 2.
    assert_eq!(
        focus.handle_action(UiNavAction::NavRight, &layout),
        UiFocusEvent::FocusChanged {
            from: Some("grid".to_string()),
            to: "grid".to_string(),
            slot_index: Some(1),
        }
    );
    assert_eq!(
        focus.handle_action(UiNavAction::NavDown, &layout),
        UiFocusEvent::FocusChanged {
            from: Some("grid".to_string()),
            to: "grid".to_string(),
            slot_index: Some(3),
        }
    );
    assert_eq!(
        focus.handle_action(UiNavAction::Confirm, &layout),
        UiFocusEvent::Confirmed {
            widget_id: "grid".to_string(),
            action: Some("inventory.use".to_string()),
            slot_index: Some(3),
        }
    );

    // Cancel returns Cancelled event.
    assert_eq!(
        focus.handle_action(UiNavAction::Cancel, &layout),
        UiFocusEvent::Cancelled {
            focused: Some("grid".to_string()),
        }
    );
}

#[test]
fn validate_clean_hud_has_zero_center_occlusion() {
    let spec = parse_ui_screen_toml(SPEC_HUD_TOML).unwrap();
    let en = LocaleTable::from_toml_str(
        r#"
[hud]
hp = "HP"
pause_hint = "ESC: Pause"
"#,
    )
    .unwrap();
    let report = validate_ui_screen(&spec, Some(&en), None, UiValidationConfig::default());
    assert!(report.ok, "unexpected errors: {:?}", report.diagnostics);
    assert_eq!(report.center_occlusion_pct, 0.0);
    assert!(report.missing_i18n_keys.is_empty());
    assert!(report.out_of_bounds_widgets.is_empty());
    assert!(report.clipped_text_widgets.is_empty());
    assert!(report.overlapping_button_pairs.is_empty());
}

#[test]
fn validate_detects_occlusion_union_oob_clipping_overlap_and_i18n() {
    let toml_src = r##"
[screen]
id = "broken"
layer = "hud"
safe_margin_px = 12

[[widget]]
id = "occ_a"
kind = "panel"
anchor = "center"
offset = [-10, 0]
size = [100, 100]

[[widget]]
id = "occ_b"
kind = "panel"
anchor = "center"
offset = [10, 0]
size = [100, 100]

[[widget]]
id = "oob"
kind = "panel"
anchor = "top_right"
offset = [20, 0]
size = [60, 20]

[[widget]]
id = "clipped"
kind = "label"
anchor = "bottom_left"
offset = [12, -12]
size = [20, 12]
text = "THIS LABEL IS WAY TOO LONG"
font_size_px = 12

[[widget]]
id = "btn_1"
kind = "button"
anchor = "top_left"
offset = [20, 20]
size = [80, 24]
text_key = "missing.one"

[[widget]]
id = "btn_2"
kind = "button"
anchor = "top_left"
offset = [60, 30]
size = [80, 24]
text_key = "present.key"
fg_hex = "#NOTHEX"

[[widget]]
id = "orphan"
kind = "icon"
parent = "ghost"
nav = { up = "nowhere" }
"##;

    let spec = parse_ui_screen_toml(toml_src).unwrap();
    let locale = LocaleTable::from_toml_str(r#""present.key" = "OK""#).unwrap();
    // Viewport 400x400 with center_zone_pct = 50 -> safe zone is 200x200 = 40,000 px².
    // occ_a: x in [140, 240], y in [150, 250]
    // occ_b: x in [160, 260], y in [150, 250]
    // Union: x in [140, 260] (120px) × y in [150, 250] (100px) = 12,000 px² -> EXACTLY 30.0%!
    let report = validate_ui_screen(
        &spec,
        Some(&locale),
        None,
        UiValidationConfig {
            viewport_w: 400,
            viewport_h: 400,
            center_zone_pct: 50,
            max_center_occlusion_pct: 15.0,
        },
    );

    assert!(!report.ok);
    assert_eq!(report.center_safe_zone, IntRect::new(100, 100, 200, 200));
    // Verify union area did NOT double-count overlap (also verify btn_1/btn_2 outside center zone).
    assert_eq!(report.center_occlusion_pct, 30.0);
    assert_eq!(report.out_of_bounds_widgets, vec!["oob"]);
    assert_eq!(report.clipped_text_widgets, vec!["btn_1", "clipped"]);
    assert_eq!(
        report.overlapping_button_pairs,
        vec![("btn_1".to_string(), "btn_2".to_string())]
    );
    assert_eq!(report.missing_i18n_keys, vec!["missing.one"]);

    let codes: Vec<UiDiagnosticCode> = report.diagnostics.iter().map(|d| d.code).collect();
    assert!(codes.contains(&UiDiagnosticCode::CenterOcclusionExceeded));
    assert!(codes.contains(&UiDiagnosticCode::OutOfBounds));
    assert!(codes.contains(&UiDiagnosticCode::ClippedText));
    assert!(codes.contains(&UiDiagnosticCode::OverlappingButtons));
    assert!(codes.contains(&UiDiagnosticCode::MissingI18nKey));
    assert!(codes.contains(&UiDiagnosticCode::InvalidColor));
    assert!(codes.contains(&UiDiagnosticCode::MissingParent));
    assert!(codes.contains(&UiDiagnosticCode::InvalidNavTarget));
}
