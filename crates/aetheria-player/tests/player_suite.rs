//! Integration test suite for `aetheria-player` covering:
//! 1. `MetaSave` v1 schema round-trip, atomic save, path/project safety & BLAKE3 hash isolation
//! 2. `InputMapper` KBM + Gamepad + `bindings_override` -> `InputFrameV2`
//! 3. `FrameClock` decoupled stepping & `max_catchup_ticks` spiral-of-death cap
//! 4. Declarative UI focus navigation & HUD overlay composition (zero Director Console chrome)
//! 5. Audio cue routing with bus gains synchronized from `MetaSave.settings`
//! 6. Headless end-to-end `PlayerRuntime` frame rendering & PNG output

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use aetheria_audio::{
    AudioBackend, AudioBus, AudioError, AudioPlayRequest, MixerSnapshot, RecordedAudioEvent,
    SoftwareMixerBackend, StreamingAudioTrack, VoiceHandle, WavChunkStreamReader,
};
use aetheria_blueprint::BENCHMARK_SEED;
use aetheria_player::{
    GamepadAxis, GamepadButton, InputMapper, META_SAVE_SCHEMA_VERSION, MetaSave, MouseButton,
    PlayerConfig, PlayerRuntime, PlayerSettings, RawInputEvent, RenderBackendChoice, SaveStore,
    default_hud_screen, meta_save_json_schema, verify_save_isolation,
};
use aetheria_render::{
    ColorGradingConfig, PostFxConfig, ScreenTransition, ScreenTransitionKind, TileCell, TileChunk,
    TilemapBatcher,
};
use aetheria_ui::{UiFocusEvent, UiNavAction, parse_ui_screen_toml};

/// Shared-handle recording backend so tests can inspect events after handing ownership to runtime.
#[derive(Clone, Default)]
struct SharedRecordingAudio {
    events: Arc<Mutex<Vec<RecordedAudioEvent>>>,
    next_handle: Arc<Mutex<u64>>,
}

impl SharedRecordingAudio {
    fn events(&self) -> Vec<RecordedAudioEvent> {
        self.events.lock().expect("mutex").clone()
    }
}

impl AudioBackend for SharedRecordingAudio {
    fn load_asset(&mut self, id: &str, bytes: &[u8]) -> Result<(), AudioError> {
        self.events
            .lock()
            .expect("mutex")
            .push(RecordedAudioEvent::AssetLoaded {
                id: id.to_string(),
                bytes_len: bytes.len(),
            });
        Ok(())
    }

    fn play_sfx(&mut self, cue: &AudioPlayRequest) -> Result<VoiceHandle, AudioError> {
        let mut h = self.next_handle.lock().expect("mutex");
        let handle = VoiceHandle(*h);
        *h += 1;
        drop(h);
        self.events
            .lock()
            .expect("mutex")
            .push(RecordedAudioEvent::SfxPlayed {
                handle,
                request: cue.clone(),
            });
        Ok(handle)
    }

    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError> {
        self.events
            .lock()
            .expect("mutex")
            .push(RecordedAudioEvent::BgmChanged {
                track_id: track_id.to_string(),
                crossfade_ms,
            });
        Ok(())
    }

    fn set_bus_gain(&mut self, bus: AudioBus, gain: f32) {
        self.events
            .lock()
            .expect("mutex")
            .push(RecordedAudioEvent::BusGainSet { bus, gain });
    }

    fn update_listener(&mut self, x: f32, y: f32) {
        self.events
            .lock()
            .expect("mutex")
            .push(RecordedAudioEvent::ListenerUpdated { x, y });
    }

    fn stop_all(&mut self) {
        self.events
            .lock()
            .expect("mutex")
            .push(RecordedAudioEvent::AllStopped);
    }
}

fn unique_temp_save_path(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aetheria_player_test_{}_{}",
        std::process::id(),
        label
    ));
    dir.join("slot1.save.json")
}

