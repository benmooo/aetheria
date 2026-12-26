use aetheria_perception::{DrawShape, Rgba8};

use crate::{
    IntRect, LayoutOptions, LocaleTable, RichTextSpan, UiAlignItems, UiDiagnosticSeverity,
    UiDrawShape, UiEasing, UiJustifyContent, UiTweenDef, UiTweenKind, UiTweenState,
    UiValidationConfig, apply_tween_to_rect, compute_nine_slice_patches, evaluate_tween,
    evaluate_tweens, parse_rich_text, parse_ui_screen_toml, solve_layout, solve_layout_at_tick,
    validate_ui_screen,
};

#[test]
fn nine_slice_patches_exact_and_clamped() {
    let patches = compute_nine_slice_patches(IntRect::new(10, 20, 100, 50), [4, 6, 8, 5]);
    assert_eq!(patches[0], IntRect::new(10, 20, 5, 4)); // TL
    assert_eq!(patches[1], IntRect::new(15, 20, 89, 4)); // T
    assert_eq!(patches[2], IntRect::new(104, 20, 6, 4)); // TR
    assert_eq!(patches[3], IntRect::new(10, 24, 5, 38)); // L
    assert_eq!(patches[4], IntRect::new(15, 24, 89, 38)); // C
    assert_eq!(patches[5], IntRect::new(104, 24, 6, 38)); // R
    assert_eq!(patches[6], IntRect::new(10, 62, 5, 8)); // BL
    assert_eq!(patches[7], IntRect::new(15, 62, 89, 8)); // B
    assert_eq!(patches[8], IntRect::new(104, 62, 6, 8)); // BR

    // Total area across all 9 patches equals outer rect area even when borders exceed rect size.
    let small = IntRect::new(0, 0, 6, 4);
    let clamped = compute_nine_slice_patches(small, [10, 10, 10, 10]);
    let sum_area: i32 = clamped.iter().map(|r| r.w * r.h).sum();
    assert_eq!(sum_area, small.w * small.h);
    assert_eq!(clamped[4].w, 0);
    assert_eq!(clamped[4].h, 0);
}

#[test]
fn nine_slice_panel_and_legacy_backwards_compat() {
    let src = r##"
[screen]
id = "ns_test"
layer = "hud"

[[widget]]
id = "modern"
kind = "panel"
anchor = "top_left"
offset = [10, 10]
size = [80, 40]
bg_hex = "#1E293B"
border_hex = "#38BDF8"
nine_slice = { border_px = [4, 5, 6, 3], texture = "ui_frame", tile_center = true }

[[widget]]
id = "legacy"
kind = "panel"
anchor = "top_left"
offset = [100, 10]
size = [80, 40]
bg_hex = "#0F172A"
border_px = 1
nine_slice_px = 4
"##;
    let spec = parse_ui_screen_toml(src).expect("parse nine-slice TOML");
    assert_eq!(
        spec.widget[0].effective_nine_slice_border(),
        Some([4, 5, 6, 3])
    );
    assert_eq!(
        spec.widget[1].effective_nine_slice_border(),
        Some([4, 4, 4, 4])
    );

    let layout = solve_layout(&spec, 320, 180, LayoutOptions::default());
    let modern_cmd = layout
        .commands
        .iter()
        .find(|c| c.widget_id == "modern")
        .expect("modern cmd");
    match &modern_cmd.shape {
        UiDrawShape::NineSlice {
            border_px,
            texture,
            tile_center,
            patches,
            ..
        } => {
            assert_eq!(*border_px, [4, 5, 6, 3]);
            assert_eq!(texture.as_deref(), Some("ui_frame"));
            assert!(*tile_center);
            assert_eq!(patches[4], IntRect::new(13, 14, 72, 30));
        }
        other => panic!("expected NineSlice shape, got {other:?}"),
    }

    let legacy_cmd = layout
        .commands
        .iter()
        .find(|c| c.widget_id == "legacy")
        .expect("legacy cmd");
    assert!(matches!(
        legacy_cmd.shape,
        UiDrawShape::Panel {
            nine_slice_px: Some(4),
            ..
        }
    ));

    let draw_cmds = layout.to_perception_draw_cmds(0);
    assert!(
        draw_cmds
            .iter()
            .any(|c| matches!(c.shape, DrawShape::FillRect { .. }))
    );
    assert!(
        draw_cmds
            .iter()
            .any(|c| matches!(c.shape, DrawShape::StrokeRect { .. }))
    );
}

