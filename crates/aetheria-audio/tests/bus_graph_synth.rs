use std::collections::BTreeMap;

use aetheria_audio::{
    AdsrEnvelope, AudioBackend, AudioBus, AudioBusGraph, AudioBusGraphError, AudioBusNode,
    AudioBusSend, AudioError, AudioPlayRequest, ProceduralSynth, SoftwareMixerBackend,
    SynthWaveform, SynthesizedClip, WavFormat, parse_wav_header, wav_pcm_bytes,
};

fn flat_envelope() -> AdsrEnvelope {
    AdsrEnvelope::new(0.0, 0.0, 1.0, 0.0)
}

fn assert_close(actual: f32, expected: f32, eps: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= eps,
        "{label}: expected {expected}, got {actual}"
    );
}

fn node_with_parent(gain: f32, parent: &str) -> AudioBusNode {
    let mut node = AudioBusNode::new(gain);
    node.parent = Some(parent.to_owned());
    node
}

fn window_rms(samples: &[f32], start: usize, end: usize) -> f32 {
    let slice = &samples[start..end];
    let sum: f64 = slice.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / slice.len() as f64).sqrt() as f32
}

fn sample_input(pairs: &[(&str, [f32; 2])]) -> BTreeMap<String, [f32; 2]> {
    pairs
        .iter()
        .map(|(id, frame)| ((*id).to_owned(), *frame))
        .collect()
}

fn build_graph(reverse: bool) -> AudioBusGraph {
    let mut graph = AudioBusGraph::new();
    let bus_order = if reverse {
        ["reverb", "ui", "sfx", "bgm", "master"]
    } else {
        ["master", "bgm", "sfx", "ui", "reverb"]
    };
    for name in bus_order {
        let gain = match name {
            "master" => 1.0,
            "bgm" => 0.7,
            "sfx" => 0.9,
            "ui" => 0.8,
            _ => 0.6,
        };
        graph.add_bus(name, gain).unwrap();
    }
    for name in ["bgm", "sfx", "ui", "reverb"] {
        graph.set_parent(name, Some("master")).unwrap();
    }
    graph.add_send("sfx", "reverb", 0.25).unwrap();
    graph
}

#[test]
fn default_graph_matches_audio_bus_defaults() {
    let graph = AudioBusGraph::with_default_buses();
    assert_eq!(graph.buses().len(), 4);
    assert_eq!(graph.master_bus(), Some("master"));
    assert!(graph.validate().is_ok());

    let out = graph
        .mix_channels(&sample_input(&[("sfx", [1.0, 0.5])]))
        .unwrap();
    assert_close(out["sfx"][0], 0.9, 1e-6, "sfx left");
    assert_close(out["sfx"][1], 0.45, 1e-6, "sfx right");
    assert_close(out["master"][0], 0.9, 1e-6, "master left");
    assert_close(out["master"][1], 0.45, 1e-6, "master right");

    let out = graph
        .mix_channels(&sample_input(&[("bgm", [1.0, 1.0]), ("ui", [1.0, -1.0])]))
        .unwrap();
    assert_close(out["master"][0], 1.5, 1e-6, "mixed left");
    assert_close(out["master"][1], -0.1, 1e-6, "mixed right");
}

#[test]
fn submix_gain_accumulates_along_parent_chain() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 1.0).unwrap();
    graph.add_bus("sub", 0.5).unwrap();
    graph.add_bus("sfx", 0.8).unwrap();
    graph.set_parent("sub", Some("master")).unwrap();
    graph.set_parent("sfx", Some("sub")).unwrap();

    let out = graph
        .mix_channels(&sample_input(&[("sfx", [1.0, 0.5])]))
        .unwrap();
    assert_close(out["sfx"][0], 0.8, 1e-6, "sfx left");
    assert_close(out["sub"][0], 0.4, 1e-6, "sub left");
    assert_close(out["master"][0], 0.4, 1e-6, "master left");
    assert_close(out["master"][1], 0.2, 1e-6, "master right");

    let single = graph.mix_source("sfx", [1.0, -1.0]).unwrap();
    assert_close(single[0], 0.4, 1e-6, "mix_source left");
    assert_close(single[1], -0.4, 1e-6, "mix_source right");
}

#[test]
fn sends_copy_signal_to_aux_without_removing_dry() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 1.0).unwrap();
    graph.add_bus("sfx", 1.0).unwrap();
    graph.add_bus("aux", 1.0).unwrap();
    graph.set_parent("sfx", Some("master")).unwrap();
    graph.set_parent("aux", Some("master")).unwrap();
    graph.add_send("sfx", "aux", 0.5).unwrap();

    let out = graph
        .mix_channels(&sample_input(&[("sfx", [1.0, 0.5])]))
        .unwrap();
    assert_close(out["sfx"][0], 1.0, 1e-6, "dry sfx left");
    assert_close(out["aux"][0], 0.5, 1e-6, "aux send left");
    assert_close(out["master"][0], 1.5, 1e-6, "master with send");
    assert_close(out["master"][1], 0.75, 1e-6, "master with send right");

    graph.set_mute("aux", true).unwrap();
    let out = graph
        .mix_channels(&sample_input(&[("sfx", [1.0, 0.5])]))
        .unwrap();
    assert_close(out["master"][0], 1.0, 1e-6, "dry signal survives");
    assert_close(out["aux"][0], 0.0, 0.0, "muted aux");
}

#[test]
fn feedback_sends_remain_finite_with_bounded_passes() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 1.0).unwrap();
    graph.add_bus("sfx", 1.0).unwrap();
    graph.add_bus("aux", 1.0).unwrap();
    graph.set_parent("sfx", Some("master")).unwrap();
    graph.set_parent("aux", Some("master")).unwrap();
    graph.add_send("sfx", "aux", 0.5).unwrap();
    graph.add_send("aux", "sfx", 0.25).unwrap();

    let out = graph
        .mix_channels(&sample_input(&[("sfx", [1.0, -1.0])]))
        .unwrap();
    assert!(out["master"][0].is_finite());
    assert!(out["master"][1].is_finite());
    assert!(out["master"][0] > 1.0);
    assert!(out["master"][0] < 4.0);
    assert_close(out["master"][0], -out["master"][1], 1e-6, "stereo symmetry");
}

