use aetheria_audio::{
    AudioBackend, AudioBus, AudioBusGraph, AudioBusGraphError, AudioEffectChain, AudioPlayRequest,
    DelayLine, EqBand, EqBandKind, ParametricEq, SoftwareMixerBackend,
};
use aetheria_math::sin_f32;
use core::f32::consts::PI;

fn assert_close(actual: f32, expected: f32, eps: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= eps,
        "{label}: expected {expected}, got {actual}"
    );
}

fn sine_wave(frames: usize, sample_rate: f32, freq_hz: f32, amplitude: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let phase = 2.0 * PI * freq_hz * i as f32 / sample_rate;
            amplitude * sin_f32(phase)
        })
        .collect()
}

fn rms(samples: &[f32]) -> f32 {
    let sum: f64 = samples
        .iter()
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum();
    (sum / samples.len() as f64).sqrt() as f32
}

fn eq_ratio(band: EqBand, sample_rate: f32, freq_hz: f32) -> f32 {
    let frames = 16_384;
    let input = sine_wave(frames, sample_rate, freq_hz, 0.25);
    let mut eq = ParametricEq::with_band(sample_rate, band);
    let processed: Vec<f32> = input.iter().map(|&x| eq.process_mono(x)).collect();
    rms(&processed[4_096..]) / rms(&input[4_096..])
}

fn make_eq() -> ParametricEq {
    let mut eq = ParametricEq::new(44_100.0);
    eq.add_band(EqBand::peak(1_000.0, 6.0, 1.5));
    eq.add_band(EqBand::high_shelf(6_000.0, -3.0));
    eq
}

fn make_delay() -> DelayLine {
    DelayLine::with_params(44_100.0, 200.0, 15.0, 0.4, 0.35)
}

fn make_chain() -> AudioEffectChain {
    let mut chain = AudioEffectChain::new(44_100.0);
    chain.push_eq(make_eq());
    chain.push_delay(make_delay());
    chain
}

fn clean_mixer() -> SoftwareMixerBackend {
    let mut mixer = SoftwareMixerBackend::new(44_100).with_max_voices(8);
    mixer.set_bus_gain(AudioBus::Master, 1.0);
    mixer.set_bus_gain(AudioBus::Sfx, 1.0);
    mixer.set_bus_reverb_send(AudioBus::Sfx, 0.0);
    mixer.set_sidechain_enabled(false);
    mixer
}

fn tone_cue(bus: AudioBus) -> AudioPlayRequest {
    AudioPlayRequest {
        cue_id: "sfx.tone".to_owned(),
        asset_id: "tone".to_owned(),
        bus,
        gain: 1.0,
        pan: -1.0,
        pitch: 1.0,
        looping: true,
        now_ms: 0,
        tick: None,
        world_pos: None,
    }
}

fn fx_chain() -> AudioEffectChain {
    let mut chain = AudioEffectChain::new(44_100.0);
    let mut eq = ParametricEq::new(44_100.0);
    eq.add_band(EqBand::peak(1_000.0, 6.0, 1.0));
    chain.push_eq(eq);
    let mut delay = DelayLine::new(44_100.0, 200.0);
    delay.set_params(5.0, 0.25, 0.5);
    chain.push_delay(delay);
    chain
}

