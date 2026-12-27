//! Integration tests for chunked ring-buffered streaming audio, WAV/Symphonia stream readers,
//! `SoftwareMixerBackend` streaming BGM mixing, and `MixerSnapshot` application.

use std::io::Cursor;

use aetheria_audio::{
    AudioBackend, AudioBus, AudioBusSnapshotBlend, AudioPlayRequest, AudioStreamSource,
    DEFAULT_RING_CAPACITY_FRAMES, MixerSnapshot, RingBufferedBgmStream, SoftwareMixerBackend,
    StreamingAudioTrack, WavChunkStreamReader,
};
use aetheria_math::sin_f32;
use core::f32::consts::PI;

fn build_pcm16_wav_with_junk(channels: u16, sample_rate: u32, interleaved_f32: &[f32]) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(interleaved_f32.len() * 2);
    for &s in interleaved_f32 {
        let q = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        pcm.extend_from_slice(&q.to_le_bytes());
    }
    build_raw_wav(1, channels, sample_rate, 16, &pcm, true)
}

fn build_pcm24_wav(channels: u16, sample_rate: u32, interleaved_f32: &[f32]) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(interleaved_f32.len() * 3);
    for &s in interleaved_f32 {
        let q = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
        let bytes = q.to_le_bytes();
        pcm.extend_from_slice(&bytes[0..3]);
    }
    build_raw_wav(1, channels, sample_rate, 24, &pcm, false)
}

fn build_f32_wav(channels: u16, sample_rate: u32, interleaved_f32: &[f32]) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(interleaved_f32.len() * 4);
    for &s in interleaved_f32 {
        pcm.extend_from_slice(&s.to_le_bytes());
    }
    build_raw_wav(3, channels, sample_rate, 32, &pcm, false)
}