#[test]
fn parent_cycles_self_routes_and_unknown_targets_are_rejected() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 1.0).unwrap();
    graph.add_bus("a", 1.0).unwrap();
    graph.add_bus("b", 1.0).unwrap();
    graph.set_parent("a", Some("b")).unwrap();

    assert!(matches!(
        graph.set_parent("b", Some("a")),
        Err(AudioBusGraphError::ParentCycle(_))
    ));
    assert_eq!(graph.bus("b").unwrap().parent, None);
    assert_eq!(graph.bus("a").unwrap().parent.as_deref(), Some("b"));
    assert!(graph.validate().is_ok());

    assert!(matches!(
        graph.set_parent("a", Some("a")),
        Err(AudioBusGraphError::SelfRoute(_))
    ));
    assert!(matches!(
        graph.set_parent("a", Some("ghost")),
        Err(AudioBusGraphError::UnknownBus(_))
    ));

    let mut cyclic = BTreeMap::new();
    let mut a = AudioBusNode::new(1.0);
    a.parent = Some("b".to_owned());
    let mut b = AudioBusNode::new(1.0);
    b.parent = Some("a".to_owned());
    cyclic.insert("a".to_owned(), a);
    cyclic.insert("b".to_owned(), b);
    let cyclic = AudioBusGraph::from_buses(cyclic);
    assert!(matches!(
        cyclic.validate(),
        Err(AudioBusGraphError::ParentCycle(_))
    ));
    assert!(matches!(
        cyclic.topological_order(),
        Err(AudioBusGraphError::ParentCycle(_))
    ));
    assert!(matches!(
        cyclic.mix_channels(&BTreeMap::new()),
        Err(AudioBusGraphError::ParentCycle(_))
    ));
}

#[test]
fn mute_and_solo_control_audibility_including_parents() {
    let mut graph = AudioBusGraph::with_default_buses();
    graph.set_mute("sfx", true).unwrap();
    let out = graph
        .mix_channels(&sample_input(&[("sfx", [1.0, 1.0]), ("bgm", [1.0, 1.0])]))
        .unwrap();
    assert_close(out["sfx"][0], 0.0, 0.0, "muted sfx");
    assert_close(out["master"][0], 0.7, 1e-6, "only bgm reaches master");

    graph.set_mute("sfx", false).unwrap();
    graph.set_solo("sfx", true).unwrap();
    let out = graph
        .mix_channels(&sample_input(&[("sfx", [1.0, 1.0]), ("bgm", [1.0, 1.0])]))
        .unwrap();
    assert_close(out["bgm"][0], 0.0, 0.0, "solo silences bgm");
    assert_close(out["master"][0], 0.9, 1e-6, "soloed sfx reaches master");

    let mut chain = AudioBusGraph::new();
    chain.add_bus("master", 1.0).unwrap();
    chain.add_bus("sub", 0.5).unwrap();
    chain.add_bus("sfx", 1.0).unwrap();
    chain.add_bus("bgm", 1.0).unwrap();
    chain.set_parent("sub", Some("master")).unwrap();
    chain.set_parent("sfx", Some("sub")).unwrap();
    chain.set_parent("bgm", Some("master")).unwrap();
    chain.set_solo("sfx", true).unwrap();
    let out = chain
        .mix_channels(&sample_input(&[("sfx", [1.0, 1.0]), ("bgm", [1.0, 1.0])]))
        .unwrap();
    assert_close(out["master"][0], 0.5, 1e-6, "solo parent gain applies");
    assert_close(out["bgm"][0], 0.0, 0.0, "non-solo bgm silent");

    chain.set_mute("sfx", true).unwrap();
    let out = chain
        .mix_channels(&sample_input(&[("sfx", [1.0, 1.0]), ("bgm", [1.0, 1.0])]))
        .unwrap();
    assert_close(
        out["master"][0],
        1.0,
        1e-6,
        "muted solo does not silence bgm",
    );
}

#[test]
fn ordering_hash_and_mix_are_independent_of_insertion_order() {
    let forward = build_graph(false);
    let reverse = build_graph(true);
    let expected_order = vec!["bgm", "reverb", "sfx", "ui", "master"];
    assert_eq!(forward.topological_order().unwrap(), expected_order);
    assert_eq!(reverse.topological_order().unwrap(), expected_order);
    assert_eq!(forward.graph_hash(), reverse.graph_hash());

    let summary = forward.summary().unwrap();
    assert_eq!(summary.bus_count, 5);
    assert_eq!(summary.send_count, 1);
    assert_eq!(summary.order, expected_order);
    assert_eq!(summary.hash, forward.graph_hash());

    let inputs = sample_input(&[("sfx", [0.8, -0.3]), ("ui", [0.2, 0.6])]);
    let out_forward = forward.mix_channels(&inputs).unwrap();
    let out_reverse = reverse.mix_channels(&inputs).unwrap();
    assert_eq!(out_forward.len(), out_reverse.len());
    for (id, frame) in &out_forward {
        let other = &out_reverse[id];
        assert_eq!(frame[0].to_bits(), other[0].to_bits(), "left bits for {id}");
        assert_eq!(
            frame[1].to_bits(),
            other[1].to_bits(),
            "right bits for {id}"
        );
    }

    let mut changed = forward.clone();
    changed.set_gain("sfx", 0.5).unwrap();
    assert_ne!(changed.graph_hash(), forward.graph_hash());
    let mut extra_send = forward.clone();
    extra_send.add_send("ui", "reverb", 0.1).unwrap();
    assert_ne!(extra_send.graph_hash(), forward.graph_hash());
}