#[test]
fn parametric_eq_flat_boost_cut_and_sanitization() {
    let input = sine_wave(256, 44_100.0, 1_000.0, 0.25);
    let mut empty = ParametricEq::new(44_100.0);
    assert!(empty.is_empty());
    for &sample in &input {
        assert_eq!(empty.process_mono(sample).to_bits(), sample.to_bits());
    }

    // A 0 dB peak band is an exact pass-through after sanitization.
    let mut flat = ParametricEq::with_band(44_100.0, EqBand::peak(1_000.0, 0.0, 1.0));
    assert_eq!(flat.bands().len(), 1);
    for &sample in &input {
        assert_eq!(flat.process_mono(sample).to_bits(), sample.to_bits());
    }

    let boost = eq_ratio(EqBand::peak(1_000.0, 12.0, 2.0), 44_100.0, 1_000.0);
    assert!(
        (3.4..=4.6).contains(&boost),
        "expected +12 dB (~3.98x) at center, got {boost}"
    );
    let cut = eq_ratio(EqBand::peak(1_000.0, -12.0, 2.0), 44_100.0, 1_000.0);
    assert!(
        (0.20..=0.32).contains(&cut),
        "expected -12 dB (~0.25x) at center, got {cut}"
    );

    let low_band = EqBand::low_shelf(500.0, 9.0);
    let low_ratio = eq_ratio(low_band, 44_100.0, 120.0);
    let low_high_ratio = eq_ratio(low_band, 44_100.0, 8_000.0);
    assert!(low_ratio > 2.0, "low shelf boost at 120 Hz: {low_ratio}");
    assert!(
        low_high_ratio < 1.35,
        "low shelf should barely touch 8 kHz: {low_high_ratio}"
    );

    let high_band = EqBand::high_shelf(3_000.0, 9.0);
    let high_ratio = eq_ratio(high_band, 44_100.0, 8_000.0);
    let high_low_ratio = eq_ratio(high_band, 44_100.0, 200.0);
    assert!(high_ratio > 2.0, "high shelf boost at 8 kHz: {high_ratio}");
    assert!(
        high_low_ratio < 1.25,
        "high shelf should barely touch 200 Hz: {high_low_ratio}"
    );

    let mut sanitized = ParametricEq::new(8_000.0);
    sanitized.add_band(EqBand {
        kind: EqBandKind::Peak,
        freq_hz: f32::NAN,
        gain_db: f32::INFINITY,
        q: f32::NEG_INFINITY,
    });
    sanitized.add_band(EqBand {
        kind: EqBandKind::LowShelf,
        freq_hz: 99_000.0,
        gain_db: -99.0,
        q: 0.0,
    });
    sanitized.add_band(EqBand::high_shelf(-5.0, 100.0));
    let bands = sanitized.bands();
    assert_eq!(bands.len(), 3);
    for band in bands {
        assert!(band.freq_hz.is_finite());
        assert!((20.0..=3_600.0).contains(&band.freq_hz));
        assert!(band.gain_db.is_finite());
        assert!((-24.0..=24.0).contains(&band.gain_db));
        assert!(band.q.is_finite());
        assert!((0.1..=18.0).contains(&band.q));
    }
    assert_eq!(bands[0].freq_hz, 1_000.0);
    assert_eq!(bands[0].gain_db, 0.0);
    assert_eq!(bands[1].freq_hz, 3_600.0);
    assert_eq!(bands[1].gain_db, -24.0);
    assert_eq!(bands[1].q, 0.1);
    assert_eq!(bands[2].freq_hz, 20.0);
    assert_eq!(bands[2].gain_db, 24.0);

    for _ in 0..12 {
        sanitized.add_band(EqBand::peak(500.0, 1.0, 1.0));
    }
    assert_eq!(sanitized.len(), 8);
    sanitized.set_bands([EqBand::peak(440.0, 3.0, 1.0)]);
    assert_eq!(sanitized.len(), 1);
    sanitized.clear();
    assert!(sanitized.is_empty());
    assert_eq!(
        sanitized.process_stereo(f32::NAN, f32::INFINITY),
        (0.0, 0.0)
    );
}

#[test]
fn parametric_eq_is_deterministic_and_reset_clears_state() {
    let input = sine_wave(2_048, 44_100.0, 440.0, 0.4);
    let mut first = make_eq();
    let mut second = make_eq();
    for (i, &sample) in input.iter().enumerate() {
        let a = first.process_mono(sample);
        let b = second.process_mono(sample);
        assert_eq!(a.to_bits(), b.to_bits(), "deterministic EQ sample {i}");
    }

    first.reset();
    let mut fresh = make_eq();
    for (i, &sample) in input.iter().enumerate() {
        let reset_sample = first.process_mono(sample);
        let fresh_sample = fresh.process_mono(sample);
        assert_eq!(
            reset_sample.to_bits(),
            fresh_sample.to_bits(),
            "reset EQ sample {i}"
        );
        assert!(reset_sample.is_finite());
    }
}

