use aetheria_audio::{
    AudioBackend, AudioBus, AudioError, AudioPlanner, AudioTableSpec, DropReason, NullAudioBackend,
    PlanOutcome, RecordedAudioEvent, WavError, WavFormat, audio_table_json_schema, crate_name,
    parse_audio_table, parse_wav_header, validate_audio_table, validate_audio_table_with_manifest,
    wav_pcm_bytes,
};
use aetheria_math::Tick;
use aetheria_sim::PresentationCue;
use aetheria_spec::{AssetEntry, AssetManifest};

const SPEC_SAMPLE_TOML: &str = r#"
[buses]
master_gain = 1.0
bgm_gain = 0.7
sfx_gain = 0.9
ui_gain = 0.8

[cue.sfx_pulse_fire]
asset = "audio_pulse_fire"
bus = "sfx"
gain = 0.85
pitch_jitter = 0.06
min_interval_ms = 35
max_voices = 4
spatial_falloff_radius = 240.0

[bgm.crypt_theme]
asset = "audio_bgm_crypt"
bus = "bgm"
gain = 0.65
looping = true
crossfade_ms = 600
"#;

fn build_wav(
    format_tag: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    pcm_data: &[u8],
    extra_chunks: &[(&[u8; 4], &[u8])],
) -> Vec<u8> {
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);

    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");

    // `fmt ` chunk (16 bytes)
    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&16u32.to_le_bytes());
    body.extend_from_slice(&format_tag.to_le_bytes());
    body.extend_from_slice(&channels.to_le_bytes());
    body.extend_from_slice(&sample_rate.to_le_bytes());
    body.extend_from_slice(&byte_rate.to_le_bytes());
    body.extend_from_slice(&block_align.to_le_bytes());
    body.extend_from_slice(&bits_per_sample.to_le_bytes());

    for (id, payload) in extra_chunks {
        body.extend_from_slice(*id);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }

    // `data` chunk
    body.extend_from_slice(b"data");
    body.extend_from_slice(&(pcm_data.len() as u32).to_le_bytes());
    body.extend_from_slice(pcm_data);
    if pcm_data.len() % 2 == 1 {
        body.push(0);
    }

    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn sample_manifest() -> AssetManifest {
    AssetManifest {
        palette: None,
        asset: vec![
            AssetEntry {
                id: "audio_pulse_fire".to_owned(),
                path: "assets/audio/pulse_fire.wav".to_owned(),
                kind: "audio".to_owned(),
                blake3: "0".repeat(64),
                width_px: 0,
                height_px: 0,
                frame_count: 1,
                bytes: 128,
            },
            AssetEntry {
                id: "audio_bgm_crypt".to_owned(),
                path: "assets/audio/crypt_theme.wav".to_owned(),
                kind: "audio".to_owned(),
                blake3: "1".repeat(64),
                width_px: 0,
                height_px: 0,
                frame_count: 1,
                bytes: 256,
            },
            AssetEntry {
                id: "tex_hero".to_owned(),
                path: "assets/sprites/hero.png".to_owned(),
                kind: "spritesheet".to_owned(),
                blake3: "2".repeat(64),
                width_px: 64,
                height_px: 64,
                frame_count: 4,
                bytes: 512,
            },
        ],
    }
}

#[test]
fn crate_metadata_matches_workspace() {
    assert_eq!(crate_name(), "aetheria-audio");
}