#[test]
fn validation_rejects_bad_names_gains_sends_and_inputs() {
    let mut graph = AudioBusGraph::new();
    assert!(matches!(
        graph.add_bus("", 1.0),
        Err(AudioBusGraphError::InvalidBusName(_))
    ));
    assert!(matches!(
        graph.add_bus("   ", 1.0),
        Err(AudioBusGraphError::InvalidBusName(_))
    ));
    assert!(matches!(
        graph.add_bus("master", f32::NAN),
        Err(AudioBusGraphError::InvalidGain { .. })
    ));
    assert!(matches!(
        graph.add_bus("quiet", f32::INFINITY),
        Err(AudioBusGraphError::InvalidGain { .. })
    ));
    assert!(matches!(
        graph.add_bus("loud", 2.1),
        Err(AudioBusGraphError::InvalidGain { .. })
    ));
    assert!(matches!(
        graph.add_bus("neg", -0.1),
        Err(AudioBusGraphError::InvalidGain { .. })
    ));
    graph.add_bus("master", 1.0).unwrap();
    graph.add_bus("sfx", 1.0).unwrap();
    graph.add_bus("aux", 1.0).unwrap();
    assert!(matches!(
        graph.add_bus("sfx", 1.0),
        Err(AudioBusGraphError::DuplicateBus(_))
    ));
    assert!(matches!(
        graph.set_gain("ghost", 1.0),
        Err(AudioBusGraphError::UnknownBus(_))
    ));
    assert!(matches!(
        graph.set_mute("ghost", true),
        Err(AudioBusGraphError::UnknownBus(_))
    ));
    assert!(matches!(
        graph.set_solo("ghost", true),
        Err(AudioBusGraphError::UnknownBus(_))
    ));
    assert!(matches!(
        graph.add_send("ghost", "aux", 0.5),
        Err(AudioBusGraphError::UnknownBus(_))
    ));
    assert!(matches!(
        graph.add_send("sfx", "ghost", 0.5),
        Err(AudioBusGraphError::UnknownBus(_))
    ));
    assert!(matches!(
        graph.add_send("sfx", "sfx", 0.5),
        Err(AudioBusGraphError::SelfSend(_))
    ));
    assert!(matches!(
        graph.add_send("sfx", "aux", f32::NAN),
        Err(AudioBusGraphError::InvalidSendGain { .. })
    ));
    assert!(matches!(
        graph.add_send("sfx", "aux", 2.5),
        Err(AudioBusGraphError::InvalidSendGain { .. })
    ));
    assert!(matches!(
        graph.mix_channels(&sample_input(&[("ghost", [1.0, 1.0])])),
        Err(AudioBusGraphError::UnknownBus(_))
    ));
    assert!(matches!(
        graph.mix_channels(&sample_input(&[("sfx", [f32::NAN, 0.0])])),
        Err(AudioBusGraphError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        graph.mix_channels(&sample_input(&[("sfx", [0.0, f32::INFINITY])])),
        Err(AudioBusGraphError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        graph.mix_source("ghost", [1.0, 1.0]),
        Err(AudioBusGraphError::UnknownBus(_))
    ));

    let mut bad_gain = BTreeMap::new();
    bad_gain.insert("master".to_owned(), AudioBusNode::new(f32::NAN));
    assert!(matches!(
        AudioBusGraph::from_buses(bad_gain).validate(),
        Err(AudioBusGraphError::InvalidGain { .. })
    ));

    let mut bad_parent = BTreeMap::new();
    bad_parent.insert("master".to_owned(), node_with_parent(1.0, "ghost"));
    assert!(matches!(
        AudioBusGraph::from_buses(bad_parent).validate(),
        Err(AudioBusGraphError::UnknownBus(_))
    ));

    let mut bad_send = BTreeMap::new();
    let mut node = AudioBusNode::new(1.0);
    node.sends.push(AudioBusSend {
        target: "master".to_owned(),
        gain: 0.5,
    });
    bad_send.insert("sfx".to_owned(), node);
    assert!(matches!(
        AudioBusGraph::from_buses(bad_send).validate(),
        Err(AudioBusGraphError::UnknownBus(_))
    ));

    let mut duplicate_send = BTreeMap::new();
    duplicate_send.insert("sfx".to_owned(), AudioBusNode::new(1.0));
    duplicate_send.insert("aux".to_owned(), AudioBusNode::new(1.0));
    let mut node = AudioBusNode::new(1.0);
    node.sends.push(AudioBusSend {
        target: "aux".to_owned(),
        gain: 0.5,
    });
    node.sends.push(AudioBusSend {
        target: "aux".to_owned(),
        gain: 0.25,
    });
    duplicate_send.insert("sfx".to_owned(), node);
    assert!(matches!(
        AudioBusGraph::from_buses(duplicate_send).validate(),
        Err(AudioBusGraphError::DuplicateSend { .. })
    ));

    let mut bad_send_gain = BTreeMap::new();
    bad_send_gain.insert("sfx".to_owned(), AudioBusNode::new(1.0));
    bad_send_gain.insert("aux".to_owned(), AudioBusNode::new(1.0));
    let mut node = AudioBusNode::new(1.0);
    node.sends.push(AudioBusSend {
        target: "aux".to_owned(),
        gain: f32::INFINITY,
    });
    bad_send_gain.insert("sfx".to_owned(), node);
    assert!(matches!(
        AudioBusGraph::from_buses(bad_send_gain).validate(),
        Err(AudioBusGraphError::InvalidSendGain { .. })
    ));

    let mut self_send = BTreeMap::new();
    let mut node = AudioBusNode::new(1.0);
    node.sends.push(AudioBusSend {
        target: "sfx".to_owned(),
        gain: 0.5,
    });
    self_send.insert("sfx".to_owned(), node);
    assert!(matches!(
        AudioBusGraph::from_buses(self_send).validate(),
        Err(AudioBusGraphError::SelfSend(_))
    ));
}

#[test]
fn graph_descriptor_roundtrips_through_serde_and_schema() {
    let graph = build_graph(false);
    let json = serde_json::to_string(&graph).unwrap();
    let restored: AudioBusGraph = serde_json::from_str(&json).unwrap();
    assert_eq!(graph, restored);
    assert_eq!(graph.graph_hash(), restored.graph_hash());
    let summary_json = serde_json::to_string(&graph.summary().unwrap()).unwrap();
    assert!(summary_json.contains("\"bus_count\":5"));
    let schema = serde_json::to_string(&schemars::schema_for!(AudioBusGraph)).unwrap();
    assert!(schema.contains("AudioBusGraph"));
}

#[test]
fn synth_render_is_bit_identical_across_runs() {
    let synth = ProceduralSynth::laser(42);
    let first = synth.render().unwrap();
    let second = ProceduralSynth::laser(42).render().unwrap();
    assert_eq!(first.frames, second.frames);
    assert_eq!(first.samples.len(), second.samples.len());
    for (a, b) in first.samples.iter().zip(second.samples.iter()) {
        assert_eq!(a.to_bits(), b.to_bits());
    }
}

#[test]
fn waveforms_produce_finite_bounded_audio_with_expected_sine_frequency() {
    for waveform in [
        SynthWaveform::Sine,
        SynthWaveform::Square,
        SynthWaveform::Triangle,
        SynthWaveform::Saw,
        SynthWaveform::Noise,
    ] {
        let clip = ProceduralSynth::new(waveform, 440.0, 440.0, 200)
            .with_envelope(flat_envelope())
            .with_gain(0.5)
            .with_channels(1)
            .with_sample_rate(16_000)
            .with_seed(7)
            .render()
            .unwrap();
        assert_eq!(clip.frames, 3_200);
        assert_eq!(clip.samples.len(), 3_200);
        assert!(clip.rms() > 0.05, "rms for {waveform:?}");
        assert!(clip.peak() <= 1.0);
        assert!(clip.peak() > 0.0);
        assert!(clip.samples.iter().all(|s| s.is_finite()));
    }

    let sine = ProceduralSynth::new(SynthWaveform::Sine, 440.0, 440.0, 200)
        .with_envelope(flat_envelope())
        .with_gain(0.5)
        .with_channels(1)
        .with_sample_rate(16_000)
        .render()
        .unwrap();
    let rising = sine
        .samples
        .windows(2)
        .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
        .count();
    assert!(
        (rising as i64 - 88).abs() <= 2,
        "expected about 88 rising zero crossings, got {rising}"
    );

    let sweep = ProceduralSynth::new(SynthWaveform::Sine, 300.0, 1_200.0, 200)
        .with_envelope(flat_envelope())
        .with_gain(0.5)
        .with_channels(1)
        .with_sample_rate(8_000)
        .render()
        .unwrap();
    let early = sweep.samples[..400]
        .windows(2)
        .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
        .count();
    let late = sweep.samples[1_200..1_600]
        .windows(2)
        .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
        .count();
    assert!(
        late > early * 2,
        "sweep should increase zero crossings: early={early}, late={late}"
    );
}

#[test]
fn adsr_envelope_shapes_attack_decay_sustain_and_release_tail() {
    let envelope = AdsrEnvelope::new(50.0, 50.0, 0.4, 100.0);
    let clip = ProceduralSynth::new(SynthWaveform::Sine, 200.0, 200.0, 400)
        .with_envelope(envelope)
        .with_gain(1.0)
        .with_channels(1)
        .with_sample_rate(8_000)
        .render()
        .unwrap();
    assert_eq!(clip.frames, 3_200);
    assert_eq!(clip.samples[0], 0.0);
    assert_eq!(*clip.samples.last().unwrap(), 0.0);

    let early_attack = window_rms(&clip.samples, 0, 40);
    let late_attack = window_rms(&clip.samples, 280, 400);
    assert!(late_attack > early_attack * 4.0);

    let peak_region = clip.samples[380..420]
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    let sustain_region = clip.samples[1_000..1_600]
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak_region > sustain_region * 1.8);
    assert!((sustain_region - 0.4).abs() < 0.05);

    let sustain_rms = window_rms(&clip.samples, 1_200, 2_000);
    let tail_rms = window_rms(&clip.samples, 3_190, 3_200);
    assert!(sustain_rms > 0.1);
    assert!(tail_rms < sustain_rms * 0.1);
    for sample in &clip.samples[3_190..] {
        assert!(sample.is_finite());
    }
    assert!(clip.peak() <= 1.0);
}

#[test]
fn exact_frame_counts_for_durations_rates_and_channels() {
    for (duration_ms, sample_rate, expected_frames) in
        [(125, 44_100, 5_512), (1, 8_000, 8), (220, 48_000, 10_560)]
    {
        let synth = ProceduralSynth::new(SynthWaveform::Triangle, 440.0, 440.0, duration_ms)
            .with_sample_rate(sample_rate);
        assert_eq!(synth.frame_count().unwrap(), expected_frames);
        let stereo = synth.render().unwrap();
        assert_eq!(stereo.sample_rate, sample_rate);
        assert_eq!(stereo.channels, 2);
        assert_eq!(stereo.frames, expected_frames);
        assert_eq!(stereo.samples.len(), expected_frames * 2);

        let mono = synth.with_channels(1).render().unwrap();
        assert_eq!(mono.channels, 1);
        assert_eq!(mono.frames, expected_frames);
        assert_eq!(mono.samples.len(), expected_frames);
    }
}

#[test]
fn constant_power_pan_balances_channels_and_mono_ignores_pan() {
    let base = ProceduralSynth::new(SynthWaveform::Sine, 440.0, 440.0, 100)
        .with_envelope(flat_envelope())
        .with_gain(0.5)
        .with_sample_rate(8_000);

    let left = base.clone().with_pan(-1.0).render().unwrap();
    let left_l = left.channel_rms(0).unwrap();
    let left_r = left.channel_rms(1).unwrap();
    assert!(left_l > 0.05);
    assert!(left_r.abs() < 1e-6);

    let right = base.clone().with_pan(1.0).render().unwrap();
    assert!(right.channel_rms(0).unwrap().abs() < 1e-6);
    assert!(right.channel_rms(1).unwrap() > 0.05);

    let center = base.render().unwrap();
    let center_l = center.channel_rms(0).unwrap();
    let center_r = center.channel_rms(1).unwrap();
    assert!((center_l - center_r).abs() < 1e-4);
    assert!(center.channel_rms(2).is_none());

    let mono_left = base
        .clone()
        .with_channels(1)
        .with_pan(-1.0)
        .render()
        .unwrap();
    let mono_right = base.with_channels(1).with_pan(1.0).render().unwrap();
    assert_eq!(mono_left.samples.len(), mono_left.frames);
    assert_eq!(mono_left.samples, mono_right.samples);
    assert!(mono_left.rms() > 0.1);
}

#[test]
fn noise_is_seeded_deterministically_and_varies_by_seed() {
    let first = ProceduralSynth::explosion(1).render().unwrap();
    let repeat = ProceduralSynth::explosion(1).render().unwrap();
    assert_eq!(first.samples, repeat.samples);

    let other = ProceduralSynth::explosion(2).render().unwrap();
    assert_eq!(first.frames, other.frames);
    assert_ne!(first.samples, other.samples);
    assert!(first.rms() > 0.01);
    assert!(other.rms() > 0.01);
    for (a, b) in first.samples.iter().zip(other.samples.iter()) {
        assert!(a.is_finite());
        assert!(b.is_finite());
        assert!(a.abs() <= 1.0);
        assert!(b.abs() <= 1.0);
    }
}

#[test]
fn presets_render_real_audio_and_soft_limit_bounds_gain() {
    let presets = [
        ("laser", ProceduralSynth::laser(7)),
        ("explosion", ProceduralSynth::explosion(7)),
        ("pickup", ProceduralSynth::pickup(7)),
        ("ui_blip", ProceduralSynth::ui_blip(7)),
    ];
    for (name, synth) in presets {
        let clip = synth.render().unwrap();
        assert_eq!(clip.frames, synth.frame_count().unwrap());
        assert!(clip.rms() > 0.01, "{name} should be audible");
        assert!(clip.peak() <= 1.0, "{name} peak bounded");
        assert!(clip.samples.iter().all(|s| s.is_finite()));
        assert!(clip.samples.iter().all(|s| s.abs() <= 1.0));
    }

    let loud = ProceduralSynth::new(SynthWaveform::Square, 100.0, 100.0, 100)
        .with_envelope(flat_envelope())
        .with_gain(2.0)
        .with_channels(1)
        .with_sample_rate(8_000)
        .render()
        .unwrap();
    assert!(loud.peak() <= 1.0);
    assert!(loud.peak() > 0.95);
    assert!(loud.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn invalid_synth_parameters_return_errors() {
    let valid = ProceduralSynth::new(SynthWaveform::Sine, 440.0, 440.0, 100);
    assert!(valid.validate().is_ok());

    let cases = [
        valid.clone().with_sweep(f32::NAN, 440.0),
        valid.clone().with_sweep(440.0, f32::INFINITY),
        valid.clone().with_sweep(0.0, 440.0),
        valid.clone().with_sweep(440.0, 30_000.0),
        valid.clone().with_pitch(0.0),
        valid.clone().with_pitch(f32::NAN),
        valid.clone().with_pitch(32.0),
        valid.clone().with_gain(-0.1),
        valid.clone().with_gain(2.5),
        valid.clone().with_gain(f32::NAN),
        valid.clone().with_pan(-1.5),
        valid.clone().with_pan(f32::NAN),
        valid.clone().with_duration_ms(0),
        valid.clone().with_duration_ms(60_001),
        valid.clone().with_sample_rate(4_000),
        valid.clone().with_sample_rate(200_000),
        valid.clone().with_channels(0),
        valid.clone().with_channels(3),
        valid
            .clone()
            .with_envelope(AdsrEnvelope::new(-1.0, 0.0, 0.5, 0.0)),
        valid
            .clone()
            .with_envelope(AdsrEnvelope::new(f32::NAN, 0.0, 0.5, 0.0)),
        valid
            .clone()
            .with_envelope(AdsrEnvelope::new(0.0, 0.0, 1.5, 0.0)),
        valid
            .clone()
            .with_envelope(AdsrEnvelope::new(0.0, 0.0, 0.5, f32::INFINITY)),
    ];
    for bad in cases {
        assert!(matches!(bad.render(), Err(AudioError::InvalidParameter(_))));
    }
    assert_eq!(valid.envelope, AdsrEnvelope::default());
}

#[test]
fn clip_wav_encoding_matches_header_parser_and_is_deterministic() {
    let synth = ProceduralSynth::laser(3);
    let clip: SynthesizedClip = synth.render().unwrap();
    let bytes = clip.to_wav_bytes();
    assert_eq!(bytes.len(), 44 + clip.samples.len() * 2);
    let info = parse_wav_header(&bytes).unwrap();
    assert_eq!(info.format, WavFormat::Pcm);
    assert_eq!(info.channels, 2);
    assert_eq!(info.sample_rate, clip.sample_rate);
    assert_eq!(info.bits_per_sample, 16);
    assert_eq!(info.block_align, 4);
    assert_eq!(info.frame_count, clip.frames as u64);
    assert_eq!(info.data_len, clip.samples.len() * 2);
    let pcm = wav_pcm_bytes(&bytes, &info).unwrap();
    assert_eq!(pcm.len(), clip.samples.len() * 2);
    assert_eq!(bytes, clip.to_wav_bytes());

    let mono = synth.with_channels(1).render().unwrap();
    let mono_bytes = mono.to_wav_bytes();
    let mono_info = parse_wav_header(&mono_bytes).unwrap();
    assert_eq!(mono_info.channels, 1);
    assert_eq!(mono_info.block_align, 2);
    assert_eq!(mono_info.frame_count, mono.frames as u64);
}

#[test]
fn synthesized_clip_routes_through_bus_graph_deterministically() {
    let graph = AudioBusGraph::with_default_buses();
    let synth = ProceduralSynth::pickup(11);
    let clip = synth.render().unwrap();

    let routed = clip.route_through(&graph, "sfx").unwrap();
    assert_eq!(routed.channels, 2);
    assert_eq!(routed.frames, clip.frames);
    assert_eq!(routed.samples.len(), clip.samples.len());
    for (out, dry) in routed.samples.iter().zip(clip.samples.iter()) {
        assert_close(*out, dry * 0.9, 1e-5, "sfx bus gain");
    }
    let routed_again = synth.render_and_route(&graph, "sfx").unwrap();
    assert_eq!(routed, routed_again);

    let mut muted = graph.clone();
    muted.set_mute("sfx", true).unwrap();
    let silent = clip.route_through(&muted, "sfx").unwrap();
    assert!(silent.samples.iter().all(|&s| s == 0.0));

    let mono = with_flat_mono(&synth);
    let mono_clip = mono.render().unwrap();
    let mono_routed = mono_clip.route_through(&graph, "sfx").unwrap();
    assert_eq!(mono_routed.channels, 2);
    assert_eq!(mono_routed.samples.len(), mono_clip.frames * 2);
    for pair in mono_routed.samples.as_chunks::<2>().0 {
        assert_eq!(pair[0].to_bits(), pair[1].to_bits());
    }

    assert!(matches!(
        clip.route_through(&graph, "ghost"),
        Err(AudioBusGraphError::UnknownBus(_))
    ));
    assert!(matches!(
        synth.render_and_route(&graph, "ghost"),
        Err(AudioError::InvalidParameter(_))
    ));
}

fn with_flat_mono(synth: &ProceduralSynth) -> ProceduralSynth {
    let mut mono = synth.clone().with_channels(1);
    mono.envelope = flat_envelope();
    mono
}

#[test]
fn aux_send_adds_wet_signal_while_preserving_dry_routed_clip() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 1.0).unwrap();
    graph.add_bus("sfx", 1.0).unwrap();
    graph.add_bus("reverb", 0.5).unwrap();
    graph.set_parent("sfx", Some("master")).unwrap();
    graph.set_parent("reverb", Some("master")).unwrap();

    let synth = ProceduralSynth::ui_blip(5);
    let clip = synth.render().unwrap();
    let dry = clip.route_through(&graph, "sfx").unwrap();
    for (out, orig) in dry.samples.iter().zip(clip.samples.iter()) {
        assert_close(*out, *orig, 1e-6, "dry route unity");
    }

    graph.add_send("sfx", "reverb", 0.25).unwrap();
    let wet = synth.render_and_route(&graph, "sfx").unwrap();
    assert_eq!(wet.frames, clip.frames);
    for (out, orig) in wet.samples.iter().zip(clip.samples.iter()) {
        assert_close(*out, orig * 1.125, 1e-5, "dry plus send");
    }
    assert!(wet.peak() > dry.peak());
    assert!(wet.samples.iter().all(|s| s.is_finite()));
    assert!(dry.rms() > 0.01);
    assert!(wet.rms() > dry.rms());
}

fn build_compiled_mix_graph() -> AudioBusGraph {
    let mut graph = AudioBusGraph::new();
    for (id, gain) in [
        ("master", 1.0),
        ("bgm", 0.7),
        ("sfx", 0.9),
        ("ui", 0.8),
        ("sub", 0.5),
        ("reverb", 0.6),
    ] {
        graph.add_bus(id, gain).unwrap();
    }
    graph.set_parent("bgm", Some("master")).unwrap();
    graph.set_parent("sfx", Some("sub")).unwrap();
    graph.set_parent("sub", Some("master")).unwrap();
    graph.set_parent("ui", Some("master")).unwrap();
    graph.set_parent("reverb", Some("master")).unwrap();
    graph.add_send("sfx", "reverb", 0.25).unwrap();
    graph.add_send("reverb", "sfx", 0.2).unwrap();
    graph.add_send("sub", "ui", 0.15).unwrap();
    graph.set_mute("bgm", true).unwrap();
    graph.set_solo("sfx", true).unwrap();
    graph.set_solo("reverb", true).unwrap();
    graph
}

#[test]
fn compiled_stereo_mix_matches_per_frame_mix_bit_for_bit() {
    let graph = build_compiled_mix_graph();
    let frame_count = 4096usize;
    let frames: Vec<[f32; 2]> = (0..frame_count)
        .map(|i| {
            let t = i as f32;
            let left = ((t * 0.013).fract() - 0.5) * 1.2;
            let right = (((t * 0.029) + 0.25).fract() - 0.5) * 1.2;
            [left, right]
        })
        .collect();

    let batched = graph.mix_source_stereo("sfx", &frames).unwrap();
    assert_eq!(batched.len(), frame_count);

    let repeated = graph.mix_source_stereo("sfx", &frames).unwrap();
    assert_eq!(repeated.len(), batched.len());
    for (i, (a, b)) in batched.iter().zip(repeated.iter()).enumerate() {
        assert_eq!(a[0].to_bits(), b[0].to_bits(), "repeat left frame {i}");
        assert_eq!(a[1].to_bits(), b[1].to_bits(), "repeat right frame {i}");
    }

    for (i, frame) in frames.iter().enumerate() {
        let single = graph.mix_source("sfx", *frame).unwrap();
        let wave = batched[i];
        assert_eq!(wave[0].to_bits(), single[0].to_bits(), "source left {i}");
        assert_eq!(wave[1].to_bits(), single[1].to_bits(), "source right {i}");

        let mut inputs = BTreeMap::new();
        inputs.insert("sfx".to_owned(), *frame);
        let mixed = graph.mix_channels(&inputs).unwrap();
        let master = mixed["master"];
        assert_eq!(wave[0].to_bits(), master[0].to_bits(), "channels left {i}");
        assert_eq!(wave[1].to_bits(), master[1].to_bits(), "channels right {i}");
    }

    let mut bad_frames = frames[..4].to_vec();
    bad_frames[2][1] = f32::NAN;
    assert!(matches!(
        graph.mix_source_stereo("sfx", &bad_frames),
        Err(AudioBusGraphError::NonFiniteInput { bus }) if bus == "sfx"
    ));
    assert!(matches!(
        graph.mix_source_stereo("ghost", &frames[..1]),
        Err(AudioBusGraphError::UnknownBus(bus)) if bus == "ghost"
    ));
}

fn clean_synth_mixer() -> SoftwareMixerBackend {
    let mut mixer = SoftwareMixerBackend::new(44_100).with_max_voices(8);
    mixer.set_bus_gain(AudioBus::Master, 1.0);
    mixer.set_bus_gain(AudioBus::Sfx, 1.0);
    mixer.set_bus_reverb_send(AudioBus::Sfx, 0.0);
    mixer.set_sidechain_enabled(false);
    mixer
}

fn synth_sfx_cue(asset_id: &str) -> AudioPlayRequest {
    AudioPlayRequest {
        cue_id: "sfx.test".to_owned(),
        asset_id: asset_id.to_owned(),
        bus: AudioBus::Sfx,
        gain: 1.0,
        pan: 0.0,
        pitch: 1.0,
        looping: false,
        now_ms: 0,
        tick: None,
        world_pos: None,
    }
}

fn interleaved_rms(samples: &[f32]) -> f32 {
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

#[test]
fn mixer_registers_and_plays_stereo_synthesized_clip_deterministically() {
    let synth = ProceduralSynth::laser(9);
    let clip = synth.render().unwrap();
    assert_eq!(clip.channels, 2);
    assert_eq!(clip.samples.len(), clip.frames * 2);

    let mut first = clean_synth_mixer();
    first
        .register_synthesized_clip("sfx.laser", &synth)
        .unwrap();
    assert!(first.has_asset("sfx.laser"));
    let mut second = clean_synth_mixer();
    second
        .register_synthesized_clip("sfx.laser", &synth)
        .unwrap();
    assert!(second.has_asset("sfx.laser"));

    first.play_sfx(&synth_sfx_cue("sfx.laser")).unwrap();
    second.play_sfx(&synth_sfx_cue("sfx.laser")).unwrap();
    assert_eq!(first.active_voice_count(), 1);

    let mut out_first = vec![0.0_f32; clip.frames * 2];
    let mut out_second = vec![0.0_f32; clip.frames * 2];
    first.render_frames(&mut out_first);
    second.render_frames(&mut out_second);
    assert_eq!(out_first.len(), clip.frames * 2);
    assert!(out_first.iter().any(|&sample| sample != 0.0));
    for (i, (a, b)) in out_first.iter().zip(out_second.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "deterministic sample {i}");
    }
    let mut tail = [0.0_f32; 2];
    first.render_frames(&mut tail);
    assert_eq!(first.active_voice_count(), 0);
    assert_eq!(tail, [0.0, 0.0]);

    let center_gain = std::f32::consts::FRAC_1_SQRT_2;
    let rms = interleaved_rms(&out_first);
    let expected_rms = clip.rms() * center_gain;
    assert!(
        (rms - expected_rms).abs() <= expected_rms * 0.05 + 1e-4,
        "rms {rms} vs expected {expected_rms}"
    );
    let peak = out_first.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    let expected_peak = clip.peak() * center_gain;
    assert!(
        (peak - expected_peak).abs() <= expected_peak * 0.05 + 1e-4,
        "peak {peak} vs expected {expected_peak}"
    );
    for pair in out_first.as_chunks::<2>().0 {
        assert!(
            (pair[0] - pair[1]).abs() <= 1e-5,
            "center pan should keep channels balanced"
        );
    }

    assert!(matches!(
        first.register_synthesized_clip("", &synth),
        Err(AudioError::InvalidParameter(_))
    ));
    assert!(matches!(
        first.register_synthesized_clip("  ", &synth),
        Err(AudioError::InvalidParameter(_))
    ));
    let invalid = synth.clone().with_gain(f32::NAN);
    assert!(matches!(
        first.register_synthesized_clip("invalid", &invalid),
        Err(AudioError::InvalidParameter(_))
    ));
    assert!(!first.has_asset("invalid"));
}

#[test]
fn mixer_registers_and_plays_mono_synthesized_clip() {
    let synth = ProceduralSynth::laser(9).with_channels(1);
    let clip = synth.render().unwrap();
    assert_eq!(clip.channels, 1);
    assert_eq!(clip.samples.len(), clip.frames);

    let mut mixer = clean_synth_mixer();
    mixer
        .register_synthesized_clip("mono.laser", &synth)
        .unwrap();
    assert!(mixer.has_asset("mono.laser"));
    mixer.play_sfx(&synth_sfx_cue("mono.laser")).unwrap();

    let mut out = vec![0.0_f32; clip.frames * 2];
    mixer.render_frames(&mut out);
    assert!(out.iter().any(|&sample| sample != 0.0));
    for pair in out.as_chunks::<2>().0 {
        assert!(
            (pair[0] - pair[1]).abs() <= 1e-5,
            "mono clip must be duplicated to both stereo channels"
        );
    }
    let center_gain = std::f32::consts::FRAC_1_SQRT_2;
    let rms = interleaved_rms(&out);
    let expected_rms = clip.rms() * center_gain;
    assert!(
        (rms - expected_rms).abs() <= expected_rms * 0.05 + 1e-4,
        "mono rms {rms} vs expected {expected_rms}"
    );
}

fn pan_left_cue(asset_id: &str, looping: bool) -> AudioPlayRequest {
    let mut cue = synth_sfx_cue(asset_id);
    cue.pan = -1.0;
    cue.looping = looping;
    cue
}

fn master_gain_graph(master_gain: f32) -> AudioBusGraph {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", master_gain).unwrap();
    graph.add_bus("sfx", 1.0).unwrap();
    graph.add_bus("bgm", 0.7).unwrap();
    graph.add_bus("ui", 0.8).unwrap();
    graph.set_parent("sfx", Some("master")).unwrap();
    graph.set_parent("bgm", Some("master")).unwrap();
    graph.set_parent("ui", Some("master")).unwrap();
    graph
}

#[test]
fn set_bus_graph_applies_custom_gains_routes_and_sends_live() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 1.0).unwrap();
    graph.add_bus("sfx", 0.4).unwrap();
    graph.add_bus("aux", 0.5).unwrap();
    graph.set_parent("sfx", Some("master")).unwrap();
    graph.set_parent("aux", Some("master")).unwrap();
    graph.add_send("sfx", "aux", 0.25).unwrap();

    let mut live = clean_synth_mixer();
    live.set_bus_gain(AudioBus::Sfx, 0.9);
    live.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    live.play_sfx(&pan_left_cue("tone", false)).unwrap();
    live.set_bus_graph(Some(graph.clone())).unwrap();
    assert!(live.has_bus_graph());
    assert_eq!(live.live_bus_count(), 3);
    assert_eq!(live.bus_graph(), Some(&graph));
    let live_out = live.render_stereo(1);

    // Graph node gain (0.4), aux gain (0.5), and send (0.25) produce 0.4 + 0.4*0.25*0.5 = 0.45.
    let expected = graph.mix_source("sfx", [0.2, 0.0]).unwrap();
    assert_close(expected[0], 0.09, 1e-6, "graph source expectation");
    assert_close(live_out[0], expected[0], 1e-6, "live graph left");
    assert_close(live_out[1], expected[1], 1e-6, "live graph right");

    // Scalar bus gain is superseded by the live graph node gain.
    let mut scalar = clean_synth_mixer();
    scalar.set_bus_gain(AudioBus::Sfx, 0.9);
    scalar.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    scalar.play_sfx(&pan_left_cue("tone", false)).unwrap();
    let scalar_out = scalar.render_stereo(1);
    assert_close(scalar_out[0], 0.18, 1e-6, "scalar default gain");
    assert!((live_out[0] - scalar_out[0]).abs() > 1e-4);

    // Identical configuration renders bit-identically.
    let mut repeat = clean_synth_mixer();
    repeat.set_bus_gain(AudioBus::Sfx, 0.9);
    repeat.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    repeat.play_sfx(&pan_left_cue("tone", false)).unwrap();
    repeat.set_bus_graph(Some(graph)).unwrap();
    let repeat_out = repeat.render_stereo(1);
    assert_eq!(live_out[0].to_bits(), repeat_out[0].to_bits());
    assert_eq!(live_out[1].to_bits(), repeat_out[1].to_bits());
}

