use super::*;
use crate::adaptive::MusicIntensity;
use crate::backend::{AudioBackend, AudioBus, AudioPlayRequest};

#[test]
fn mixer_registers_and_renders_stereo_pcm() {
    let mut mixer = SoftwareMixerBackend::new(44_100).with_max_voices(8);
    mixer.register_stereo_pcm("beep", 44_100, vec![0.5, 0.5, 0.25, 0.25, 0.0, 0.0]);
    assert!(mixer.has_asset("beep"));

    let cue = AudioPlayRequest {
        cue_id: "ui.beep".to_owned(),
        asset_id: "beep".to_owned(),
        bus: AudioBus::Ui,
        gain: 1.0,
        pan: 0.0,
        pitch: 1.0,
        looping: false,
        now_ms: 0,
        tick: None,
        world_pos: None,
    };
    mixer.play_sfx(&cue).expect("play_sfx succeeds");
    assert_eq!(mixer.active_voice_count(), 1);

    let out = mixer.render_stereo(4);
    assert_eq!(out.len(), 8);
    assert!(out[0].abs() > 0.0);
    assert_eq!(mixer.active_voice_count(), 0);
}

#[test]
fn mixer_bus_controls_and_adaptive_layers() {
    let mut mixer = SoftwareMixerBackend::default();
    mixer.set_bus_gain(AudioBus::Bgm, 0.5);
    assert!((mixer.bus_gain(AudioBus::Bgm) - 0.5).abs() < 1e-6);

    mixer.set_bus_reverb_send(AudioBus::Sfx, 0.25);
    assert!((mixer.bus_reverb_send(AudioBus::Sfx) - 0.25).abs() < 1e-6);

    mixer.set_master_low_pass(Some(650.0));
    assert!(mixer.is_master_filter_enabled());
    mixer.set_master_low_pass(None);
    assert!(!mixer.is_master_filter_enabled());

    mixer.register_stereo_pcm("layer0", 44_100, vec![0.2, 0.2, 0.2, 0.2]);
    mixer
        .bind_adaptive_layer(MusicIntensity::Explore, "layer0")
        .expect("bind adaptive layer");
    assert_eq!(mixer.active_voice_count(), 1);

    mixer.update_listener(10.0, -5.0);
    assert_eq!(mixer.listener(), [10.0, -5.0]);

    mixer.stop_all();
    assert_eq!(mixer.active_voice_count(), 0);
}