#[test]
fn meta_save_schema_v1_round_trip_and_atomic_store() {
    let spec_example = r#"{
      "schema_version": 1,
      "game_id": "crypt_roguelike",
      "unlocked_ids": ["weapon_pulse_carbine"],
      "completed_levels": ["floor_01_hub"],
      "best_clear_ticks": { "floor_01_hub": 4120 },
      "settings": {
        "master_gain": 0.9,
        "bgm_gain": 0.6,
        "sfx_gain": 0.95,
        "locale": "en",
        "bindings_override": {}
      }
    }"#;

    let mut save = SaveStore::parse_json(spec_example).expect("spec v1 JSON must parse");
    assert_eq!(save.schema_version, META_SAVE_SCHEMA_VERSION);
    assert_eq!(save.game_id, "crypt_roguelike");
    assert_eq!(save.unlocked_ids, vec!["weapon_pulse_carbine"]);
    assert_eq!(save.completed_levels, vec!["floor_01_hub"]);
    assert_eq!(save.best_clear_ticks.get("floor_01_hub"), Some(&4120));

    save.unlock("artifact_dash_boots");
    save.unlock("weapon_pulse_carbine"); // duplicate ignored
    save.record_level_clear("floor_01_hub", 3800); // faster -> updates
    save.record_level_clear("floor_01_hub", 5000); // slower -> ignored
    save.record_level_clear("floor_02_crypt", 6100);
    assert_eq!(save.best_clear_ticks.get("floor_01_hub"), Some(&3800));
    assert_eq!(save.best_clear_ticks.get("floor_02_crypt"), Some(&6100));

    let path = unique_temp_save_path("round_trip");
    let store = SaveStore::new(&path).expect("valid save path");
    store.save_atomic(&save).expect("atomic save succeeds");

    let loaded = store
        .load_or_default("crypt_roguelike")
        .expect("reload succeeds");
    assert_eq!(loaded, save.normalized());

    // Canonical serialization is byte-stable.
    let j1 = SaveStore::to_canonical_json(&save).expect("json 1");
    let j2 = SaveStore::to_canonical_json(&loaded).expect("json 2");
    assert_eq!(j1, j2);

    // JSON schema generation works.
    let schema = meta_save_json_schema();
    assert!(serde_json::to_value(&schema).is_ok());

    // Cleanup temp directory.
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[test]
fn meta_save_rejects_traversal_bad_suffix_and_wrong_project() {
    assert!(SaveStore::validate_save_path(std::path::Path::new("../escape.save.json")).is_err());
    assert!(SaveStore::validate_save_path(std::path::Path::new("player.json")).is_err());
    assert!(SaveStore::validate_save_path(std::path::Path::new(".save.json")).is_err());
    assert!(SaveStore::validate_game_id("../bad").is_err());
    assert!(SaveStore::validate_game_id("").is_err());

    let save = MetaSave::new("game_alpha");
    assert!(SaveStore::verify_project_match(&save, "game_beta").is_err());

    let bad_version = r#"{"schema_version": 99, "game_id": "crypt_roguelike"}"#;
    assert!(SaveStore::parse_json(bad_version).is_err());

    let bad_gain = r#"{
      "schema_version": 1,
      "game_id": "crypt_roguelike",
      "settings": { "master_gain": 9.0, "bgm_gain": 0.5, "sfx_gain": 0.5, "locale": "en", "bindings_override": {} }
    }"#;
    assert!(SaveStore::parse_json(bad_gain).is_err());
}

#[test]
fn meta_save_isolation_zero_sim_hash_diff() {
    let save_a = MetaSave::new("crypt_roguelike");
    let mut save_b = MetaSave::new("crypt_roguelike");
    save_b.unlock("weapon_legendary");
    save_b.record_level_clear("floor_01_hub", 123);
    save_b.settings = PlayerSettings {
        master_gain: 0.15,
        bgm_gain: 0.0,
        sfx_gain: 1.8,
        locale: "zh-CN".to_string(),
        bindings_override: BTreeMap::from([("dash".to_string(), vec!["L".to_string()])]),
    };

    let (hash_a, hash_b) =
        verify_save_isolation("floor_01_benchmark", BENCHMARK_SEED, 300, &save_a, &save_b)
            .expect("isolation check runs");
    assert_eq!(
        hash_a, hash_b,
        "mutating MetaSave must produce zero change in simulation BLAKE3 hash"
    );
}