#[test]
fn set_bus_graph_master_gain_halves_output_and_invalid_graphs_preserve_state() {
    let mut full = clean_synth_mixer();
    full.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    full.play_sfx(&pan_left_cue("tone", true)).unwrap();
    full.set_bus_graph(Some(master_gain_graph(1.0))).unwrap();
    let out_full = full.render_stereo(64);

    let mut half = clean_synth_mixer();
    half.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    half.play_sfx(&pan_left_cue("tone", true)).unwrap();
    half.set_bus_graph(Some(master_gain_graph(0.5))).unwrap();
    let out_half = half.render_stereo(64);

    assert!(out_full[0].abs() > 0.05);
    for (i, (a, b)) in out_full.iter().zip(out_half.iter()).enumerate() {
        assert_close(*b, *a * 0.5, 1e-5, &format!("master gain half sample {i}"));
        assert!(a.is_finite() && b.is_finite());
    }

    // Invalid graphs return errors and leave the installed graph unchanged.
    let previous = master_gain_graph(1.0);
    let before = full.bus_graph().cloned();
    assert_eq!(before.as_ref(), Some(&previous));

    let empty = AudioBusGraph::new();
    assert!(matches!(
        full.set_bus_graph(Some(empty)),
        Err(AudioBusGraphError::MissingMaster)
    ));

    let mut two_roots = AudioBusGraph::new();
    two_roots.add_bus("left", 1.0).unwrap();
    two_roots.add_bus("right", 1.0).unwrap();
    assert!(matches!(
        full.set_bus_graph(Some(two_roots)),
        Err(AudioBusGraphError::MissingMaster)
    ));

    let mut cycle_map = BTreeMap::new();
    let mut a = AudioBusNode::new(1.0);
    a.parent = Some("b".to_owned());
    let mut b = AudioBusNode::new(1.0);
    b.parent = Some("a".to_owned());
    cycle_map.insert("master".to_owned(), AudioBusNode::new(1.0));
    cycle_map.insert("a".to_owned(), a);
    cycle_map.insert("b".to_owned(), b);
    let cyclic = AudioBusGraph::from_buses(cycle_map);
    assert!(matches!(
        full.set_bus_graph(Some(cyclic)),
        Err(AudioBusGraphError::ParentCycle(_))
    ));

    assert_eq!(full.bus_graph(), Some(&previous));
    assert_eq!(full.live_bus_count(), 4);
    let after_failure = full.render_stereo(16);
    let mut control = clean_synth_mixer();
    control.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    control.play_sfx(&pan_left_cue("tone", true)).unwrap();
    control.set_bus_graph(Some(previous)).unwrap();
    let control_out = control.render_stereo(16);
    for (i, (a, b)) in after_failure.iter().zip(control_out.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "preserved graph sample {i}");
    }

    // Clearing restores default behavior bit-identically to a fresh mixer.
    let mut cleared = clean_synth_mixer();
    cleared
        .set_bus_graph(Some(master_gain_graph(0.25)))
        .unwrap();
    cleared.set_bus_graph(None).unwrap();
    assert!(!cleared.has_bus_graph());
    assert!(cleared.bus_graph().is_none());
    assert_eq!(cleared.live_bus_count(), 0);
    cleared.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    cleared.play_sfx(&pan_left_cue("tone", true)).unwrap();
    let cleared_out = cleared.render_stereo(32);

    let mut fresh = clean_synth_mixer();
    fresh.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    fresh.play_sfx(&pan_left_cue("tone", true)).unwrap();
    let fresh_out = fresh.render_stereo(32);
    for (i, (a, b)) in cleared_out.iter().zip(fresh_out.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "restored default sample {i}");
    }
}