#[test]
fn delay_line_impulse_response_feedback_bounds_and_reset() {
    let mut delay = DelayLine::new(8_000.0, 100.0);
    assert_eq!(delay.sample_rate(), 8_000.0);
    assert_eq!(delay.max_delay_samples(), 800);
    assert!(delay.delay_samples() >= 1 && delay.delay_samples() <= 800);
    assert!(delay.feedback() >= 0.0 && delay.feedback() < 1.0);
    assert!((0.0..=1.0).contains(&delay.mix()));

    delay.set_params(10.0, 0.5, 0.5);
    assert_eq!(delay.delay_samples(), 80);
    assert_close(delay.delay_ms(), 10.0, 1e-4, "delay ms");
    assert_eq!(delay.feedback(), 0.5);
    assert_eq!(delay.mix(), 0.5);

    let mut left = vec![0.0_f32; 300];
    let mut right = vec![0.0_f32; 300];
    for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
        let input = if i == 0 { 1.0 } else { 0.0 };
        let (out_l, out_r) = delay.process_stereo(input, input);
        *l = out_l;
        *r = out_r;
    }
    assert_close(left[0], 0.5, 1e-6, "dry impulse");
    for (i, sample) in left.iter().enumerate().take(80).skip(1) {
        assert!(sample.abs() < 1e-7, "silence before echo at {i}");
    }
    assert_close(left[80], 0.5, 1e-6, "first echo");
    assert_close(left[160], 0.25, 1e-6, "second echo");
    assert_close(left[240], 0.125, 1e-6, "third echo");
    assert_eq!(left, right);

    delay.set_params(99_999.0, 2.0, 5.0);
    assert_eq!(delay.delay_samples(), delay.max_delay_samples());
    assert_eq!(delay.feedback(), 0.95);
    assert_eq!(delay.mix(), 1.0);
    delay.set_params(-5.0, -2.0, -1.0);
    assert_eq!(delay.delay_samples(), 8);
    assert_eq!(delay.feedback(), 0.0);
    assert_eq!(delay.mix(), 0.0);
    delay.set_params(f32::NAN, f32::NAN, f32::NAN);
    assert!(delay.delay_ms().is_finite());
    assert!((1.0..=100.0).contains(&delay.delay_ms()));
    assert!((0.0..=0.95).contains(&delay.feedback()));
    assert!((0.0..=1.0).contains(&delay.mix()));

    let mut deterministic_a = DelayLine::with_params(8_000.0, 100.0, 10.0, 0.5, 0.5);
    let mut deterministic_b = DelayLine::with_params(8_000.0, 100.0, 10.0, 0.5, 0.5);
    for i in 0..128 {
        let input = sin_f32(i as f32 * 0.07) * 0.5;
        let (al, ar) = deterministic_a.process_stereo(input, -input);
        let (bl, br) = deterministic_b.process_stereo(input, -input);
        assert_eq!(al.to_bits(), bl.to_bits());
        assert_eq!(ar.to_bits(), br.to_bits());
    }

    deterministic_a.reset();
    assert_eq!(deterministic_a.delay_samples(), 80);
    for i in 0..200 {
        let (l, r) = deterministic_a.process_stereo(0.0, 0.0);
        assert_eq!(l, 0.0, "reset clears buffer at {i}");
        assert_eq!(r, 0.0);
    }
}