#[test]
fn input_mapper_kbm_gamepad_and_bindings_override() {
    let mut mapper = InputMapper::default_roguelike(0);

    // KBM movement + MouseLeft primary + MouseAim
    mapper.apply_event(&RawInputEvent::Key {
        code: "KeyD".to_string(),
        pressed: true,
    });
    mapper.apply_event(&RawInputEvent::Key {
        code: "w".to_string(),
        pressed: true,
    });
    mapper.apply_event(&RawInputEvent::MouseButton {
        button: MouseButton::Left,
        pressed: true,
    });
    mapper.apply_event(&RawInputEvent::MouseAim { x: 1.0, y: 0.0 });

    let f1 = mapper.to_input_frame_v2();
    assert_eq!(f1.move_x, 1);
    assert_eq!(f1.move_y, -1);
    assert_eq!(f1.aim_x, 32_767);
    assert_eq!(f1.aim_y, 0);
    assert!(f1.has_action(0), "MouseLeft should trigger primary (bit 0)");
    assert!(!f1.has_action(2));

    // Clear and test Gamepad stick + deadzone + trigger + face button
    mapper.apply_event(&RawInputEvent::ClearAll);
    mapper.apply_event(&RawInputEvent::GamepadAxis {
        axis: GamepadAxis::LeftStickX,
        value: 0.05, // inside deadzone
    });
    mapper.apply_event(&RawInputEvent::GamepadAxis {
        axis: GamepadAxis::LeftStickY,
        value: 0.85,
    });
    mapper.apply_event(&RawInputEvent::GamepadAxis {
        axis: GamepadAxis::RightStickX,
        value: 0.0,
    });
    mapper.apply_event(&RawInputEvent::GamepadAxis {
        axis: GamepadAxis::RightStickY,
        value: -1.0,
    });
    mapper.apply_event(&RawInputEvent::GamepadAxis {
        axis: GamepadAxis::RightTrigger,
        value: 0.9,
    });
    mapper.apply_event(&RawInputEvent::GamepadButton {
        button: GamepadButton::East,
        pressed: true,
    });
    mapper.apply_event(&RawInputEvent::GamepadButton {
        button: GamepadButton::Start,
        pressed: true,
    });

    let f2 = mapper.to_input_frame_v2();
    assert_eq!(f2.move_x, 0, "small left stick drift ignored by deadzone");
    assert_eq!(f2.move_y, 1);
    assert_eq!(f2.aim_x, 0);
    assert_eq!(f2.aim_y, -32_767);
    assert!(f2.has_action(0), "RightTrigger maps to primary (bit 0)");
    assert!(f2.has_action(2), "East maps to dash (bit 2)");
    assert!(f2.has_action(31), "Start maps to high pause bit (bit 31)");

    // Runtime binding override replaces default for `dash`
    mapper.set_bindings_override(BTreeMap::from([(
        "dash".to_string(),
        vec!["Z".to_string()],
    )]));
    let f3 = mapper.to_input_frame_v2();
    assert!(!f3.has_action(2), "East no longer triggers overridden dash");
    mapper.apply_event(&RawInputEvent::Key {
        code: "z".to_string(),
        pressed: true,
    });
    let f4 = mapper.to_input_frame_v2();
    assert!(f4.has_action(2), "override key Z triggers dash");

    // UI nav helper
    assert_eq!(
        InputMapper::ui_nav_from_event(&RawInputEvent::GamepadButton {
            button: GamepadButton::DPadDown,
            pressed: true,
        }),
        Some(UiNavAction::NavDown)
    );
    assert_eq!(
        InputMapper::ui_nav_from_event(&RawInputEvent::Key {
            code: "Enter".to_string(),
            pressed: true,
        }),
        Some(UiNavAction::Confirm)
    );
}