#[test]
fn parses_and_validates_execution_spec_sample() {
    let table = parse_audio_table("tables/audio.toml", SPEC_SAMPLE_TOML)
        .expect("execution spec sample must parse");
    assert_eq!(table.buses.master_gain, 1.0);
    assert_eq!(table.buses.bgm_gain, 0.7);
    assert_eq!(table.buses.sfx_gain, 0.9);
    assert_eq!(table.buses.ui_gain, 0.8);

    let cue = table.cue.get("sfx_pulse_fire").expect("cue must exist");
    assert_eq!(cue.asset, "audio_pulse_fire");
    assert_eq!(cue.bus, AudioBus::Sfx);
    assert_eq!(cue.min_interval_ms, 35);
    assert_eq!(cue.max_voices, 4);
    assert_eq!(cue.spatial_falloff_radius, 240.0);

    let bgm = table.bgm.get("crypt_theme").expect("bgm must exist");
    assert_eq!(bgm.asset, "audio_bgm_crypt");
    assert_eq!(bgm.crossfade_ms, 600);
    assert!(bgm.looping);

    let diags = validate_audio_table("tables/audio.toml", SPEC_SAMPLE_TOML, &table);
    assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");

    let manifest_diags = validate_audio_table_with_manifest(
        "tables/audio.toml",
        SPEC_SAMPLE_TOML,
        &table,
        &sample_manifest(),
    );
    assert!(
        manifest_diags.is_empty(),
        "expected no manifest diagnostics, got {manifest_diags:?}"
    );
}

#[test]
fn schema_rejects_unknown_fields() {
    let bad = r#"
[buses]
master_gain = 1.0
bogus_knob = 0.5
"#;
    let diags = parse_audio_table("tables/audio.toml", bad).expect_err("must reject unknown field");
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].rule_id, "audio_toml_parse");
    assert!(diags[0].message.contains("unknown field"));
}

#[test]
fn validator_reports_invalid_fields_and_manifest_mismatches() {
    let bad = r#"
[buses]
master_gain = 2.5
sfx_gain = 1.25

[cue.bad_cue]
asset = "missing_asset"
bus = "sfx"
gain = -0.1
pitch_jitter = 1.0
max_voices = 0
spatial_falloff_radius = -10.0

[cue.wrong_kind]
asset = "tex_hero"
bus = "ui"

[bgm.empty_bgm]
asset = ""
"#;
    let table = parse_audio_table("tables/audio.toml", bad).expect("syntactically valid TOML");
    let diags =
        validate_audio_table_with_manifest("tables/audio.toml", bad, &table, &sample_manifest());
    let rule_ids: Vec<&str> = diags.iter().map(|d| d.rule_id.as_str()).collect();
    assert!(rule_ids.contains(&"invalid_audio_gain"));
    assert!(rule_ids.contains(&"audio_gain_above_unity"));
    assert!(rule_ids.contains(&"invalid_pitch_jitter"));
    assert!(rule_ids.contains(&"invalid_max_voices"));
    assert!(rule_ids.contains(&"invalid_spatial_falloff"));
    assert!(rule_ids.contains(&"unknown_audio_asset"));
    assert!(rule_ids.contains(&"unexpected_audio_asset_kind"));
    assert!(rule_ids.contains(&"empty_audio_asset_ref"));
}

