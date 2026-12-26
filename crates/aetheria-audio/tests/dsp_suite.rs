//! Integration tests for deterministic DSP primitives, 4-layer beat-quantized adaptive
//! music controller, and stereo `f32` [`SoftwareMixerBackend`].

use aetheria_audio::{
    AdaptiveMusicConfig, AdaptiveMusicController, AudioBackend, AudioBus, AudioError,
    AudioPlayRequest, BiquadFilter, BiquadFilterKind, LayeringMode, MusicIntensity,
    SchroederReverb, SidechainDucker, SoftwareMixerBackend, StereoBiquadFilter, soft_limit,
};
use aetheria_math::sin_f32;
use core::f32::consts::PI;

fn build_pcm16_wav(channels: u16, sample_rate: u32, interleaved_f32: &[f32]) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(interleaved_f32.len() * 2);
    for &s in interleaved_f32 {
        let q = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        pcm.extend_from_slice(&q.to_le_bytes());
    }
    build_raw_wav(1, channels, sample_rate, 16, &pcm)
}

fn build_f32_wav(channels: u16, sample_rate: u32, interleaved_f32: &[f32]) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(interleaved_f32.len() * 4);
    for &s in interleaved_f32 {
        pcm.extend_from_slice(&s.to_le_bytes());
    }
    build_raw_wav(3, channels, sample_rate, 32, &pcm)
}

fn build_raw_wav(
    format_tag: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    pcm_data: &[u8],
) -> Vec<u8> {
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);

    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");
    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&16u32.to_le_bytes());
    body.extend_from_slice(&format_tag.to_le_bytes());
    body.extend_from_slice(&channels.to_le_bytes());
    body.extend_from_slice(&sample_rate.to_le_bytes());
    body.extend_from_slice(&byte_rate.to_le_bytes());
    body.extend_from_slice(&block_align.to_le_bytes());
    body.extend_from_slice(&bits_per_sample.to_le_bytes());
    body.extend_from_slice(b"data");
    body.extend_from_slice(&(pcm_data.len() as u32).to_le_bytes());
    body.extend_from_slice(pcm_data);

    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn sine_mono(sample_rate: f32, freq_hz: f32, frames: usize, amp: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| amp * sin_f32(2.0 * PI * freq_hz * (i as f32) / sample_rate))
        .collect()
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

#[test]
fn biquad_low_pass_and_high_pass_responses_are_accurate_and_deterministic() {
    let sr = 48_000.0;
    let frames = 4_800;
    let low_tone = sine_mono(sr, 200.0, frames, 0.8);
    let high_tone = sine_mono(sr, 8_000.0, frames, 0.8);

    // Low-pass at 800 Hz passes 200 Hz and strongly attenuates 8 kHz.
    let mut lp_low = BiquadFilter::low_pass(sr, 800.0, core::f32::consts::FRAC_1_SQRT_2);
    let mut lp_high = BiquadFilter::low_pass(sr, 800.0, core::f32::consts::FRAC_1_SQRT_2);
    assert_eq!(lp_low.kind(), BiquadFilterKind::LowPass);

    let mut out_low = low_tone.clone();
    let mut out_high = high_tone.clone();
    lp_low.process_block(&mut out_low);
    lp_high.process_block(&mut out_high);
    assert!(rms(&out_low[1000..]) > 0.5);
    assert!(rms(&out_high[1000..]) < 0.02);

    // High-pass at 2000 Hz attenuates 200 Hz and passes 8 kHz.
    let mut hp_low = BiquadFilter::high_pass(sr, 2_000.0, core::f32::consts::FRAC_1_SQRT_2);
    let mut hp_high = BiquadFilter::high_pass(sr, 2_000.0, core::f32::consts::FRAC_1_SQRT_2);
    assert_eq!(hp_low.kind(), BiquadFilterKind::HighPass);

    let mut hp_out_low = low_tone;
    let mut hp_out_high = high_tone;
    hp_low.process_block(&mut hp_out_low);
    hp_high.process_block(&mut hp_out_high);
    assert!(rms(&hp_out_low[1000..]) < 0.02);
    assert!(rms(&hp_out_high[1000..]) > 0.5);

    // Bit-exact stereo repeatability.
    let mut s1 = StereoBiquadFilter::low_pass(sr, 650.0, 0.707);
    let mut s2 = StereoBiquadFilter::low_pass(sr, 650.0, 0.707);
    for i in 0..256 {
        let x = sin_f32(i as f32 * 0.13);
        let (l1, r1) = s1.process_stereo(x, -x);
        let (l2, r2) = s2.process_stereo(x, -x);
        assert_eq!(l1.to_bits(), l2.to_bits());
        assert_eq!(r1.to_bits(), r2.to_bits());
    }

    // Soft limiter keeps extreme/non-finite inputs bounded in [-1, 1].
    assert_eq!(soft_limit(f32::NAN), 0.0);
    assert!(soft_limit(10.0) <= 1.0 && soft_limit(10.0) > 0.9);
    assert!(soft_limit(-10.0) >= -1.0 && soft_limit(-10.0) < -0.9);
}