#[test]
fn audio_effect_chain_ordered_processing_interleaved_bypass_and_reset() {
    let mut chain = make_chain();
    assert_eq!(chain.len(), 2);
    assert!(!chain.is_empty());
    assert_eq!(chain.stages().len(), 2);
    assert_eq!(chain.sample_rate(), 44_100.0);

    let mut eq = make_eq();
    let mut delay = make_delay();
    for i in 0..512 {
        let l = sin_f32(i as f32 * 0.11) * 0.4;
        let r = sin_f32(i as f32 * 0.17 + 0.5) * 0.3;
        let (ml, mr) = eq.process_stereo(l, r);
        let (ml, mr) = delay.process_stereo(ml, mr);
        let (cl, cr) = chain.process_stereo(l, r);
        assert_eq!(cl.to_bits(), ml.to_bits(), "ordered chain left {i}");
        assert_eq!(cr.to_bits(), mr.to_bits(), "ordered chain right {i}");
    }

    let base: Vec<f32> = (0..10).map(|i| sin_f32(i as f32 * 0.31) * 0.25).collect();
    let mut manual_chain = make_chain();
    let mut expected_even = Vec::with_capacity(base.len());
    for pair in base.as_chunks::<2>().0 {
        let (l, r) = manual_chain.process_stereo(pair[0], pair[1]);
        expected_even.push(l);
        expected_even.push(r);
    }

    let mut even = base.clone();
    let mut even_chain = make_chain();
    even_chain.process_interleaved(&mut even);
    for (i, (actual, expected)) in even.iter().zip(expected_even.iter()).enumerate() {
        assert_eq!(actual.to_bits(), expected.to_bits(), "even sample {i}");
    }

    let mut odd = base.clone();
    odd.push(0.25);
    let mut odd_chain = make_chain();
    odd_chain.process_interleaved(&mut odd);
    for (i, (actual, expected)) in odd[..10].iter().zip(even.iter()).enumerate() {
        assert_eq!(actual.to_bits(), expected.to_bits(), "odd pair {i}");
    }
    let expected_tail = even_chain.process_mono(0.25);
    assert_eq!(odd[10].to_bits(), expected_tail.to_bits(), "odd tail");

    let mut bypassed = make_chain();
    let mut peer = make_chain();
    bypassed.set_bypassed(true);
    assert!(bypassed.is_bypassed());
    for i in 0..64 {
        let l = 0.1 + i as f32 * 0.001;
        let r = -0.2 + i as f32 * 0.002;
        let (cl, cr) = bypassed.process_stereo(l, r);
        assert_eq!(cl.to_bits(), l.to_bits());
        assert_eq!(cr.to_bits(), r.to_bits());
    }
    assert_eq!(bypassed.process_stereo(f32::NAN, f32::INFINITY), (0.0, 0.0));
    bypassed.set_bypassed(false);
    for i in 0..64 {
        let l = sin_f32(i as f32 * 0.13) * 0.3;
        let r = sin_f32(i as f32 * 0.19) * 0.2;
        let (al, ar) = bypassed.process_stereo(l, r);
        let (bl, br) = peer.process_stereo(l, r);
        assert_eq!(al.to_bits(), bl.to_bits());
        assert_eq!(ar.to_bits(), br.to_bits());
    }

    bypassed.reset();
    let mut fresh = make_chain();
    for i in 0..128 {
        let l = sin_f32(i as f32 * 0.23) * 0.5;
        let (al, ar) = bypassed.process_stereo(l, -l * 0.5);
        let (bl, br) = fresh.process_stereo(l, -l * 0.5);
        assert_eq!(al.to_bits(), bl.to_bits(), "reset chain left {i}");
        assert_eq!(ar.to_bits(), br.to_bits(), "reset chain right {i}");
    }

    bypassed.clear();
    assert!(bypassed.is_empty());
    assert_eq!(bypassed.len(), 0);
    assert_eq!(bypassed.process_stereo(0.5, -0.25), (0.5, -0.25));

    let mut long_a = make_chain();
    let mut long_b = make_chain();
    for i in 0..4_096 {
        let l = sin_f32(i as f32 * 0.07) * 0.4;
        let r = sin_f32(i as f32 * 0.05 + 0.3) * 0.35;
        let (al, ar) = long_a.process_stereo(l, r);
        let (bl, br) = long_b.process_stereo(l, r);
        assert_eq!(al.to_bits(), bl.to_bits(), "long chain left {i}");
        assert_eq!(ar.to_bits(), br.to_bits(), "long chain right {i}");
        assert!(al.is_finite() && ar.is_finite());
    }
}

