use aetheria_perception::FONT_HEIGHT;
use aetheria_ui::{
    FontFaceId, FontFallbackChain, GlyphAtlas, LayoutOptions, RichText, TextDirection, TextShaper,
    UiDrawShape, UiValidationConfig, measure_text_px_scaled, parse_ui_screen_toml, solve_layout,
    validate_ui_screen,
};

#[test]
fn ascii_kerning_reduces_width_deterministically() {
    let shaper = TextShaper::default();
    let baseline = shaper.shape("AA", 14, None, TextDirection::Ltr);
    assert_eq!(baseline.lines.len(), 1);
    assert_eq!(baseline.width_px, 22);

    for pair in ["AV", "AW", "AT", "To", "Ta", "Te", "LT", "VA", "Yo", "We"] {
        let shaped = shaper.shape(pair, 14, None, TextDirection::Ltr);
        assert_eq!(shaped.lines.len(), 1);
        assert!(
            shaped.width_px < baseline.width_px,
            "expected kerning pair `{pair}` width ({}) < unkerned `{}`",
            shaped.width_px,
            baseline.width_px
        );
        assert_eq!(
            measure_text_px_scaled(pair, 14),
            (shaped.width_px, shaped.height_px)
        );
    }

    assert_eq!(measure_text_px_scaled("AV", FONT_HEIGHT), (10, FONT_HEIGHT));
    assert_eq!(measure_text_px_scaled("AA", FONT_HEIGHT), (11, FONT_HEIGHT));
}

#[test]
fn fallback_chain_resolves_ascii_latin_cjk_and_tofu() {
    let chain = FontFallbackChain::default();
    assert_eq!(chain.resolve_face('A'), FontFaceId::Ascii5x7);
    assert_eq!(chain.resolve_face('é'), FontFaceId::LatinExt8x8);
    assert_eq!(chain.resolve_face('Ω'), FontFaceId::LatinExt8x8);
    assert_eq!(chain.resolve_face('Ж'), FontFaceId::LatinExt8x8);
    assert_eq!(chain.resolve_face('ش'), FontFaceId::LatinExt8x8);
    assert_eq!(chain.resolve_face('א'), FontFaceId::LatinExt8x8);
    assert_eq!(chain.resolve_face('界'), FontFaceId::CjkWide12x12);
    assert_eq!(chain.resolve_face('ア'), FontFaceId::CjkWide12x12);
    assert_eq!(chain.resolve_face('한'), FontFaceId::CjkWide12x12);
    assert_eq!(chain.resolve_face('Ａ'), FontFaceId::CjkWide12x12);
    assert_eq!(chain.resolve_face('😀'), FontFaceId::TofuFallback);
    assert_eq!(chain.resolve_face('\u{E001}'), FontFaceId::TofuFallback);

    // Custom chain omitting CJK falls back to TofuFallback for ideographs.
    let ascii_only = FontFallbackChain::new(vec![FontFaceId::Ascii5x7, FontFaceId::TofuFallback]);
    assert_eq!(ascii_only.resolve_face('A'), FontFaceId::Ascii5x7);
    assert_eq!(ascii_only.resolve_face('界'), FontFaceId::TofuFallback);
}