#[test]
fn live_bus_graph_renders_4096_frames_deterministically_against_manual_expectation() {
    let graph = build_compiled_mix_graph();
    let mut first = clean_synth_mixer();
    first.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    first.play_sfx(&pan_left_cue("tone", true)).unwrap();
    first.set_bus_graph(Some(graph.clone())).unwrap();
    let out_first = first.render_stereo(4096);
    assert_eq!(out_first.len(), 8192);

    let mut second = clean_synth_mixer();
    second.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    second.play_sfx(&pan_left_cue("tone", true)).unwrap();
    second.set_bus_graph(Some(graph.clone())).unwrap();
    let out_second = second.render_stereo(4096);
    for (i, (a, b)) in out_first.iter().zip(out_second.iter()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "deterministic frame sample {i}");
        assert!(a.is_finite() && a.abs() <= 1.0);
    }

    let expected = graph.mix_source("sfx", [0.2, 0.0]).unwrap();
    let expected_l = aetheria_audio::soft_limit(expected[0]);
    let expected_r = aetheria_audio::soft_limit(expected[1]);
    for (frame, pair) in out_first.as_chunks::<2>().0.iter().enumerate() {
        assert_close(pair[0], expected_l, 1e-6, &format!("frame {frame} left"));
        assert_close(pair[1], expected_r, 1e-6, &format!("frame {frame} right"));
    }
}

#[test]
fn live_bus_graph_without_standard_buses_omits_those_inputs() {
    let mut graph = AudioBusGraph::new();
    graph.add_bus("master", 0.5).unwrap();

    let mut mixer = clean_synth_mixer();
    mixer.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    mixer.play_sfx(&pan_left_cue("tone", false)).unwrap();
    mixer.set_bus_graph(Some(graph.clone())).unwrap();
    let out = mixer.render_stereo(1);
    assert_eq!(out, [0.0, 0.0]);

    // Direct master-bus voices feed the graph master bus even without a `bgm`/`sfx`/`ui` bus.
    let mut direct = clean_synth_mixer();
    direct.register_stereo_pcm("tone", 44_100, vec![0.2, 0.0]);
    let mut cue = pan_left_cue("tone", false);
    cue.bus = AudioBus::Master;
    direct.play_sfx(&cue).unwrap();
    direct.set_bus_graph(Some(graph)).unwrap();
    let direct_out = direct.render_stereo(1);
    assert_close(direct_out[0], 0.1, 1e-6, "direct master through graph");
    assert_close(direct_out[1], 0.0, 1e-6, "direct master right silence");
}
