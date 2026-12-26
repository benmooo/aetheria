use aetheria_perception::Rgba8;

use super::*;

#[test]
fn parses_hex_colors_and_rejects_invalid() {
    assert_eq!(
        parse_hex_rgba8("#abc").unwrap(),
        Rgba8::new(170, 187, 204, 255)
    );
    assert_eq!(
        parse_hex_rgba8("#1234").unwrap(),
        Rgba8::new(17, 34, 51, 68)
    );
    assert_eq!(
        parse_hex_rgba8("#112233").unwrap(),
        Rgba8::new(17, 34, 51, 255)
    );
    assert_eq!(
        parse_hex_rgba8("#11223344").unwrap(),
        Rgba8::new(17, 34, 51, 68)
    );
    assert!(parse_hex_rgba8("#zz").is_err());
}

#[test]
fn locale_catalog_resolves_primary_fallback_and_args() {
    let en = LocaleTable::from_toml_str("[hud]\nhp = \"HP {cur}/{max}\"").unwrap();
    let zh = LocaleTable::from_toml_str("[hud]\ntitle = \"状态\"").unwrap();

    let mut catalog = LocaleCatalog::new("zh-CN", "en");
    catalog.insert_table("en", en.clone());
    catalog.insert_table("zh-CN", zh.clone());

    assert_eq!(catalog.resolve("hud.title"), ("状态".to_string(), true));
    assert_eq!(
        catalog.resolve("hud.missing"),
        ("hud.missing".to_string(), false)
    );

    let mut args = std::collections::BTreeMap::new();
    args.insert("cur".to_string(), "10".to_string());
    args.insert("max".to_string(), "20".to_string());
    assert_eq!(
        zh.resolve_with_args("hud.hp", &args, Some(&en)),
        ("HP 10/20".to_string(), true)
    );
}

#[test]
fn parses_ui_screen_toml_and_schema() {
    let toml_src = r#"
[screen]
id = "hud"
layer = "hud"

[[widget]]
id = "btn"
kind = "button"
text_key = "menu.start"
nine_slice_px = 4
"#;
    let spec = parse_ui_screen_toml(toml_src).unwrap();
    assert_eq!(spec.screen.id, "hud");
    assert!(spec.widget[0].is_focusable());
    assert!(spec.widget[0].is_interactive_button());
    assert_eq!(
        spec.widget[0].effective_nine_slice_border(),
        Some([4, 4, 4, 4])
    );
    assert!(ui_screen_json_schema().is_object());
}