#[test]
fn cjk_wide_metrics_and_greedy_wrapping() {
    let shaper = TextShaper::default();
    let ascii_m = shaper.glyph_metrics('A', 14);
    let cjk_m = shaper.glyph_metrics('命', 14);
    assert_eq!(ascii_m.face, FontFaceId::Ascii5x7);
    assert_eq!(cjk_m.face, FontFaceId::CjkWide12x12);
    assert_eq!(cjk_m.advance_px, ascii_m.advance_px * 2);

    // Pure CJK string wraps per character when max_width_px is constrained.
    let wrapped_cjk = shaper.shape("你好世界テスト", 7, Some(24), TextDirection::Ltr);
    assert_eq!(wrapped_cjk.lines.len(), 4);
    let lines_text: Vec<String> = wrapped_cjk
        .lines
        .iter()
        .map(|l| l.glyphs.iter().map(|g| g.ch).collect())
        .collect();
    assert_eq!(lines_text, vec!["你好", "世界", "テス", "ト"]);
    let wrapped_4 = shaper.shape("你好世界", 7, Some(24), TextDirection::Ltr);
    assert_eq!(wrapped_4.lines.len(), 2);
    assert_eq!(
        wrapped_4
            .lines
            .iter()
            .map(|l| l.glyphs.iter().map(|g| g.ch).collect::<String>())
            .collect::<Vec<_>>(),
        vec!["你好", "世界"]
    );
    assert!(wrapped_4.width_px <= 24);
    assert_eq!(wrapped_4.height_px, 7 + 2 + 7);

    // Mixed ASCII words + CJK wrap cleanly at word & CJK boundaries.
    let mixed = shaper.shape("Hello 世界!", 7, Some(36), TextDirection::Ltr);
    assert!(mixed.lines.len() >= 2);
    assert!(mixed.width_px <= 36);
}

#[test]
fn bidi_rtl_reorders_arabic_and_hebrew_while_keeping_ltr_numbers_intact() {
    let shaper = TextShaper::default();
    assert_eq!(TextShaper::detect_direction("שלום 123"), TextDirection::Rtl);
    assert_eq!(TextShaper::detect_direction("مرحبا 42"), TextDirection::Rtl);
    assert_eq!(
        TextShaper::detect_direction("Hello 123"),
        TextDirection::Ltr
    );

    // Pure Hebrew + embedded number in RTL base direction.
    let heb = shaper.shape("שלום 123", 12, None, TextDirection::Rtl);
    assert_eq!(heb.direction, TextDirection::Rtl);
    assert_eq!(heb.lines.len(), 1);
    let heb_visual: String = heb.lines[0].glyphs.iter().map(|g| g.ch).collect();
    assert_eq!(heb_visual, "123 םולש");

    // Arabic + number + Arabic: number stays intact LTR inside RTL sentence.
    let ara = shaper.shape("مرحبا 42 عالم", 12, None, TextDirection::Rtl);
    let ara_visual: String = ara.lines[0].glyphs.iter().map(|g| g.ch).collect();
    assert_eq!(ara_visual, "ملاع 42 ابحرم");

    // Embedded RTL run inside an LTR base line.
    let ltr_mixed = shaper.shape("HP: שלום 100", 12, None, TextDirection::Ltr);
    let ltr_visual: String = ltr_mixed.lines[0].glyphs.iter().map(|g| g.ch).collect();
    assert_eq!(ltr_visual, "HP: םולש 100");

    // Verify cluster indices point back to original logical UTF-8 byte offsets.
    let first_num = heb.lines[0]
        .glyphs
        .iter()
        .find(|g| g.ch == '1')
        .expect("digit 1");
    assert_eq!(first_num.cluster, "שלום ".len() as u32);
}

