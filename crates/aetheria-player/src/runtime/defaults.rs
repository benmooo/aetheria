use std::collections::BTreeMap;

use aetheria_audio::{AudioBus, AudioBusesSpec, AudioCueDef, AudioTableSpec, BgmTrackDef};
use aetheria_ui::{LocaleCatalog, LocaleTable, UiScreenSpec, parse_ui_screen_toml};

/// Built-in `tables/audio.toml` matching all cues emitted by `aetheria-blueprint`.
#[must_use]
pub fn default_audio_table() -> AudioTableSpec {
    let mut cue = BTreeMap::new();
    cue.insert(
        "sfx_pulse_fire".to_string(),
        AudioCueDef {
            asset: "audio_pulse_fire".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.85,
            pitch_jitter: 0.06,
            min_interval_ms: 35,
            max_voices: 4,
            spatial_falloff_radius: 280.0,
        },
    );
    cue.insert(
        "sfx_dash".to_string(),
        AudioCueDef {
            asset: "audio_dash".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.8,
            pitch_jitter: 0.05,
            min_interval_ms: 60,
            max_voices: 2,
            spatial_falloff_radius: 240.0,
        },
    );
    cue.insert(
        "sfx_slime_hit".to_string(),
        AudioCueDef {
            asset: "audio_slime_hit".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.9,
            pitch_jitter: 0.08,
            min_interval_ms: 40,
            max_voices: 4,
            spatial_falloff_radius: 280.0,
        },
    );
    cue.insert(
        "sfx_door_open".to_string(),
        AudioCueDef {
            asset: "audio_door_open".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.95,
            pitch_jitter: 0.02,
            min_interval_ms: 100,
            max_voices: 2,
            spatial_falloff_radius: 320.0,
        },
    );
    cue.insert(
        "sfx_key_pickup".to_string(),
        AudioCueDef {
            asset: "audio_key_pickup".to_string(),
            bus: AudioBus::Ui,
            gain: 0.9,
            pitch_jitter: 0.0,
            min_interval_ms: 80,
            max_voices: 2,
            spatial_falloff_radius: 0.0,
        },
    );

    let mut bgm = BTreeMap::new();
    bgm.insert(
        "crypt_theme".to_string(),
        BgmTrackDef {
            asset: "audio_bgm_crypt".to_string(),
            bus: AudioBus::Bgm,
            gain: 0.65,
            looping: true,
            crossfade_ms: 600,
        },
    );

    AudioTableSpec {
        buses: AudioBusesSpec::default(),
        cue,
        bgm,
    }
}

/// Built-in crisp gameplay HUD matching Execution Spec §2.3 with zero center occlusion.
#[must_use]
pub fn default_hud_screen() -> UiScreenSpec {
    const HUD_TOML: &str = r##"
[screen]
id = "hud"
layer = "hud"
safe_margin_px = 8
blocks_gameplay_input = false

[[widget]]
id = "hp_bar"
kind = "bar"
anchor = "top_left"
offset = [8, 8]
size = [96, 10]
bind_value = "player.hp_bp"
bind_max = "player.max_hp_bp"
label_key = "hud.hp"
fg_hex = "#EF4444"
bg_hex = "#1E293B"
border_hex = "#475569"
border_px = 1

[[widget]]
id = "stamina_bar"
kind = "bar"
anchor = "top_left"
offset = [8, 22]
size = [72, 6]
bind_value = "player.stamina_bp"
bind_max = "player.max_stamina_bp"
fg_hex = "#38BDF8"
bg_hex = "#0F172A"

[[widget]]
id = "pause_hint"
kind = "label"
anchor = "top_right"
offset = [-8, 8]
text_key = "hud.pause_hint"
font_size_px = 7
fg_hex = "#E2E8F0"
"##;
    parse_ui_screen_toml(HUD_TOML).expect("built-in HUD TOML must parse cleanly")
}

/// Built-in localization catalog (`"en"` and `"zh-CN"`).
#[must_use]
pub fn default_locale_catalog() -> LocaleCatalog {
    let mut en = LocaleTable::new();
    en.insert("hud.hp", "HP");
    en.insert("hud.pause_hint", "ESC PAUSE");
    en.insert("menu.resume", "RESUME");
    en.insert("menu.quit", "QUIT");

    let mut zh = LocaleTable::new();
    zh.insert("hud.hp", "HP");
    zh.insert("hud.pause_hint", "ESC 暂停");
    zh.insert("menu.resume", "继续");
    zh.insert("menu.quit", "退出");

    let mut catalog = LocaleCatalog::new("en", "en");
    catalog.insert_table("en", en);
    catalog.insert_table("zh-CN", zh);
    catalog
}
