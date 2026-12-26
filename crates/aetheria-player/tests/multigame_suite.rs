//! Multi-game `--project`, `InteractivePlayerSession`, pause low-pass muffle,
//! adaptive music intensity routing, `WindowHost` / `AudioOutputSink`, and
//! `MetaSave` slot persistence tests for `aetheria-player`.

use std::path::{Path, PathBuf};

use aetheria_audio::{
    AudioBackend, AudioBus, AudioPlayRequest, MusicIntensity, SoftwareMixerBackend,
};
use aetheria_math::sin_f32;
use aetheria_player::{
    GameGenre, InteractivePlayerSession, LoadedGameProject, MetaSave, NullWindowHost, PlayerConfig,
    PlayerRuntime, RawInputEvent, RecordingAudioSink, RenderBackendChoice, SaveStore,
};
use core::f32::consts::PI;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build_high_freq_pcm16_wav(sample_rate: u32, freq_hz: f32, frames: usize) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = 0.8 * sin_f32(2.0 * PI * freq_hz * (i as f32) / (sample_rate as f32));
        let q = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        pcm.extend_from_slice(&q.to_le_bytes());
    }
    let byte_rate = sample_rate * 2;
    let mut body = Vec::new();
    body.extend_from_slice(b"WAVEfmt ");
    body.extend_from_slice(&16u32.to_le_bytes());
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&sample_rate.to_le_bytes());
    body.extend_from_slice(&byte_rate.to_le_bytes());
    body.extend_from_slice(&2u16.to_le_bytes());
    body.extend_from_slice(&16u16.to_le_bytes());
    body.extend_from_slice(b"data");
    body.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    body.extend_from_slice(&pcm);

    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[test]
fn loads_and_runs_both_crypt_roguelike_and_skybound_platformer_projects() {
    let crypt_dir = repo_root().join("games/crypt_roguelike");
    let sky_dir = repo_root().join("games/skybound_platformer");

    let crypt = LoadedGameProject::from_dir(&crypt_dir).expect("crypt_roguelike loads");
    assert_eq!(crypt.genre, GameGenre::Roguelike);
    assert_eq!(crypt.game_id, "crypt-roguelike");
    assert_eq!(crypt.default_level_id, "floor_01_hub");

    let sky = LoadedGameProject::from_dir(&sky_dir).expect("skybound_platformer loads");
    assert_eq!(sky.genre, GameGenre::Platformer);
    assert_eq!(sky.game_id, "skybound-platformer");
    assert_eq!(sky.default_level_id, "stage_01_ascent");

    let cfg = PlayerConfig {
        level_id: String::new(),
        width: 160,
        height: 120,
        backend: RenderBackendChoice::Cpu,
        encode_png: false,
        ..PlayerConfig::default()
    };

    let mut rt_crypt =
        PlayerRuntime::from_loaded_project(cfg.clone(), crypt, MetaSave::new("crypt-roguelike"))
            .expect("crypt runtime");
    assert_eq!(rt_crypt.genre(), GameGenre::Roguelike);
    let f_crypt = rt_crypt.run_ticks(15).expect("crypt ticks");
    assert_eq!(f_crypt.telemetry.tick, 15);
    assert!(f_crypt.telemetry.primitives > 0);

    let mut rt_sky =
        PlayerRuntime::from_loaded_project(cfg, sky, MetaSave::new("skybound-platformer"))
            .expect("sky runtime");
    assert_eq!(rt_sky.genre(), GameGenre::Platformer);
    rt_sky.push_input_event(&RawInputEvent::Key {
        code: "D".to_string(),
        pressed: true,
    });
    let f_sky = rt_sky.run_ticks(15).expect("sky ticks");
    assert_eq!(f_sky.telemetry.tick, 15);
    assert!(f_sky.telemetry.primitives > 0);
}