#[test]
fn generates_json_schema_2020_12() {
    let schema = audio_table_json_schema();
    let json = serde_json::to_value(schema).expect("schema serializes to JSON");
    assert_eq!(
        json.get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert!(
        json.get("properties")
            .and_then(|v| v.get("buses"))
            .is_some()
    );
    assert!(json.get("properties").and_then(|v| v.get("cue")).is_some());
    assert!(json.get("properties").and_then(|v| v.get("bgm")).is_some());
}

#[test]
fn null_backend_records_events_and_validates_wav() {
    let mut backend = NullAudioBackend::new().with_wav_validation();
    let wav = build_wav(1, 1, 8000, 16, &[0u8; 16], &[]);
    backend
        .load_asset("audio_pulse_fire", &wav)
        .expect("valid WAV loads");
    assert_eq!(
        backend.loaded_assets().get("audio_pulse_fire"),
        Some(&wav.len())
    );

    let err = backend
        .load_asset("bad", b"not a wav")
        .expect_err("invalid WAV must fail");
    assert!(matches!(
        err,
        AudioError::InvalidFormat(WavError::TooShort { .. })
    ));

    let table = parse_audio_table("tables/audio.toml", SPEC_SAMPLE_TOML).expect("parse table");
    let mut planner = AudioPlanner::new(table, 42);
    let cue = PresentationCue::new(Tick::new(1), "sfx_pulse_fire", None, 0.0, 0.0, 1.0);
    let handles = planner
        .dispatch_cues(&mut backend, &[cue], 0.0, 0.0, 100)
        .expect("dispatch succeeds");
    assert_eq!(handles.len(), 1);
    assert_eq!(backend.sfx_count(), 1);

    planner
        .trigger_bgm(&mut backend, "crypt_theme")
        .expect("bgm trigger succeeds");
    assert_eq!(backend.current_bgm(), Some("crypt_theme"));

    let missing = planner.trigger_bgm(&mut backend, "unknown_track");
    assert!(matches!(missing, Err(AudioError::UnknownTrack(_))));

    backend.stop_all();
    assert_eq!(backend.current_bgm(), None);
    assert!(matches!(
        backend.events().last(),
        Some(RecordedAudioEvent::AllStopped)
    ));

    // Verify AudioBackend is object-safe.
    let mut boxed: Box<dyn AudioBackend> = Box::new(backend);
    boxed.set_bus_gain(AudioBus::Master, 0.5);
}

#[test]
fn planner_debounce_polyphony_and_expiration() {
    let toml = r#"
[buses]
master_gain = 1.0
sfx_gain = 1.0

[cue.rapid]
asset = "a_rapid"
bus = "sfx"
gain = 1.0
min_interval_ms = 50
max_voices = 2
"#;
    let table = parse_audio_table("tables/audio.toml", toml).expect("parse");
    let mut planner = AudioPlanner::new(table, 7).with_voice_duration_ms(200);
    let cue = PresentationCue::new(Tick::new(1), "rapid", None, 0.0, 0.0, 1.0);

    // First trigger at t=0 must succeed (0 is not treated as an unset sentinel).
    assert!(matches!(
        planner.plan_cue(&cue, 0.0, 0.0, 0),
        PlanOutcome::Play(_)
    ));
    // Within debounce window (49 ms < 50 ms).
    assert_eq!(
        planner.plan_cue(&cue, 0.0, 0.0, 49),
        PlanOutcome::Drop {
            cue_id: "rapid".to_owned(),
            reason: DropReason::Debounced,
        }
    );
    // Second trigger at t=50 succeeds (2 voices now active).
    assert!(matches!(
        planner.plan_cue(&cue, 0.0, 0.0, 50),
        PlanOutcome::Play(_)
    ));
    // Third trigger at t=150 passes debounce but hits max_voices = 2.
    assert_eq!(
        planner.plan_cue(&cue, 0.0, 0.0, 150),
        PlanOutcome::Drop {
            cue_id: "rapid".to_owned(),
            reason: DropReason::VoiceCapExceeded,
        }
    );
    // At t=200 first voice expires; third trigger now succeeds.
    assert!(matches!(
        planner.plan_cue(&cue, 0.0, 0.0, 200),
        PlanOutcome::Play(_)
    ));
    assert_eq!(planner.stats().played, 3);
    assert_eq!(planner.stats().dropped_debounced, 1);
    assert_eq!(planner.stats().dropped_voice_cap, 1);

    // Explicit stop_all clears active voices immediately.
    planner.stop_all();
    assert_eq!(planner.active_voice_count(200), 0);
}

#[test]
fn planner_spatial_attenuation_pan_and_master_bus_no_double_scale() {
    let toml = r#"
[buses]
master_gain = 0.5
sfx_gain = 0.8

[cue.spatial]
asset = "a_spatial"
bus = "sfx"
gain = 1.0
spatial_falloff_radius = 100.0

[cue.master_ui]
asset = "a_ui"
bus = "master"
gain = 1.0
"#;
    let table = parse_audio_table("tables/audio.toml", toml).expect("parse");
    let mut planner = AudioPlanner::new(table, 99);

    // At listener: attenuation = 1.0, pan = 0.0, gain = 0.5 * 0.8 * 1.0 = 0.4.
    let at_listener = PresentationCue::new(Tick::new(1), "spatial", None, 10.0, 20.0, 1.0);
    let PlanOutcome::Play(req0) = planner.plan_cue(&at_listener, 10.0, 20.0, 100) else {
        panic!("expected Play at listener");
    };
    assert!((req0.gain - 0.4).abs() < 1e-6);
    assert_eq!(req0.pan, 0.0);
    assert_eq!(req0.world_pos, Some([10.0, 20.0]));

    // Half radius to the right: dist = 50 -> linear = 0.5 -> atten = 0.25, pan = +0.5.
    let right = PresentationCue::new(Tick::new(2), "spatial", None, 60.0, 20.0, 1.0);
    let PlanOutcome::Play(req_r) = planner.plan_cue(&right, 10.0, 20.0, 200) else {
        panic!("expected Play at half radius");
    };
    assert!((req_r.gain - 0.1).abs() < 1e-6);
    assert!((req_r.pan - 0.5).abs() < 1e-6);

    // Half radius to the left: pan = -0.5.
    let left = PresentationCue::new(Tick::new(3), "spatial", None, -40.0, 20.0, 1.0);
    let PlanOutcome::Play(req_l) = planner.plan_cue(&left, 10.0, 20.0, 300) else {
        panic!("expected Play on left");
    };
    assert!((req_l.pan + 0.5).abs() < 1e-6);

    // At/beyond falloff radius -> OutOfRange.
    let far = PresentationCue::new(Tick::new(4), "spatial", None, 110.0, 20.0, 1.0);
    assert_eq!(
        planner.plan_cue(&far, 10.0, 20.0, 400),
        PlanOutcome::Drop {
            cue_id: "spatial".to_owned(),
            reason: DropReason::OutOfRange,
        }
    );

    // Master bus cue must NOT multiply master_gain twice (expected 0.5, not 0.25).
    let master_cue = PresentationCue::new(Tick::new(5), "master_ui", None, 999.0, 999.0, 1.0);
    let PlanOutcome::Play(req_m) = planner.plan_cue(&master_cue, 0.0, 0.0, 500) else {
        panic!("expected Play for master_ui");
    };
    assert!((req_m.gain - 0.5).abs() < 1e-6);
    assert_eq!(req_m.pan, 0.0);
    assert_eq!(req_m.world_pos, None);

    // Muting master bus suppresses playback cleanly.
    planner.set_bus_gain(AudioBus::Master, 0.0);
    assert_eq!(
        planner.plan_cue(&master_cue, 0.0, 0.0, 600),
        PlanOutcome::Drop {
            cue_id: "master_ui".to_owned(),
            reason: DropReason::Muted,
        }
    );
}

#[test]
fn planner_pitch_jitter_is_deterministic_and_bounded() {
    let table: AudioTableSpec =
        parse_audio_table("tables/audio.toml", SPEC_SAMPLE_TOML).expect("parse");
    let cue = PresentationCue::new(Tick::new(1), "sfx_pulse_fire", None, 0.0, 0.0, 1.0);

    let mut p1 = AudioPlanner::new(table.clone(), 12345).with_voice_duration_ms(1);
    let mut p2 = AudioPlanner::new(table.clone(), 12345).with_voice_duration_ms(1);
    let mut p_other = AudioPlanner::new(table, 67890).with_voice_duration_ms(1);

    let mut seq1 = Vec::new();
    let mut seq2 = Vec::new();
    let mut seq_other = Vec::new();

    for i in 0..16u64 {
        let now = i * 100;
        let (PlanOutcome::Play(r1), PlanOutcome::Play(r2), PlanOutcome::Play(r3)) = (
            p1.plan_cue(&cue, 0.0, 0.0, now),
            p2.plan_cue(&cue, 0.0, 0.0, now),
            p_other.plan_cue(&cue, 0.0, 0.0, now),
        ) else {
            panic!("expected Play on spaced ticks");
        };
        assert!(
            (0.94..=1.06).contains(&r1.pitch),
            "pitch {} out of bounds",
            r1.pitch
        );
        seq1.push(r1.pitch.to_bits());
        seq2.push(r2.pitch.to_bits());
        seq_other.push(r3.pitch.to_bits());
    }

    assert_eq!(
        seq1, seq2,
        "same seed must produce identical pitch sequence"
    );
    assert_ne!(
        seq1, seq_other,
        "different presentation seeds should vary pitch jitter"
    );
}

#[test]
fn planner_enforces_global_voice_cap() {
    let toml = r#"
[cue.a]
asset = "a"
max_voices = 8

[cue.b]
asset = "b"
max_voices = 8
"#;
    let table = parse_audio_table("tables/audio.toml", toml).expect("parse");
    let mut planner = AudioPlanner::new(table, 1)
        .with_global_max_voices(2)
        .with_voice_duration_ms(500);
    let ca = PresentationCue::new(Tick::new(1), "a", None, 0.0, 0.0, 1.0);
    let cb = PresentationCue::new(Tick::new(1), "b", None, 0.0, 0.0, 1.0);

    assert!(matches!(
        planner.plan_cue(&ca, 0.0, 0.0, 10),
        PlanOutcome::Play(_)
    ));
    assert!(matches!(
        planner.plan_cue(&cb, 0.0, 0.0, 10),
        PlanOutcome::Play(_)
    ));
    assert_eq!(
        planner.plan_cue(&ca, 0.0, 0.0, 10),
        PlanOutcome::Drop {
            cue_id: "a".to_owned(),
            reason: DropReason::GlobalVoiceCapExceeded,
        }
    );
}

#[test]
fn wav_parser_supports_pcm_float_and_odd_auxiliary_chunks() {
    let pcm = vec![0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    let junk = b"odd"; // 3 bytes -> requires 1 pad byte
    let wav = build_wav(1, 2, 4000, 16, &pcm, &[(b"JUNK", junk)]);
    let info = parse_wav_header(&wav).expect("valid stereo PCM16 WAV with odd JUNK chunk");
    assert_eq!(info.format, WavFormat::Pcm);
    assert_eq!(info.channels, 2);
    assert_eq!(info.sample_rate, 4000);
    assert_eq!(info.bits_per_sample, 16);
    assert_eq!(info.block_align, 4);
    assert_eq!(info.byte_rate, 16000);
    assert_eq!(info.data_len, 8);
    assert_eq!(info.frame_count, 2);
    assert_eq!(info.duration_ms, 0);
    assert_eq!(wav_pcm_bytes(&wav, &info).expect("slice"), pcm.as_slice());

    // 48 kHz mono 32-bit float, 4800 frames = 100 ms.
    let float_pcm = vec![0u8; 4800 * 4];
    let fwav = build_wav(3, 1, 48000, 32, &float_pcm, &[]);
    let finfo = parse_wav_header(&fwav).expect("valid IEEE float WAV");
    assert_eq!(finfo.format, WavFormat::IeeeFloat);
    assert_eq!(finfo.frame_count, 4800);
    assert_eq!(finfo.duration_ms, 100);
}

#[test]
fn wav_parser_rejects_malformed_headers_without_panicking() {
    assert!(matches!(
        parse_wav_header(&[]),
        Err(WavError::TooShort { .. })
    ));

    let mut bad_riff = build_wav(1, 1, 8000, 16, &[0u8; 4], &[]);
    bad_riff[0..4].copy_from_slice(b"NOPE");
    assert_eq!(
        parse_wav_header(&bad_riff),
        Err(WavError::InvalidRiffHeader)
    );

    let mut bad_wave = build_wav(1, 1, 8000, 16, &[0u8; 4], &[]);
    bad_wave[8..12].copy_from_slice(b"AVI ");
    assert_eq!(
        parse_wav_header(&bad_wave),
        Err(WavError::InvalidWaveHeader)
    );

    // Unsupported format tag (2 = MS ADPCM).
    let adpcm = build_wav(2, 1, 8000, 16, &[0u8; 4], &[]);
    assert_eq!(
        parse_wav_header(&adpcm),
        Err(WavError::UnsupportedFormat(2))
    );

    // Unaligned data chunk for stereo 16-bit (block_align = 4, data_len = 5).
    let unaligned = build_wav(1, 2, 8000, 16, &[0u8; 5], &[]);
    assert_eq!(
        parse_wav_header(&unaligned),
        Err(WavError::DataLengthNotAligned {
            data_len: 5,
            block_align: 4,
        })
    );

    // Corrupted block_align.
    let mut bad_align = build_wav(1, 2, 8000, 16, &[0u8; 8], &[]);
    bad_align[32..34].copy_from_slice(&2u16.to_le_bytes());
    assert!(matches!(
        parse_wav_header(&bad_align),
        Err(WavError::InvalidBlockAlign {
            expected: 4,
            actual: 2,
        })
    ));

    // Missing data chunk.
    let mut no_data = Vec::new();
    no_data.extend_from_slice(b"RIFF");
    no_data.extend_from_slice(&28u32.to_le_bytes());
    no_data.extend_from_slice(b"WAVEfmt ");
    no_data.extend_from_slice(&16u32.to_le_bytes());
    no_data.extend_from_slice(&1u16.to_le_bytes());
    no_data.extend_from_slice(&1u16.to_le_bytes());
    no_data.extend_from_slice(&8000u32.to_le_bytes());
    no_data.extend_from_slice(&16000u32.to_le_bytes());
    no_data.extend_from_slice(&2u16.to_le_bytes());
    no_data.extend_from_slice(&16u16.to_le_bytes());
    assert_eq!(parse_wav_header(&no_data), Err(WavError::MissingDataChunk));

    // Zero-sized sample rate.
    let mut zero_sr = build_wav(1, 1, 8000, 16, &[0u8; 4], &[]);
    zero_sr[24..28].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        parse_wav_header(&zero_sr),
        Err(WavError::InvalidSampleRate(0))
    );

    // Truncated RIFF buffer.
    let valid = build_wav(1, 1, 8000, 16, &[0u8; 16], &[]);
    assert!(matches!(
        parse_wav_header(&valid[..valid.len() - 4]),
        Err(WavError::TooShort { .. })
    ));
}

#[test]
fn audio_planner_is_read_only_and_isolated_by_presentation_seed() {
    let table = parse_audio_table("tables/audio.toml", SPEC_SAMPLE_TOML).expect("parse");
    let cues: Vec<PresentationCue> = (0..10u64)
        .map(|i| {
            PresentationCue::new(
                Tick::new(i),
                "sfx_pulse_fire",
                None,
                (i as f32) * 4.0,
                0.0,
                1.0,
            )
        })
        .collect();
    let cues_snapshot = cues.clone();

    let mut planner_a = AudioPlanner::new(table.clone(), 111);
    let mut planner_a_repeat = AudioPlanner::new(table.clone(), 111);
    let mut planner_b = AudioPlanner::new(table, 999_999);
    planner_b.set_bus_gain(AudioBus::Master, 0.25);

    let mut backend_a = NullAudioBackend::new();
    let mut backend_a_repeat = NullAudioBackend::new();
    let mut backend_b = NullAudioBackend::new();

    for (i, cue) in cues.iter().enumerate() {
        let now_ms = (i as u64) * 100;
        let _ =
            planner_a.dispatch_cues(&mut backend_a, std::slice::from_ref(cue), 0.0, 0.0, now_ms);
        let _ = planner_a_repeat.dispatch_cues(
            &mut backend_a_repeat,
            std::slice::from_ref(cue),
            0.0,
            0.0,
            now_ms,
        );
        let _ = planner_b.dispatch_cues(
            &mut backend_b,
            std::slice::from_ref(cue),
            50.0,
            10.0,
            now_ms,
        );
    }

    assert_eq!(cues, cues_snapshot);
    assert_eq!(backend_a.events(), backend_a_repeat.events());
    assert!(backend_a.sfx_count() > 0);
    assert!(backend_b.sfx_count() > 0);
    assert_ne!(backend_a.events(), backend_b.events());
}