#[test]
fn glyph_atlas_caches_deterministic_rgba8_and_tofu_box() {
    let mut atlas = GlyphAtlas::with_capacity_limit(8);
    assert!(atlas.is_empty());

    let ascii = atlas
        .rasterize_or_get('A', FontFaceId::Ascii5x7, 14)
        .clone();
    assert_eq!(
        ascii.rgba8.len(),
        (ascii.width_px * ascii.height_px * 4) as usize
    );
    assert!(ascii.rgba8.as_chunks::<4>().0.iter().any(|px| px[3] == 255));

    // Cache hit preserves entry count and returns identical bitmap.
    let ascii_cached = atlas.rasterize_or_get('A', FontFaceId::Ascii5x7, 14);
    assert_eq!(ascii_cached, &ascii);
    assert_eq!(atlas.len(), 1);

    let latin = atlas
        .rasterize_or_get('é', FontFaceId::LatinExt8x8, 12)
        .clone();
    let greek = atlas
        .rasterize_or_get('Ω', FontFaceId::LatinExt8x8, 12)
        .clone();
    assert_ne!(latin.rgba8, greek.rgba8);
    assert!(latin.rgba8.as_chunks::<4>().0.iter().any(|px| px[3] == 255));

    let cjk = atlas
        .rasterize_or_get('生', FontFaceId::CjkWide12x12, 12)
        .clone();
    assert!(cjk.width_px > latin.width_px);
    assert!(cjk.rgba8.as_chunks::<4>().0.iter().any(|px| px[3] == 255));

    // Tofu fallback renders a hollow box: border alpha == 255, center alpha == 0.
    let tofu = atlas
        .rasterize_or_get('😀', FontFaceId::TofuFallback, 12)
        .clone();
    assert!(tofu.width_px >= 6 && tofu.height_px >= 6);
    let tl_alpha = tofu.rgba8[3];
    let center_idx = (((tofu.height_px / 2) * tofu.width_px + (tofu.width_px / 2)) * 4) as usize;
    let center_alpha = tofu.rgba8[center_idx + 3];
    assert_eq!(tl_alpha, 255);
    assert_eq!(center_alpha, 0);

    // Verify bounded eviction keeps len <= 8.
    for cp in 0x4E00u32..0x4E10u32 {
        let ch = char::from_u32(cp).unwrap();
        atlas.rasterize_or_get(ch, FontFaceId::CjkWide12x12, 12);
    }
    assert!(atlas.len() <= 8);
}

#[test]
fn layout_solver_and_rich_text_integrate_shaping_wrapping_and_bidi() {
    // RichText::measure_px uses TextShaper kerning and CJK wide metrics.
    let rt_kerned = RichText::parse("[b]AV[/b]");
    let rt_plain = RichText::parse("[b]AA[/b]");
    assert!(rt_kerned.measure_px(14).0 < rt_plain.measure_px(14).0);

    let rt_cjk = RichText::parse("生命");
    assert_eq!(rt_cjk.measure_px(14), (46, 14));

    // Layout solver wraps CJK label cleanly inside fixed size without clipping and emits per-line commands.
    let toml_src = r##"
[screen]
id = "i18n_shaping"
layer = "hud"
safe_margin_px = 4

[[widget]]
id = "cjk_wrap"
kind = "label"
anchor = "top_left"
offset = [8, 8]
size = [26, 20]
text = "你好世界"
font_size_px = 7

[[widget]]
id = "rtl_label"
kind = "label"
anchor = "top_right"
offset = [-8, 8]
text = "שלום 123"
font_size_px = 7
"##;
    let spec = parse_ui_screen_toml(toml_src).expect("parse shaping UI spec");
    let report = validate_ui_screen(&spec, None, None, UiValidationConfig::default());
    assert!(report.ok, "unexpected errors: {:?}", report.diagnostics);
    assert!(
        report.clipped_text_widgets.is_empty(),
        "wrapped CJK text should fit inside 26x20: {:?}",
        report.clipped_text_widgets
    );

    let layout = solve_layout(&spec, 320, 180, LayoutOptions::default());
    assert_eq!(layout.widgets["cjk_wrap"].measured_text_px, (23, 16));

    let cjk_lines: Vec<(i32, &str)> = layout
        .commands
        .iter()
        .filter(|c| c.widget_id == "cjk_wrap")
        .filter_map(|c| match &c.shape {
            UiDrawShape::Text { y, text, .. } => Some((*y, text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(cjk_lines, vec![(10, "你好"), (19, "世界")]);

    let rtl_texts: Vec<&str> = layout
        .commands
        .iter()
        .filter(|c| c.widget_id == "rtl_label")
        .filter_map(|c| match &c.shape {
            UiDrawShape::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(rtl_texts, vec!["123 םולש"]);
}