#[test]
fn frame_clock_decoupled_stepping_and_catchup_cap() {
    let cfg = PlayerConfig {
        width: 160,
        height: 120,
        backend: RenderBackendChoice::Cpu,
        encode_png: false,
        max_catchup_ticks: 4,
        ..PlayerConfig::default()
    };
    let mut rt = PlayerRuntime::new(cfg, MetaSave::new("crypt_roguelike")).expect("runtime init");
    assert_eq!(rt.tick().as_u64(), 0);

    // 8ms (< 16.666ms) steps 0 ticks and yields positive interpolation alpha.
    let f0 = rt.advance_frame(8_000_000).expect("frame 0");
    assert_eq!(rt.tick().as_u64(), 0);
    assert!(f0.telemetry.interpolation_alpha > 0.4 && f0.telemetry.interpolation_alpha < 0.6);

    // Huge 500ms stall is capped to `max_catchup_ticks = 4`.
    let f1 = rt.advance_frame(500_000_000).expect("frame 1");
    assert_eq!(rt.tick().as_u64(), 4);
    assert_eq!(f1.telemetry.rendered_frames, 2);
}

#[test]
fn ui_focus_navigation_and_hud_overlay_composition() {
    let menu_toml = r##"
[screen]
id = "pause"
layer = "menu"
safe_margin_px = 8
blocks_gameplay_input = true
default_focus = "btn_resume"

[[widget]]
id = "btn_resume"
kind = "button"
anchor = "center"
offset = [0, -18]
size = [96, 22]
text_key = "menu.resume"
action = "resume"
tab_index = 0

[[widget]]
id = "btn_quit"
kind = "button"
anchor = "center"
offset = [0, 18]
size = [96, 22]
text_key = "menu.quit"
action = "quit"
tab_index = 1
"##;
    let menu = parse_ui_screen_toml(menu_toml).expect("menu TOML parses");
    let cfg = PlayerConfig {
        width: 320,
        height: 240,
        backend: RenderBackendChoice::Cpu,
        encode_png: false,
        ..PlayerConfig::default()
    };
    let mut rt = PlayerRuntime::new(cfg, MetaSave::new("crypt_roguelike"))
        .expect("runtime init")
        .with_ui_screen(Some(menu));

    assert_eq!(rt.ui_focus().focused_id.as_deref(), Some("btn_resume"));
    let ev_move = rt.handle_ui_nav(UiNavAction::NavDown);
    assert!(matches!(ev_move, Some(UiFocusEvent::FocusChanged { ref to, .. }) if to == "btn_quit"));
    let ev_confirm = rt.handle_ui_nav(UiNavAction::Confirm);
    assert!(matches!(
        ev_confirm,
        Some(UiFocusEvent::Confirmed { ref widget_id, ref action, .. })
        if widget_id == "btn_quit" && action.as_deref() == Some("quit")
    ));

    // Switch to built-in HUD and verify zero center occlusion & overlay draw commands > 0.
    rt.set_ui_screen(Some(default_hud_screen()));
    let frame = rt.run_ticks(2).expect("hud frame");
    assert_eq!(frame.telemetry.ui_screen_id.as_deref(), Some("hud"));
    assert_eq!(frame.telemetry.ui_center_occlusion_pct, 0.0);
    assert!(frame.telemetry.ui_draw_cmds > 0);
}

