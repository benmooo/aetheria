use aetheria_audio::{AudioBusSnapshotBlend, MixerSnapshot};

#[test]
fn mixer_snapshot_sanitizes_non_finite_and_out_of_range_values() {
    let dirty = MixerSnapshot {
        id: "dirty".to_owned(),
        master_gain: f32::NAN,
        bgm_gain: -5.0,
        sfx_gain: 9.0,
        ui_gain: f32::NEG_INFINITY,
        lowpass_cutoff_hz: 1.0,
        reverb_wet: 4.5,
    };

    let clean = dirty.sanitized();
    assert_eq!(clean.id, "dirty");
    assert_eq!(clean.master_gain, 1.0);
    assert_eq!(clean.bgm_gain, 0.0);
    assert_eq!(clean.sfx_gain, 2.0);
    assert_eq!(clean.ui_gain, 1.0);
    assert_eq!(clean.lowpass_cutoff_hz, 20.0);
    assert_eq!(clean.reverb_wet, 1.0);
}

#[test]
fn audio_bus_snapshot_blend_linear_and_smoothstep_curves() {
    let exploration = MixerSnapshot {
        id: "exploration".to_owned(),
        master_gain: 1.0,
        bgm_gain: 0.8,
        sfx_gain: 1.0,
        ui_gain: 0.6,
        lowpass_cutoff_hz: 20_000.0,
        reverb_wet: 0.1,
    };
    let underwater = MixerSnapshot {
        id: "underwater".to_owned(),
        master_gain: 0.9,
        bgm_gain: 0.4,
        sfx_gain: 0.6,
        ui_gain: 0.8,
        lowpass_cutoff_hz: 800.0,
        reverb_wet: 0.7,
    };

    // Linear blend.
    let mut linear = AudioBusSnapshotBlend::new(exploration.clone());
    assert!(linear.is_complete());
    assert_eq!(linear.current().id, "exploration");

    linear.start_transition(underwater.clone(), 1000);
    assert!(!linear.is_complete());
    assert_eq!(linear.current().bgm_gain, 0.8);

    let q1 = linear.advance_ms(250);
    assert_eq!(q1.id, "exploration->underwater");
    assert!((q1.bgm_gain - 0.7).abs() < 1e-6);
    assert!((q1.lowpass_cutoff_hz - 15_200.0).abs() < 1e-2);
    assert!((q1.reverb_wet - 0.25).abs() < 1e-6);

    let mid = linear.advance_ms(250);
    assert!((mid.bgm_gain - 0.6).abs() < 1e-6);
    assert!((mid.reverb_wet - 0.4).abs() < 1e-6);

    let done = linear.advance_ms(999);
    assert!(linear.is_complete());
    assert_eq!(done.id, "underwater");
    assert_eq!(done.lowpass_cutoff_hz, 800.0);

    // Smoothstep blend at t=0.25 -> u = 3*(0.25)^2 - 2*(0.25)^3 = 0.15625.
    let mut smooth = AudioBusSnapshotBlend::new(exploration).with_smoothstep(true);
    smooth.start_transition(underwater, 1000);
    let sq1 = smooth.advance_ms(250);
    let expected_bgm = 0.8 + (0.4 - 0.8) * 0.15625;
    assert!((sq1.bgm_gain - expected_bgm).abs() < 1e-6);
    let smid = smooth.advance_ms(250);
    assert!((smid.bgm_gain - 0.6).abs() < 1e-6);
}

#[test]
fn mid_transition_retarget_and_zero_duration_are_pop_free() {
    let a = MixerSnapshot {
        id: "a".to_owned(),
        master_gain: 1.0,
        bgm_gain: 1.0,
        sfx_gain: 1.0,
        ui_gain: 1.0,
        lowpass_cutoff_hz: 10_000.0,
        reverb_wet: 0.0,
    };
    let b = MixerSnapshot {
        id: "b".to_owned(),
        master_gain: 1.0,
        bgm_gain: 0.0,
        sfx_gain: 1.0,
        ui_gain: 1.0,
        lowpass_cutoff_hz: 2_000.0,
        reverb_wet: 1.0,
    };
    let c = MixerSnapshot {
        id: "c".to_owned(),
        master_gain: 0.5,
        bgm_gain: 0.5,
        sfx_gain: 0.5,
        ui_gain: 0.5,
        lowpass_cutoff_hz: 20_000.0,
        reverb_wet: 0.2,
    };

    let mut blend = AudioBusSnapshotBlend::new(a);
    blend.start_transition(b, 1000);
    let before = blend.advance_ms(500);
    assert!((before.bgm_gain - 0.5).abs() < 1e-6);
    assert!((before.lowpass_cutoff_hz - 6_000.0).abs() < 1e-2);

    // Retarget mid-flight: starting value must equal `before` with no discontinuity.
    blend.start_transition(c.clone(), 500);
    let after = blend.current();
    assert!((after.bgm_gain - before.bgm_gain).abs() < 1e-6);
    assert!((after.lowpass_cutoff_hz - before.lowpass_cutoff_hz).abs() < 1e-2);
    assert!((after.reverb_wet - before.reverb_wet).abs() < 1e-6);

    // Zero-duration snap completes immediately.
    blend.start_transition(c.clone(), 0);
    assert!(blend.is_complete());
    assert_eq!(blend.current(), c.sanitized());
}