#[test]
fn schroeder_reverb_produces_decaying_stereo_tail_and_is_deterministic() {
    let mut r1 = SchroederReverb::new(44_100.0);
    r1.set_params(0.82, 0.25, 0.45);
    let mut r2 = r1.clone();

    let mut wet_tail_l = Vec::new();
    let mut wet_tail_r = Vec::new();
    for i in 0..8_000 {
        let impulse = if i == 0 { 1.0 } else { 0.0 };
        let (l1, rr1) = r1.process_send(impulse, impulse);
        let (l2, rr2) = r2.process_send(impulse, impulse);
        assert_eq!(l1.to_bits(), l2.to_bits());
        assert_eq!(rr1.to_bits(), rr2.to_bits());
        assert!(l1.is_finite() && rr1.is_finite());
        wet_tail_l.push(l1);
        wet_tail_r.push(rr1);
    }

    let energy_early = rms(&wet_tail_l[1_000..4_000]);
    let energy_late = rms(&wet_tail_l[5_000..8_000]);
    assert!(
        energy_early > 0.005,
        "expected audible reverb tail, got {energy_early}"
    );
    assert!(
        energy_late < energy_early,
        "reverb tail should decay over time"
    );
    assert_ne!(
        wet_tail_l[1_200..2_000],
        wet_tail_r[1_200..2_000],
        "stereo spread should decorrelate L/R reverb tails"
    );
}

#[test]
fn sidechain_ducker_attenuates_on_loud_key_and_releases_on_silence() {
    let mut ducker = SidechainDucker::new(48_000.0);
    ducker.set_params(0.1, 0.6, 5.0, 120.0);

    let mut min_gain = 1.0f32;
    for _ in 0..1_200 {
        let g = ducker.process_gain(0.9, 0.9);
        min_gain = min_gain.min(g);
    }
    assert!(min_gain < 0.6, "expected strong ducking, got {min_gain}");

    for _ in 0..24_000 {
        let _ = ducker.process_gain(0.0, 0.0);
    }
    assert!(
        ducker.current_gain() > 0.98,
        "expected ducker release back near unity, got {}",
        ducker.current_gain()
    );
}