#[test]
fn audio_cue_routing_applies_meta_save_bus_gains() {
    let recorder = SharedRecordingAudio::default();
    let mut save = MetaSave::new("crypt_roguelike");
    save.settings.master_gain = 0.5;
    save.settings.bgm_gain = 0.4;
    save.settings.sfx_gain = 0.8;

    let cfg = PlayerConfig {
        level_id: "floor_01_benchmark".to_string(),
        width: 160,
        height: 120,
        backend: RenderBackendChoice::Cpu,
        encode_png: false,
        ..PlayerConfig::default()
    };
    let mut rt = PlayerRuntime::new(cfg, save)
        .expect("runtime init")
        .with_audio_backend(Box::new(recorder.clone()));

    // Verify settings bus gains were pushed to backend immediately.
    let initial_events = recorder.events();
    assert!(initial_events.iter().any(|e| matches!(
        e,
        RecordedAudioEvent::BusGainSet { bus: AudioBus::Master, gain } if (*gain - 0.5).abs() < 1e-5
    )));
    assert!(initial_events.iter().any(|e| matches!(
        e,
        RecordedAudioEvent::BusGainSet { bus: AudioBus::Sfx, gain } if (*gain - 0.8).abs() < 1e-5
    )));

    // Fire primary weapon + dash to trigger `sfx_pulse_fire` and `sfx_dash`.
    rt.push_input_event(&RawInputEvent::Key {
        code: "J".to_string(),
        pressed: true,
    });
    rt.push_input_event(&RawInputEvent::Key {
        code: "Space".to_string(),
        pressed: true,
    });
    let frame = rt.run_ticks(12).expect("run ticks with audio cues");
    assert!(
        frame.telemetry.audio_sfx_played > 0,
        "expected gameplay cues to dispatch through AudioPlanner"
    );

    let sfx_gains: Vec<f32> = recorder
        .events()
        .into_iter()
        .filter_map(|ev| match ev {
            RecordedAudioEvent::SfxPlayed { request, .. } => Some(request.gain),
            _ => None,
        })
        .collect();
    assert!(!sfx_gains.is_empty());
    // Effective gain must reflect master (0.5) * sfx (0.8) * cue.gain (<= 0.85) < 0.45.
    assert!(
        sfx_gains.iter().all(|&g| g > 0.0 && g <= 0.5),
        "expected bus-scaled gains, got {sfx_gains:?}"
    );
}

#[test]
fn headless_player_runtime_renders_clean_png_frame() {
    let cfg = PlayerConfig {
        level_id: "floor_01_hub".to_string(),
        seed: BENCHMARK_SEED,
        width: 320,
        height: 240,
        backend: RenderBackendChoice::Cpu,
        postfx: PostFxConfig::studio_default(),
        encode_png: true,
        ..PlayerConfig::default()
    };
    let mut rt = PlayerRuntime::new(cfg, MetaSave::new("crypt_roguelike")).expect("runtime init");
    let frame = rt.run_ticks(30).expect("render frame");

    assert_eq!(frame.width, 320);
    assert_eq!(frame.height, 240);
    assert_eq!(frame.rgba.len(), 320 * 240 * 4);
    assert_eq!(frame.backend_label, "cpu_tiny_skia");
    let png = frame.png_bytes.expect("PNG bytes requested");
    assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
    assert!(frame.telemetry.primitives > 0);
    assert_eq!(frame.telemetry.tick, 30);
    assert_eq!(frame.telemetry.sim_hash.len(), 64);

    // Non-blank check: at least two distinct RGBA pixels exist.
    let first: [u8; 4] = [frame.rgba[0], frame.rgba[1], frame.rgba[2], frame.rgba[3]];
    assert!(frame.rgba.as_chunks::<4>().0.iter().any(|px| *px != first));
}