#[test]
fn flex_row_column_grow_justify_align_and_hidden_reflow() {
    let src = r##"
[screen]
id = "flex_test"
layer = "menu"

[[widget]]
id = "row"
kind = "panel"
anchor = "top_left"
offset = [0, 0]
size = [200, 40]
container = "flex_row"
justify = "space_between"
align = "center"
padding_sides_px = [4, 10, 4, 10]
gap_px = 4

[[widget]]
id = "a"
kind = "panel"
parent = "row"
size = [20, 10]

[[widget]]
id = "hidden"
kind = "panel"
parent = "row"
size = [30, 10]
visible = false

[[widget]]
id = "b"
kind = "panel"
parent = "row"
size = [20, 20]

[[widget]]
id = "grow_row"
kind = "panel"
anchor = "top_left"
offset = [0, 50]
size = [100, 20]
container = "flex_row"
align = "stretch"
gap_px = 0

[[widget]]
id = "g1"
kind = "panel"
parent = "grow_row"
size = [10, 8]
flex_grow = 1

[[widget]]
id = "g2"
kind = "panel"
parent = "grow_row"
size = [10, 8]
flex_grow = 2

[[widget]]
id = "col"
kind = "panel"
anchor = "top_left"
offset = [0, 80]
size = [60, 100]
container = "flex_column"
justify = "end"
align = "end"
padding_px = 5
gap_px = 6

[[widget]]
id = "c1"
kind = "panel"
parent = "col"
size = [20, 12]

[[widget]]
id = "c2"
kind = "panel"
parent = "col"
size = [30, 18]
"##;
    let spec = parse_ui_screen_toml(src).expect("parse flex TOML");
    assert_eq!(spec.widget[0].justify, Some(UiJustifyContent::SpaceBetween));
    assert_eq!(spec.widget[0].align, Some(UiAlignItems::Center));
    let layout = solve_layout(&spec, 320, 240, LayoutOptions::default());

    // Inner row rect: x=10..190 (w=180), y=4..36 (h=32). Hidden child skipped.
    // a: w=20, h=10 centered vertically => y=4 + (32-10)/2 = 15, x=10.
    // b: w=20, h=20 centered vertically => y=4 + (32-20)/2 = 10, x=190-20 = 170.
    assert_eq!(layout.widgets["a"].rect, IntRect::new(10, 15, 20, 10));
    assert_eq!(layout.widgets["b"].rect, IntRect::new(170, 10, 20, 20));

    // grow_row: w=100, free=80 split 1:2 => 26 + 1 remainder = 27, and 53. Height stretched to 20.
    assert_eq!(layout.widgets["g1"].rect, IntRect::new(0, 50, 37, 20));
    assert_eq!(layout.widgets["g2"].rect, IntRect::new(37, 50, 63, 20));

    // col inner: x=5..55 (w=50), y=85..175 (h=90). c1+gap+c2 = 12+6+18 = 36 => starts at 85+54=139.
    assert_eq!(layout.widgets["c1"].rect, IntRect::new(35, 139, 20, 12));
    assert_eq!(layout.widgets["c2"].rect, IntRect::new(25, 157, 30, 18));
}

