use aetheria_audio::{
    AudioBus, AudioPlayRequest, OCCLUSION_CLOSED_CUTOFF_HZ, OCCLUSION_MIN_GAIN,
    OCCLUSION_OPEN_CUTOFF_HZ, SoftwareMixerBackend, VoiceHandle, VoicePlayOptions, VoicePriority,
    occlusion_cutoff_hz, occlusion_gain_multiplier, sanitize_occlusion,
};
use aetheria_math::sin_f32;
use core::f32::consts::PI;

fn sine_stereo(sample_rate: u32, freq_hz: f32, frames: usize, amp: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = amp * sin_f32(2.0 * PI * freq_hz * (i as f32) / (sample_rate as f32));
        out.push(s);
        out.push(s);
    }
    out
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

fn make_request(cue_id: &str, asset_id: &str, looping: bool) -> AudioPlayRequest {
    AudioPlayRequest {
        cue_id: cue_id.to_owned(),
        asset_id: asset_id.to_owned(),
        bus: AudioBus::Ui,
        gain: 0.8,
        pitch: 1.0,
        pan: 0.0,
        looping,
        now_ms: 0,
        tick: None,
        world_pos: None,
    }
}

#[test]
fn voice_priority_stealing_is_deterministic_and_protects_higher_tiers() {
    assert!(VoicePriority::Low < VoicePriority::Normal);
    assert!(VoicePriority::Normal < VoicePriority::High);
    assert!(VoicePriority::High < VoicePriority::Critical);

    let sr = 48_000u32;
    let mut mixer = SoftwareMixerBackend::new(sr).with_max_voices(2);
    mixer.set_sidechain_enabled(false);
    mixer.register_stereo_pcm("tone", sr, sine_stereo(sr, 440.0, 4_800, 0.5));

    // Fill capacity with Normal and Low voices.
    let h_normal = mixer
        .play_sfx_with_options(
            &make_request("n1", "tone", false),
            VoicePlayOptions::new(VoicePriority::Normal, 0.0),
        )
        .unwrap()
        .unwrap();
    let h_low = mixer
        .play_sfx_with_options(
            &make_request("l1", "tone", false),
            VoicePlayOptions::new(VoicePriority::Low, 0.0),
        )
        .unwrap()
        .unwrap();
    assert_eq!(mixer.active_voice_count(), 2);

    // Incoming High steals the Low voice (not Normal).
    let h_high = mixer
        .play_sfx_with_options(
            &make_request("h1", "tone", false),
            VoicePlayOptions::new(VoicePriority::High, 0.0),
        )
        .unwrap()
        .unwrap();
    let active = mixer.active_voice_handles();
    assert!(active.contains(&h_normal));
    assert!(!active.contains(&h_low));
    assert!(active.contains(&h_high));
    assert_eq!(mixer.voice_priority(h_high), Some(VoicePriority::High));
    assert_eq!(mixer.steal_stats().stolen_voices, 1);

    // Incoming Critical steals the remaining Normal voice (lowest priority).
    let h_crit = mixer
        .play_sfx_with_options(
            &make_request("c1", "tone", false),
            VoicePlayOptions::new(VoicePriority::Critical, 0.0),
        )
        .unwrap()
        .unwrap();
    let active2 = mixer.active_voice_handles();
    assert!(!active2.contains(&h_normal));
    assert!(active2.contains(&h_high));
    assert!(active2.contains(&h_crit));

    // Now active voices are [High, Critical]. Incoming Low must be rejected, not steal!
    let rejected = mixer
        .play_sfx_with_options(
            &make_request("l2", "tone", false),
            VoicePlayOptions::new(VoicePriority::Low, 0.0),
        )
        .unwrap();
    assert_eq!(rejected, None);
    assert_eq!(mixer.active_voice_handles(), vec![h_high, h_crit]);
    assert_eq!(mixer.steal_stats().rejected_voices, 1);

    // Equal-priority tie-breaking steals oldest non-looping voice deterministically.
    let mut m_tie = SoftwareMixerBackend::new(sr).with_max_voices(2);
    m_tie.register_stereo_pcm("tone", sr, sine_stereo(sr, 440.0, 4_800, 0.5));
    let t1 = m_tie
        .play_sfx_with_options(
            &make_request("t1", "tone", true),
            VoicePlayOptions::new(VoicePriority::Normal, 0.0),
        )
        .unwrap()
        .unwrap();
    let t2 = m_tie
        .play_sfx_with_options(
            &make_request("t2", "tone", false),
            VoicePlayOptions::new(VoicePriority::Normal, 0.0),
        )
        .unwrap()
        .unwrap();
    let t3 = m_tie
        .play_sfx_with_options(
            &make_request("t3", "tone", false),
            VoicePlayOptions::new(VoicePriority::Normal, 0.0),
        )
        .unwrap()
        .unwrap();
    // Looping t1 preserved; non-looping t2 stolen.
    assert_eq!(m_tie.active_voice_handles(), vec![t1, t3]);
    assert_ne!(t2, VoiceHandle(0));
}