#[test]
fn live_render_scene_applies_color_grading_transition_and_tilemap() {
    let cfg = PlayerConfig {
        level_id: "floor_01_hub".to_string(),
        seed: BENCHMARK_SEED,
        width: 320,
        height: 240,
        backend: RenderBackendChoice::Cpu,
        encode_png: false,
        ..PlayerConfig::default()
    };
    let mut rt = PlayerRuntime::new(cfg, MetaSave::new("crypt_roguelike")).expect("runtime init");
    let _ = rt.step_tick().expect("initial step");

    let grading = ColorGradingConfig {
        exposure_ev: 0.75,
        contrast: 1.15,
        saturation: 1.25,
        tint_rgb: [1.0, 0.9, 0.85],
        vignette_strength: 0.3,
        chromatic_aberration: 0.02,
    };
    let transition =
        ScreenTransition::new(ScreenTransitionKind::Iris, 0.45, [0.05, 0.02, 0.1, 1.0]);

    // Build one visible chunk near origin and one far offscreen chunk to verify culling.
    let mut batcher = TilemapBatcher::new();
    let mut visible_chunk = TileChunk::new(0, 0, 4, 4, [16.0, 16.0]);
    visible_chunk.push_cell(TileCell::new(0, 0, 1, 7, 0, [0.0, 0.0, 0.25, 0.25]));
    visible_chunk.push_cell(TileCell::new(1, 0, 2, 7, 0, [0.25, 0.0, 0.5, 0.25]));
    let mut offscreen_chunk = TileChunk::new(200, 200, 4, 4, [16.0, 16.0]);
    offscreen_chunk.push_cell(TileCell::new(0, 0, 3, 7, 0, [0.0, 0.0, 0.25, 0.25]));
    batcher.add_chunk(visible_chunk);
    batcher.add_chunk(offscreen_chunk);

    rt.set_color_grading(grading);
    rt.set_screen_transition(Some(transition));
    rt.set_tilemap_batcher(Some(batcher));

    assert_eq!(rt.color_grading(), &grading);
    assert_eq!(rt.screen_transition(), Some(&transition));
    assert!(rt.tilemap_batcher().is_some());

    let scene = rt.build_live_render_scene(0.5);
    assert_eq!(scene.color_grading, grading);
    assert_eq!(scene.transition, Some(transition));
    assert_eq!(scene.tilemap_batches.len(), 1);
    assert_eq!(scene.tilemap_batches[0].atlas_id, 7);
    assert_eq!(scene.tilemap_batches[0].instances.len(), 2);
    assert_eq!(scene.sort_report.input_count, scene.scene_instances.len());
    assert!(scene.sort_report.input_count > 2);
    assert!(scene.sort_report.batch_count > 0);
    assert!(scene.sort_report.batch_count <= scene.sort_report.input_count);

    // Full red fade transition also composites cleanly in CPU render_current_frame.
    rt.set_color_grading(ColorGradingConfig::default());
    rt.set_screen_transition(Some(ScreenTransition::new(
        ScreenTransitionKind::Fade,
        1.0,
        [1.0, 0.0, 0.0, 1.0],
    )));
    let faded = rt.render_current_frame().expect("render faded frame");
    assert_eq!(&faded.rgba[0..4], &[255, 0, 0, 255]);
}