#[test]
fn grid_container_distributes_cells_deterministically() {
    let src = r##"
[screen]
id = "grid_test"
layer = "menu"

[[widget]]
id = "grid"
kind = "panel"
anchor = "top_left"
offset = [0, 0]
size = [104, 54]
container = "grid"
grid_columns = 2
grid_gap_px = [4, 6]
align = "stretch"

[[widget]]
id = "k0"
kind = "panel"
parent = "grid"

[[widget]]
id = "k1"
kind = "panel"
parent = "grid"

[[widget]]
id = "k2"
kind = "panel"
parent = "grid"
"##;
    let spec = parse_ui_screen_toml(src).expect("parse grid TOML");
    let layout = solve_layout(&spec, 200, 100, LayoutOptions::default());
    // col width = (104 - 4) / 2 = 50, row height = (54 - 6) / 2 = 24.
    assert_eq!(layout.widgets["k0"].rect, IntRect::new(0, 0, 50, 24));
    assert_eq!(layout.widgets["k1"].rect, IntRect::new(54, 0, 50, 24));
    assert_eq!(layout.widgets["k2"].rect, IntRect::new(0, 30, 50, 24));
}

#[test]
fn deterministic_tweens_fade_slide_scale_pop_and_easing() {
    let fade = UiTweenDef {
        kind: UiTweenKind::Fade {
            from_alpha_bp: 0,
            to_alpha_bp: 10_000,
        },
        delay_ticks: 4,
        duration_ticks: 10,
        easing: UiEasing::Linear,
    };
    let s_pre = evaluate_tween(&fade, 2);
    assert_eq!(s_pre.alpha_bp, 0);
    assert!(!s_pre.complete);
    let s_mid = evaluate_tween(&fade, 9);
    assert_eq!(s_mid.alpha_bp, 5_000);
    assert!(!s_mid.complete);
    let s_end = evaluate_tween(&fade, 14);
    assert_eq!(s_end.alpha_bp, 10_000);
    assert!(s_end.complete);

    let pop = UiTweenDef {
        kind: UiTweenKind::ScalePop {
            from_scale_bp: 5_000,
            to_scale_bp: 10_000,
        },
        delay_ticks: 0,
        duration_ticks: 10,
        easing: UiEasing::EaseOutBack,
    };
    // EaseOutBack overshoots past 10_000 mid-flight then settles cleanly at 10_000.
    let s_over = evaluate_tween(&pop, 6);
    assert!(
        s_over.scale_bp > 10_000,
        "expected overshoot, got {}",
        s_over.scale_bp
    );
    assert_eq!(evaluate_tween(&pop, 10).scale_bp, 10_000);

    let slide = UiTweenDef {
        kind: UiTweenKind::Slide {
            from_offset: [-20, 10],
            to_offset: [0, 0],
        },
        delay_ticks: 0,
        duration_ticks: 0,
        easing: UiEasing::EaseOutQuad,
    };
    assert_eq!(evaluate_tween(&slide, 0).offset_px, [0, 0]);
    assert!(evaluate_tween(&slide, 0).complete);

    let state = UiTweenState::new(100);
    let combined = state.evaluate_all(&[fade, slide], 109);
    assert_eq!(combined.alpha_bp, 5_000);
    assert_eq!(combined.offset_px, [0, 0]);
    assert!(!combined.complete);

    let scaled = apply_tween_to_rect(IntRect::new(100, 100, 40, 20), evaluate_tweens(&[pop], 0));
    assert_eq!(scaled, IntRect::new(110, 105, 20, 10));

    // Layout replay determinism with solve_layout_at_tick.
    let spec = parse_ui_screen_toml(
        r##"
[screen]
id = "tw"
layer = "hud"

[[widget]]
id = "toast"
kind = "panel"
anchor = "top_left"
offset = [20, 20]
size = [100, 24]
bg_hex = "#1E293B"
tweens = [
  { kind = "fade", from_alpha_bp = 0, to_alpha_bp = 10000, duration_ticks = 10, easing = "linear" },
  { kind = "slide", from_offset = [0, -10], to_offset = [0, 0], duration_ticks = 10, easing = "linear" },
]
"##,
    )
    .unwrap();
    let a = solve_layout_at_tick(&spec, 320, 180, LayoutOptions::default(), 5);
    let b = solve_layout_at_tick(&spec, 320, 180, LayoutOptions::default(), 5);
    assert_eq!(a, b);
    assert_eq!(a.widgets["toast"].rect, IntRect::new(20, 15, 100, 24));
    match &a.commands[0].shape {
        UiDrawShape::Panel { fill, .. } => assert_eq!(fill.a, 127),
        other => panic!("expected Panel, got {other:?}"),
    }
}