#[test]
fn interactive_session_pauses_sim_engages_low_pass_muffle_and_persists_save() {
    let sr = 48_000u32;
    let mut mixer = SoftwareMixerBackend::new(sr);
    let wav = build_high_freq_pcm16_wav(sr, 7_500.0, sr as usize);
    mixer.load_asset("tone_hi", &wav).expect("load tone");
    mixer.set_reverb_params(0.0, 0.0, 0.0);
    mixer.set_sidechain_enabled(false);
    mixer
        .play_sfx(&AudioPlayRequest {
            cue_id: "tone".to_string(),
            asset_id: "tone_hi".to_string(),
            bus: AudioBus::Ui,
            gain: 0.9,
            pitch: 1.0,
            pan: 0.0,
            looping: true,
            now_ms: 0,
            tick: None,
            world_pos: None,
        })
        .expect("play tone");

    let cfg = PlayerConfig {
        level_id: "floor_01_benchmark".to_string(),
        width: 160,
        height: 120,
        backend: RenderBackendChoice::Cpu,
        encode_png: false,
        ..PlayerConfig::default()
    };

    let save_dir =
        std::env::temp_dir().join(format!("aetheria_session_test_{}", std::process::id()));
    let save_path = save_dir.join("slot_a.save.json");
    let store = SaveStore::new(&save_path).expect("valid save path");

    let mut save = MetaSave::new("crypt_roguelike");
    save.unlock("test_relic");
    let rt = PlayerRuntime::new(cfg, save)
        .expect("runtime init")
        .with_software_mixer(mixer);

    let mut session = InteractivePlayerSession::new(rt, sr)
        .with_pause_muffle_cutoff_hz(550.0)
        .with_save_store(store.clone());

    let mut host = NullWindowHost::new(160, 120);
    let mut sink_active = RecordingAudioSink::new(sr, sr as usize);
    let mut sink_paused = RecordingAudioSink::new(sr, sr as usize);

    // Unpaused frame advances simulation and renders full-bandwidth 7.5 kHz audio.
    host.push_event(RawInputEvent::Key {
        code: "D".to_string(),
        pressed: true,
    });
    let f1 = session
        .pump_frame(&mut host, &mut sink_active, 34_000_000)
        .expect("active frame");
    assert!(!session.is_paused());
    assert!(!session.runtime().is_audio_muffled());
    assert!(f1.telemetry.tick >= 1);
    let active_rms = sink_active.rms();

    // Pressing Escape toggles pause + low-pass muffle and freezes authoritative tick count.
    let tick_before_pause = session.runtime().tick().as_u64();
    host.push_event(RawInputEvent::Key {
        code: "Escape".to_string(),
        pressed: true,
    });
    let f2 = session
        .pump_frame(&mut host, &mut sink_paused, 50_000_000)
        .expect("paused frame");
    assert!(session.is_paused());
    assert!(session.runtime().is_audio_muffled());
    assert_eq!(f2.telemetry.tick, tick_before_pause);

    // Flush another paused chunk so biquad filter is well past transient.
    sink_paused.clear();
    let _ = session
        .pump_frame(&mut host, &mut sink_paused, 50_000_000)
        .expect("paused frame 2");
    let paused_rms = sink_paused.rms();
    assert!(
        paused_rms < active_rms * 0.1,
        "pause low-pass muffle must strongly attenuate high freq (active={active_rms}, paused={paused_rms})"
    );

    // Adaptive music intensity routing sees benchmark enemies and escalates above Explore.
    let routed = session.route_music_intensity();
    assert!(routed >= MusicIntensity::Tension);
    assert_eq!(session.runtime().active_music_intensity(), routed);

    // Persist save slot and verify round-trip reload.
    session
        .runtime_mut()
        .meta_save_mut()
        .record_level_clear("floor_01_benchmark", 420);
    session.persist_save().expect("persist save");
    let reloaded = store
        .load_or_default("crypt_roguelike")
        .expect("reload save");
    assert!(reloaded.unlocked_ids.contains(&"test_relic".to_string()));
    assert_eq!(
        reloaded.best_clear_ticks.get("floor_01_benchmark"),
        Some(&420)
    );

    // Resume via Escape clears muffle and lets simulation advance again.
    host.push_event(RawInputEvent::Key {
        code: "Escape".to_string(),
        pressed: true,
    });
    let f3 = session
        .pump_frame(&mut host, &mut sink_active, 34_000_000)
        .expect("resumed frame");
    assert!(!session.is_paused());
    assert!(!session.runtime().is_audio_muffled());
    assert!(f3.telemetry.tick > tick_before_pause);
    assert_eq!(host.presented_frames(), 4);

    let _ = std::fs::remove_dir_all(&save_dir);
}

#[test]
fn cli_binary_supports_project_flag_for_both_games() {
    let bin = env!("CARGO_BIN_EXE_aetheria-player");
    for (dir, expected_ticks) in [
        ("games/crypt_roguelike", 10u64),
        ("games/skybound_platformer", 10u64),
    ] {
        let output = std::process::Command::new(bin)
            .args([
                "--project",
                &repo_root().join(dir).to_string_lossy(),
                "--ticks",
                &expected_ticks.to_string(),
                "--width",
                "160",
                "--height",
                "120",
            ])
            .output()
            .expect("invoke aetheria-player binary");
        assert!(
            output.status.success(),
            "aetheria-player --project {dir} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid telemetry JSON");
        assert_eq!(
            json.get("tick").and_then(|v| v.as_u64()),
            Some(expected_ticks)
        );
    }
}