#[test]
fn audio_snapshot_transition_blends_mixer_gains_lowpass_and_reverb_over_ticks() {
    let cfg = PlayerConfig {
        level_id: "floor_01_hub".to_string(),
        width: 160,
        height: 120,
        backend: RenderBackendChoice::Cpu,
        encode_png: false,
        ..PlayerConfig::default()
    };
    let mut mixer = SoftwareMixerBackend::new(44_100);
    // Register a short impulse SFX so we can observe reverb wet tail energy directly in PCM.
    let mut impulse_pcm = vec![0.0f32; 4_410 * 2];
    impulse_pcm[0] = 0.9;
    impulse_pcm[1] = 0.9;
    mixer.register_stereo_pcm("sfx_impulse", 44_100, impulse_pcm);

    let mut rt = PlayerRuntime::new(cfg, MetaSave::new("crypt_roguelike"))
        .expect("runtime init")
        .with_software_mixer(mixer);
    assert!(!rt.is_audio_muffled());

    let target = MixerSnapshot {
        id: "combat_muffled".to_string(),
        master_gain: 0.6,
        bgm_gain: 0.2,
        sfx_gain: 1.4,
        ui_gain: 0.4,
        lowpass_cutoff_hz: 800.0,
        reverb_wet: 0.8,
    };
    // 160 ms == 10 fixed 60 Hz ticks (16 ms/tick).
    rt.transition_audio_snapshot(target.clone(), 160);
    assert!(!rt.mixer_blend().is_complete());

    for _ in 0..5 {
        let _ = rt.step_tick().expect("mid-blend step");
    }
    assert!(!rt.mixer_blend().is_complete());
    assert!((rt.mixer_blend().progress() - 0.5).abs() < 1e-4);

    {
        let m = rt.mixer().expect("software mixer attached");
        assert!((m.bus_gain(AudioBus::Master) - 0.8).abs() < 1e-3);
        assert!((m.bus_gain(AudioBus::Bgm) - 0.45).abs() < 1e-3);
        assert!((m.bus_gain(AudioBus::Sfx) - 1.15).abs() < 1e-3);
        assert!((m.bus_gain(AudioBus::Ui) - 0.6).abs() < 1e-3);
        assert!(m.is_master_filter_enabled());
    }
    assert!(rt.is_audio_muffled());
    assert!((rt.audio_planner().bus_gain(AudioBus::Sfx) - 1.15).abs() < 1e-3);
    assert!((rt.mixer_blend().current().reverb_wet - 0.4).abs() < 1e-3);

    for _ in 0..5 {
        let _ = rt.step_tick().expect("final-blend step");
    }
    assert!(rt.mixer_blend().is_complete());

    {
        let m = rt.mixer().expect("software mixer attached");
        assert!((m.bus_gain(AudioBus::Master) - 0.6).abs() < 1e-4);
        assert!((m.bus_gain(AudioBus::Bgm) - 0.2).abs() < 1e-4);
        assert!((m.bus_gain(AudioBus::Sfx) - 1.4).abs() < 1e-4);
        assert!((m.bus_gain(AudioBus::Ui) - 0.4).abs() < 1e-4);
        assert!(m.is_master_filter_enabled());
    }
    assert!((rt.audio_planner().bus_gain(AudioBus::Bgm) - 0.2).abs() < 1e-4);

    // Trigger impulse on Sfx bus and confirm wet reverb tail (> 0) after impulse decays.
    rt.mixer_mut()
        .expect("mixer")
        .play_sfx(&AudioPlayRequest {
            cue_id: "test_impulse".to_string(),
            asset_id: "sfx_impulse".to_string(),
            bus: AudioBus::Sfx,
            gain: 1.0,
            pitch: 1.0,
            pan: 0.0,
            looping: false,
            now_ms: 0,
            tick: None,
            world_pos: None,
        })
        .expect("play impulse");
    let pcm = rt.render_audio_frames(4_096).expect("render pcm");
    let tail_energy: f32 = pcm[200..].iter().map(|s| s.abs()).sum();
    assert!(
        tail_energy > 0.01,
        "expected Schroeder reverb wet tail energy from blended snapshot, got {tail_energy}"
    );

    // Instant transition back to open/dry bypasses low-pass muffle immediately.
    rt.transition_audio_snapshot(MixerSnapshot::new("open_dry"), 0);
    assert!(rt.mixer_blend().is_complete());
    assert!(!rt.is_audio_muffled());
    assert!((rt.mixer().expect("mixer").bus_gain(AudioBus::Master) - 1.0).abs() < 1e-4);

    // Streaming BGM helper attaches and clears a WavChunkStreamReader-backed track.
    let wav = build_minimal_stereo_wav(44_100, 128);
    let reader = WavChunkStreamReader::new(std::io::Cursor::new(wav)).expect("valid wav");
    let track = StreamingAudioTrack::with_default_capacity("bgm_crypt", Box::new(reader));
    rt.set_streaming_bgm(Some(track));
    assert_eq!(
        rt.streaming_bgm().map(StreamingAudioTrack::track_id),
        Some("bgm_crypt")
    );
    let streamed = rt.render_audio_frames(64).expect("render streamed bgm");
    assert_eq!(streamed.len(), 128);
    rt.set_streaming_bgm(None);
    assert!(rt.streaming_bgm().is_none());
}

fn build_minimal_stereo_wav(sample_rate: u32, frames: usize) -> Vec<u8> {
    let data_bytes = (frames * 4) as u32;
    let riff_size = 36 + data_bytes;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let s = if i % 4 < 2 { 4_000i16 } else { -4_000i16 };
        out.extend_from_slice(&s.to_le_bytes());
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}