#[test]
fn adaptive_music_quantizes_crossfades_to_beat_boundaries() {
    let cfg = AdaptiveMusicConfig {
        bpm: 120.0,
        beats_per_bar: 4,
        crossfade_beats: 1,
        sample_rate: 48_000, // 24,000 frames per beat
    };
    let mut ctrl = AdaptiveMusicController::new(cfg);
    assert_eq!(ctrl.frames_per_beat(), 24_000);
    assert_eq!(ctrl.active_intensity(), MusicIntensity::Explore);
    assert_eq!(ctrl.layer_gains(), [1.0, 0.0, 0.0, 0.0]);

    // Move mid-beat and queue Combat transition.
    ctrl.advance_frames(10_000);
    ctrl.set_target_intensity(MusicIntensity::Combat);
    assert_eq!(ctrl.pending_intensity(), Some(MusicIntensity::Combat));

    // Before the beat boundary (frame 20,000 < 24,000), gains must remain untouched.
    let mid = ctrl.advance_frames(10_000);
    assert_eq!(mid, [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(ctrl.active_intensity(), MusicIntensity::Explore);

    // Advance onto beat boundary + half crossfade (frame 36,000).
    let ramping = ctrl.advance_frames(16_000);
    assert_eq!(ctrl.active_intensity(), MusicIntensity::Combat);
    assert!(ctrl.is_crossfading());
    assert!(ramping[1] > 0.5 && ramping[1] < 0.9);
    assert!(ramping[2] > 0.5 && ramping[2] < 0.9);
    assert_eq!(ramping[3], 0.0);

    // Complete crossfade (frame 48,000).
    let settled = ctrl.advance_frames(12_000);
    assert!(!ctrl.is_crossfading());
    assert_eq!(settled, [1.0, 1.0, 1.0, 0.0]);

    // Switch to Exclusive mode and verify only Boss layer stays audible after beat-quantized fade.
    ctrl.set_layering_mode(LayeringMode::Exclusive);
    ctrl.set_target_intensity(MusicIntensity::Boss);
    let boss_gains = ctrl.advance_frames(48_000);
    assert_eq!(boss_gains, [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn software_mixer_decodes_wav_pans_ducks_muffles_and_renders_deterministically() {
    let sr = 48_000u32;
    let tone_8k = sine_mono(sr as f32, 8_000.0, 12_000, 0.7);
    let tone_300 = sine_mono(sr as f32, 300.0, 24_000, 0.6);
    let loud_sfx = sine_mono(sr as f32, 500.0, 8_000, 0.95);

    let wav_hi = build_pcm16_wav(1, sr, &tone_8k);
    let wav_bgm = build_f32_wav(1, sr, &tone_300);
    let wav_sfx = build_pcm16_wav(1, sr, &loud_sfx);

    let mut mixer = SoftwareMixerBackend::new(sr);
    mixer.set_reverb_params(0.7, 0.3, 0.0);
    mixer.load_asset("hi", &wav_hi).expect("load pcm16");
    mixer.load_asset("bgm", &wav_bgm).expect("load f32 wav");
    mixer.load_asset("sfx", &wav_sfx).expect("load sfx");
    assert!(matches!(
        mixer.play_sfx(&AudioPlayRequest {
            cue_id: "x".to_string(),
            asset_id: "missing".to_string(),
            bus: AudioBus::Sfx,
            gain: 1.0,
            pitch: 1.0,
            pan: 0.0,
            looping: false,
            now_ms: 0,
            tick: None,
            world_pos: None,
        }),
        Err(AudioError::UnknownAsset(_))
    ));

    // Verify constant-power panning hard right puts energy strongly on R channel.
    let mut pan_mixer = mixer.clone();
    pan_mixer.set_sidechain_enabled(false);
    pan_mixer
        .play_sfx(&AudioPlayRequest {
            cue_id: "pan_r".to_string(),
            asset_id: "sfx".to_string(),
            bus: AudioBus::Ui,
            gain: 0.8,
            pitch: 1.0,
            pan: 1.0,
            looping: false,
            now_ms: 0,
            tick: None,
            world_pos: None,
        })
        .expect("play pan_r");
    let pan_buf = pan_mixer.render_stereo(1_024);
    let l_samples: Vec<f32> = pan_buf.as_chunks::<2>().0.iter().map(|c| c[0]).collect();
    let r_samples: Vec<f32> = pan_buf.as_chunks::<2>().0.iter().map(|c| c[1]).collect();
    assert!(rms(&r_samples) > rms(&l_samples) * 10.0);

    // Compare high-frequency energy before and after master low-pass pause muffle.
    let mut m_dry = mixer.clone();
    m_dry.set_sidechain_enabled(false);
    let mut m_muf = mixer.clone();
    m_muf.set_sidechain_enabled(false);
    m_muf.set_master_low_pass(Some(650.0));
    let req_hi = AudioPlayRequest {
        cue_id: "hi".to_string(),
        asset_id: "hi".to_string(),
        bus: AudioBus::Ui,
        gain: 0.9,
        pitch: 1.0,
        pan: 0.0,
        looping: false,
        now_ms: 0,
        tick: None,
        world_pos: None,
    };
    m_dry.play_sfx(&req_hi).expect("play dry");
    m_muf.play_sfx(&req_hi).expect("play muffled");
    let buf_dry = m_dry.render_stereo(4_096);
    let buf_muf = m_muf.render_stereo(4_096);
    assert!(
        rms(&buf_muf[2_000..]) < rms(&buf_dry[2_000..]) * 0.08,
        "pause low-pass must strongly attenuate 8 kHz tone"
    );

    // Verify SFX triggers BGM sidechain ducking.
    let mut m_duck = mixer.clone();
    m_duck.set_bgm("bgm", 0).expect("set bgm");
    m_duck
        .play_sfx(&AudioPlayRequest {
            cue_id: "boom".to_string(),
            asset_id: "sfx".to_string(),
            bus: AudioBus::Sfx,
            gain: 1.0,
            pitch: 1.0,
            pan: 0.0,
            looping: false,
            now_ms: 0,
            tick: None,
            world_pos: None,
        })
        .expect("play sfx");
    let _ = m_duck.render_stereo(4_096);
    assert!(
        m_duck.sidechain_gain() < 0.85,
        "loud SFX must duck BGM bus, got {}",
        m_duck.sidechain_gain()
    );

    // Bit-exact deterministic rendering across two identical mixers.
    let mut m_a = mixer.clone();
    let mut m_b = mixer;
    m_a.set_reverb_params(0.75, 0.3, 0.25);
    m_b.set_reverb_params(0.75, 0.3, 0.25);
    m_a.set_bgm("bgm", 50).expect("bgm a");
    m_b.set_bgm("bgm", 50).expect("bgm b");
    m_a.play_sfx(&req_hi).expect("sfx a");
    m_b.play_sfx(&req_hi).expect("sfx b");
    let pcm_a = m_a.render_stereo(4_000);
    let pcm_b = m_b.render_stereo(4_000);
    assert_eq!(pcm_a.len(), pcm_b.len());
    for (a, b) in pcm_a.iter().zip(&pcm_b) {
        assert_eq!(a.to_bits(), b.to_bits());
    }

    // Object safety + stop_all.
    let mut boxed: Box<dyn AudioBackend> = Box::new(m_a);
    boxed.stop_all();
}

#[cfg(feature = "audio-codecs")]
#[test]
fn symphonia_audio_codecs_decode_wav_and_reject_corrupt_bytes() {
    use aetheria_audio::decode_audio_bytes;

    let sr = 44_100u32;
    let tone = sine_mono(sr as f32, 440.0, 2_048, 0.5);
    let wav = build_pcm16_wav(1, sr, &tone);

    let decoded = decode_audio_bytes(&wav, Some("wav")).expect("symphonia should decode WAV");
    assert_eq!(decoded.sample_rate, sr);
    assert_eq!(decoded.source_channels, 1);
    assert_eq!(decoded.frame_count(), 2_048);
    assert_eq!(decoded.stereo_f32.len(), 4_096);
    for pair in decoded.stereo_f32.as_chunks::<2>().0 {
        assert!((pair[0] - pair[1]).abs() < 1e-6);
        assert!(pair[0].is_finite() && pair[0].abs() <= 1.0);
    }

    let mut mixer = SoftwareMixerBackend::new(sr);
    mixer
        .register_audio_bytes("tone_symph", &wav, Some("wav"))
        .expect("mixer registers decoded symphonia bytes");
    assert!(mixer.has_asset("tone_symph"));
    mixer
        .play_sfx(&AudioPlayRequest {
            cue_id: "symph_cue".to_string(),
            asset_id: "tone_symph".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.9,
            pitch: 1.0,
            pan: 0.0,
            looping: false,
            now_ms: 0,
            tick: None,
            world_pos: None,
        })
        .expect("play symphonia-loaded asset");
    let pcm = mixer.render_stereo(1_024);
    assert!(
        rms(&pcm) > 0.05,
        "expected audible energy from symphonia asset"
    );

    assert!(decode_audio_bytes(b"", Some("wav")).is_err());
    assert!(decode_audio_bytes(b"not valid audio data at all", Some("ogg")).is_err());
}