#[test]
fn per_voice_occlusion_attenuates_gain_and_low_passes_high_frequencies() {
    assert_eq!(sanitize_occlusion(-0.5), 0.0);
    assert_eq!(sanitize_occlusion(2.5), 1.0);
    assert_eq!(sanitize_occlusion(f32::NAN), 0.0);
    assert!((occlusion_gain_multiplier(0.0) - 1.0).abs() < 1e-6);
    assert!((occlusion_gain_multiplier(1.0) - OCCLUSION_MIN_GAIN).abs() < 1e-6);
    assert!((occlusion_cutoff_hz(0.0) - OCCLUSION_OPEN_CUTOFF_HZ).abs() < 1e-2);
    assert!((occlusion_cutoff_hz(1.0) - OCCLUSION_CLOSED_CUTOFF_HZ).abs() < 1e-2);

    let sr = 48_000u32;
    let hi_pcm = sine_stereo(sr, 6_000.0, 4_096, 0.7);
    let lo_pcm = sine_stereo(sr, 200.0, 4_096, 0.7);

    let mut m_clear = SoftwareMixerBackend::new(sr);
    m_clear.set_sidechain_enabled(false);
    m_clear.set_reverb_params(0.5, 0.5, 0.0);
    m_clear.register_stereo_pcm("hi", sr, hi_pcm.clone());
    m_clear.register_stereo_pcm("lo", sr, lo_pcm.clone());

    let mut m_occluded = m_clear.clone();

    let h_clear = m_clear
        .play_sfx_with_options(
            &make_request("hi_clear", "hi", false),
            VoicePlayOptions::new(VoicePriority::Normal, 0.0),
        )
        .unwrap()
        .unwrap();
    assert_eq!(m_clear.voice_occlusion(h_clear), Some(0.0));

    let h_occ = m_occluded
        .play_sfx_with_options(
            &make_request("hi_occ", "hi", false),
            VoicePlayOptions::new(VoicePriority::Normal, 1.0),
        )
        .unwrap()
        .unwrap();
    assert_eq!(m_occluded.voice_occlusion(h_occ), Some(1.0));

    let pcm_clear = m_clear.render_stereo(4_096);
    let pcm_occ = m_occluded.render_stereo(4_096);
    let rms_clear = rms(&pcm_clear[2_000..]);
    let rms_occ = rms(&pcm_occ[2_000..]);
    assert!(
        rms_occ < rms_clear * 0.05,
        "full occlusion must strongly filter 6 kHz tone (clear={rms_clear}, occ={rms_occ})"
    );

    // Low frequency still passes with ~0.25x gain attenuation rather than full filter cutoff.
    let mut m_lo_clear = SoftwareMixerBackend::new(sr);
    m_lo_clear.set_sidechain_enabled(false);
    m_lo_clear.set_reverb_params(0.5, 0.5, 0.0);
    m_lo_clear.register_stereo_pcm("lo", sr, lo_pcm);
    let mut m_lo_occ = m_lo_clear.clone();

    m_lo_clear
        .play_sfx_with_options(
            &make_request("lo_c", "lo", false),
            VoicePlayOptions::new(VoicePriority::Normal, 0.0),
        )
        .unwrap();
    let h_lo = m_lo_occ
        .play_sfx_with_options(
            &make_request("lo_o", "lo", false),
            VoicePlayOptions::new(VoicePriority::Normal, 1.0),
        )
        .unwrap()
        .unwrap();

    let out_lo_c = m_lo_clear.render_stereo(4_096);
    let out_lo_o = m_lo_occ.render_stereo(4_096);
    let ratio = rms(&out_lo_o[2_000..]) / rms(&out_lo_c[2_000..]);
    assert!(
        ratio > 0.15 && ratio < 0.35,
        "200 Hz occluded tone should attenuate mainly by occlusion gain (~0.25), got ratio {ratio}"
    );

    // Live occlusion update works on active handles.
    let mut m_live = SoftwareMixerBackend::new(sr);
    m_live.register_stereo_pcm("hi", sr, hi_pcm);
    let h_live = m_live
        .play_sfx_with_options(
            &make_request("live", "hi", true),
            VoicePlayOptions::new(VoicePriority::Normal, 0.0),
        )
        .unwrap()
        .unwrap();
    assert!(m_live.set_voice_occlusion(h_live, 0.75));
    assert_eq!(m_live.voice_occlusion(h_live), Some(0.75));
    assert!(!m_live.set_voice_occlusion(VoiceHandle(999_999), 0.5));
    let _ = h_lo;
}