#[test]
fn rich_text_parser_measurement_and_lowering() {
    let rt = parse_rich_text("[icon=coin] [b][color=#FACC15]100[/color][/b] [[OK]] [ESC]");
    assert_eq!(rt.plain_text(), " 100 [OK] [ESC]");
    assert!(matches!(
        &rt.spans[0],
        RichTextSpan::Icon { icon_id, tint: None } if icon_id == "coin"
    ));
    assert!(matches!(
        &rt.spans[2],
        RichTextSpan::Text { text, color: Some(c), bold: true }
        if text == "100" && *c == Rgba8::new(0xFA, 0xCC, 0x15, 255)
    ));
    let (w, h) = rt.measure_px(7);
    assert!(w > 0 && h == 7);

    let spec = parse_ui_screen_toml(
        r##"
[screen]
id = "rt"
layer = "hud"

[[widget]]
id = "msg"
kind = "label"
anchor = "top_left"
offset = [8, 8]
text = "[icon=key] [b][color=#EF4444]LOCKED[/color][/b]"
font_size_px = 7
rich_text = true
"##,
    )
    .unwrap();
    let layout = solve_layout(&spec, 320, 180, LayoutOptions::default());
    assert!(matches!(
        layout.commands[0].shape,
        UiDrawShape::RichText { .. }
    ));
    let cmds = layout.to_perception_draw_cmds(0);
    // Inline icon emits FillRect+StrokeRect+Label; bold text emits 2 Label passes.
    assert!(
        cmds.iter()
            .any(|c| matches!(c.shape, DrawShape::StrokeRect { .. }))
    );
    let label_count = cmds
        .iter()
        .filter(|c| matches!(c.shape, DrawShape::Label { .. }))
        .count();
    assert!(label_count >= 3);
}

#[test]
fn both_showcase_game_huds_validate_cleanly_in_en_and_zh() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for rel in ["games/crypt_roguelike", "games/skybound_platformer"] {
        let dir = root.join(rel);
        let hud_src = std::fs::read_to_string(dir.join("ui/hud.toml")).expect("read hud.toml");
        let en_src = std::fs::read_to_string(dir.join("i18n/en.toml")).expect("read en.toml");
        let zh_src = std::fs::read_to_string(dir.join("i18n/zh-CN.toml")).expect("read zh-CN.toml");

        let spec = parse_ui_screen_toml(&hud_src).expect("parse hud.toml");
        let en = LocaleTable::from_toml_str(&en_src).expect("parse en.toml");
        let zh = LocaleTable::from_toml_str(&zh_src).expect("parse zh-CN.toml");

        for (name, primary, fallback) in [("en", &en, None), ("zh-CN", &zh, Some(&en))] {
            let report = validate_ui_screen(
                &spec,
                Some(primary),
                fallback,
                UiValidationConfig::default(),
            );
            let errors: Vec<_> = report
                .diagnostics
                .iter()
                .filter(|d| d.severity == UiDiagnosticSeverity::Error)
                .collect();
            assert!(
                report.ok && errors.is_empty(),
                "{rel} ({name}) UI errors: {errors:?}"
            );
            assert_eq!(
                report.center_occlusion_pct, 0.0,
                "{rel} ({name}) expected 0% center occlusion"
            );
            assert!(
                report.clipped_text_widgets.is_empty(),
                "{rel} ({name}) clipped text: {:?}",
                report.clipped_text_widgets
            );
        }
    }
}