fn build_raw_wav(
    format_tag: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    pcm_data: &[u8],
    include_junk: bool,
) -> Vec<u8> {
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);

    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");
    if include_junk {
        // Odd-sized auxiliary chunk to verify RIFF even-byte padding handling.
        body.extend_from_slice(b"JUNK");
        body.extend_from_slice(&3u32.to_le_bytes());
        body.extend_from_slice(b"abc\0");
    }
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
fn wav_chunk_stream_and_ring_buffer_handle_large_track_with_bounded_capacity_and_looping() {
    let sr = 44_100u32;
    let total_frames = 80_000usize; // > 65,536 frames (~1.81 s)
    let tone = sine_mono(sr as f32, 220.0, total_frames, 0.6);
    let wav = build_pcm16_wav_with_junk(1, sr, &tone);

    // Exercise RingBufferedBgmStream bounded capacity directly.
    let reader = WavChunkStreamReader::new(Cursor::new(wav.clone())).expect("valid wav stream");
    assert_eq!(reader.total_frames(), total_frames as u64);
    assert_eq!(reader.sample_rate(), sr);

    let mut ring = RingBufferedBgmStream::new(Box::new(reader), DEFAULT_RING_CAPACITY_FRAMES);
    assert_eq!(ring.capacity_frames(), DEFAULT_RING_CAPACITY_FRAMES);
    assert!(ring.capacity_frames() <= 16_384);
    assert_eq!(ring.buffered_frames(), 0);

    let added = ring.refill(8_192).expect("refill succeeds");
    assert_eq!(added, 8_192);
    assert_eq!(ring.buffered_frames(), 8_192);

    let popped = ring.pop_stereo_frames(2_048);
    assert_eq!(popped.len(), 4_096);
    assert_eq!(ring.buffered_frames(), 6_144);
    assert!(rms(&popped) > 0.25);

    // Exercise StreamingAudioTrack across > total_frames to verify seamless looping.
    let loop_reader =
        WavChunkStreamReader::new(Cursor::new(wav.clone())).expect("valid wav stream");
    let mut track =
        StreamingAudioTrack::with_default_capacity("bgm.explore", Box::new(loop_reader));
    assert!(track.capacity_frames() <= DEFAULT_RING_CAPACITY_FRAMES);
    track.set_looped(true);

    let mut all_looped = Vec::with_capacity(100_000 * 2);
    for _ in 0..50 {
        let chunk = track
            .pop_mixed_frames(2_000, sr)
            .expect("pop_mixed_frames succeeds");
        assert_eq!(chunk.len(), 4_000);
        assert!(track.buffered_frames() <= DEFAULT_RING_CAPACITY_FRAMES);
        all_looped.extend_from_slice(&chunk);
    }
    assert_eq!(all_looped.len(), 100_000 * 2);
    assert!(all_looped.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    // Audible right across the 80,000-frame wrap boundary.
    assert!(rms(&all_looped[79_000 * 2..81_000 * 2]) > 0.25);

    // Non-looped stream stops cleanly at EOF and emits silence afterward.
    let oneshot_reader = WavChunkStreamReader::new(Cursor::new(wav)).expect("valid wav stream");
    let mut oneshot = StreamingAudioTrack::new("bgm.stinger", Box::new(oneshot_reader), 8_192);
    oneshot.set_looped(false);
    let _ = oneshot
        .pop_mixed_frames(total_frames, sr)
        .expect("drain track");
    let tail = oneshot.pop_mixed_frames(1_024, sr).expect("post-eof");
    assert!(oneshot.is_eof());
    assert_eq!(rms(&tail), 0.0);
}

#[test]
fn wav_chunk_stream_supports_pcm24_f32_resampling_and_fade() {
    // 24-bit mono at 22,050 Hz resampled up to 44,100 Hz.
    let tone_24 = sine_mono(22_050.0, 330.0, 10_000, 0.7);
    let wav_24 = build_pcm24_wav(1, 22_050, &tone_24);
    let r24 = WavChunkStreamReader::new(Cursor::new(wav_24)).expect("pcm24 wav");
    let mut track_24 = StreamingAudioTrack::new("bgm.24", Box::new(r24), 4_096);
    let resampled = track_24
        .pop_mixed_frames(8_192, 44_100)
        .expect("resample 22.05k -> 44.1k");
    assert_eq!(resampled.len(), 8_192 * 2);
    assert!(rms(&resampled) > 0.3);

    // 32-bit float stereo at 48,000 Hz with fade-out envelope.
    let mut stereo_f32 = Vec::with_capacity(16_000 * 2);
    for i in 0..16_000 {
        let s = 0.8 * sin_f32(2.0 * PI * 440.0 * (i as f32) / 48_000.0);
        stereo_f32.push(s);
        stereo_f32.push(-s);
    }
    let wav_f32 = build_f32_wav(2, 48_000, &stereo_f32);
    let rf32 = WavChunkStreamReader::new(Cursor::new(wav_f32)).expect("f32 wav");
    let mut track_f32 = StreamingAudioTrack::new("bgm.f32", Box::new(rf32), 4_096);
    track_f32.set_gain(0.8);
    track_f32.fade_to(0.0, 4_096);
    let faded = track_f32
        .pop_mixed_frames(4_096, 48_000)
        .expect("faded pop");
    assert!(rms(&faded[..1_024]) > rms(&faded[6_000..]) * 2.0);
}

#[test]
fn software_mixer_streams_bgm_through_dsp_and_applies_snapshots() {
    let sr = 44_100u32;
    let total_frames = 70_000usize;
    let hi_tone = sine_mono(sr as f32, 7_500.0, total_frames, 0.7);
    let wav_bgm = build_pcm16_wav_with_junk(1, sr, &hi_tone);

    let sfx_tone = sine_mono(sr as f32, 300.0, 4_096, 0.95);
    let wav_sfx = build_pcm16_wav_with_junk(1, sr, &sfx_tone);

    let mut mixer = SoftwareMixerBackend::new(sr);
    mixer.load_asset("boom", &wav_sfx).expect("load sfx");

    let reader = WavChunkStreamReader::new(Cursor::new(wav_bgm)).expect("open bgm stream");
    let track = StreamingAudioTrack::with_default_capacity("bgm.stream", Box::new(reader));
    mixer.set_streaming_bgm(Some(track));
    assert_eq!(mixer.current_bgm(), Some("bgm.stream"));

    // Dry streaming render has strong 7.5 kHz BGM energy.
    let dry_snap = MixerSnapshot {
        id: "dry".to_owned(),
        master_gain: 1.0,
        bgm_gain: 1.0,
        sfx_gain: 1.0,
        ui_gain: 1.0,
        lowpass_cutoff_hz: 20_000.0,
        reverb_wet: 0.0,
    };
    mixer.apply_snapshot(&dry_snap);
    assert!(!mixer.is_master_filter_enabled());
    let dry_pcm = mixer.render_stereo(4_096);
    let dry_rms = rms(&dry_pcm[2_000..]);
    assert!(
        dry_rms > 0.3,
        "expected audible streaming BGM, got {dry_rms}"
    );

    // Apply muffled + reverb snapshot via AudioBusSnapshotBlend.
    let muffled_snap = MixerSnapshot {
        id: "paused".to_owned(),
        master_gain: 0.9,
        bgm_gain: 0.35,
        sfx_gain: 0.5,
        ui_gain: 1.0,
        lowpass_cutoff_hz: 600.0,
        reverb_wet: 0.4,
    };
    let mut blend = AudioBusSnapshotBlend::new(dry_snap);
    blend.start_transition(muffled_snap, 200);
    let _ = blend.advance_ms(200);
    mixer.apply_snapshot_blend(&blend);
    assert!(mixer.is_master_filter_enabled());
    assert!((mixer.bus_gain(AudioBus::Bgm) - 0.35).abs() < 1e-6);

    let muffled_pcm = mixer.render_stereo(4_096);
    let muffled_rms = rms(&muffled_pcm[2_000..]);
    assert!(
        muffled_rms < dry_rms * 0.15,
        "expected snapshot low-pass & bgm_gain to attenuate 7.5 kHz BGM: dry={dry_rms}, muffled={muffled_rms}"
    );

    // Verify loud SFX triggers sidechain ducking against streaming BGM.
    mixer
        .play_sfx(&AudioPlayRequest {
            cue_id: "sfx.boom".to_owned(),
            asset_id: "boom".to_owned(),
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
    let _ = mixer.render_stereo(2_048);
    assert!(
        mixer.sidechain_gain() < 0.9,
        "loud SFX must duck streaming BGM, got {}",
        mixer.sidechain_gain()
    );

    mixer.set_streaming_bgm(None);
    assert_eq!(mixer.current_bgm(), None);
}

#[cfg(feature = "audio-codecs")]
#[test]
fn symphonia_stream_reader_decodes_incrementally_and_loops() {
    use aetheria_audio::SymphoniaStreamReader;

    let sr = 44_100u32;
    let total_frames = 70_000usize;
    let tone = sine_mono(sr as f32, 440.0, total_frames, 0.5);
    let wav = build_pcm16_wav_with_junk(1, sr, &tone);

    let reader = SymphoniaStreamReader::from_bytes(wav, Some("wav"))
        .expect("symphonia stream reader opens wav");
    assert_eq!(reader.sample_rate(), sr);

    let mut track = StreamingAudioTrack::new("bgm.symphonia", Box::new(reader), 8_192);
    track.set_looped(true);

    let mut mixer = SoftwareMixerBackend::new(sr);
    mixer.set_reverb_params(0.7, 0.3, 0.0);
    mixer.set_streaming_bgm(Some(track));

    // Render 80,000 frames (> total_frames) in chunks to exercise incremental packet decoding + loop seek.
    let mut total_energy = 0.0f32;
    for _ in 0..20 {
        let pcm = mixer.render_stereo(4_000);
        assert_eq!(pcm.len(), 8_000);
        total_energy += rms(&pcm);
    }
    assert!(
        total_energy > 2.0,
        "expected sustained symphonia streaming energy"
    );
}