#[test]
fn mixer_master_effect_chain_changes_render_and_restores_default() {
    let mut default_mixer = clean_mixer();
    default_mixer.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    default_mixer.play_sfx(&tone_cue(AudioBus::Sfx)).unwrap();
    let default_out = default_mixer.render_stereo(256);

    let mut fx_mixer = clean_mixer();
    fx_mixer.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    fx_mixer.play_sfx(&tone_cue(AudioBus::Sfx)).unwrap();
    assert!(fx_mixer.master_effect_chain().is_none());
    fx_mixer.set_master_effect_chain(Some(fx_chain()));
    assert!(fx_mixer.master_effect_chain().is_some());
    fx_mixer
        .master_effect_chain_mut()
        .unwrap()
        .set_bypassed(false);
    let fx_out = fx_mixer.render_stereo(256);
    assert_eq!(fx_out.len(), default_out.len());
    assert!(
        fx_out
            .iter()
            .zip(default_out.iter())
            .any(|(a, b)| (a - b).abs() > 1e-4),
        "effect chain should change mixed output"
    );
    assert!(fx_out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));

    let mut fx_twin = clean_mixer();
    fx_twin.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    fx_twin.play_sfx(&tone_cue(AudioBus::Sfx)).unwrap();
    fx_twin.set_master_effect_chain(Some(fx_chain()));
    let fx_twin_out = fx_twin.render_stereo(256);
    for (i, (a, b)) in fx_out.iter().zip(fx_twin_out.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "FX deterministic sample {i}");
    }

    let mut restored = clean_mixer();
    restored.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    restored.play_sfx(&tone_cue(AudioBus::Sfx)).unwrap();
    restored.set_master_effect_chain(Some(fx_chain()));
    restored.set_master_effect_chain(None);
    assert!(restored.master_effect_chain().is_none());
    let restored_out = restored.render_stereo(256);
    for (i, (a, b)) in restored_out.iter().zip(default_out.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "restored default sample {i}");
    }
}

#[test]
fn set_bus_graph_and_master_effect_chain_compose_deterministically() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 0.9).unwrap();
    graph.add_bus("sfx", 0.5).unwrap();
    graph.set_parent("sfx", Some("master")).unwrap();

    let mut mixer = clean_mixer();
    mixer.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    mixer.play_sfx(&tone_cue(AudioBus::Sfx)).unwrap();
    mixer.set_bus_graph(Some(graph.clone())).unwrap();
    mixer.set_master_effect_chain(Some(fx_chain()));
    let out_a = mixer.render_stereo(256);

    assert!(matches!(
        mixer.set_bus_graph(Some(AudioBusGraph::new())),
        Err(AudioBusGraphError::MissingMaster)
    ));
    assert_eq!(mixer.bus_graph(), Some(&graph));
    assert!(mixer.has_bus_graph());
    assert_eq!(mixer.live_bus_count(), 2);

    let mut twin = clean_mixer();
    twin.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    twin.play_sfx(&tone_cue(AudioBus::Sfx)).unwrap();
    twin.set_bus_graph(Some(graph)).unwrap();
    twin.set_master_effect_chain(Some(fx_chain()));
    let out_b = twin.render_stereo(256);
    for (i, (a, b)) in out_a.iter().zip(out_b.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "live graph + FX sample {i}");
        assert!(a.is_finite() && a.abs() <= 1.0);
    }

    let mut plain = clean_mixer();
    plain.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    plain.play_sfx(&tone_cue(AudioBus::Sfx)).unwrap();
    let plain_out = plain.render_stereo(256);
    assert!(
        out_a
            .iter()
            .zip(plain_out.iter())
            .any(|(a, b)| (a - b).abs() > 1e-4)
    );
}
