//! Frame rendering path for [`SoftwareMixerBackend`], including the optional live bus
//! graph and master effect chain inserts.

use crate::adaptive::ADAPTIVE_LAYER_COUNT;
use crate::backend::AudioBus;
use crate::dsp::soft_limit;
use crate::streaming::DEFAULT_STREAM_CHUNK_FRAMES;

use super::mixer_impl::SoftwareMixerBackend;
use super::types::sample_voice;

impl SoftwareMixerBackend {
    /// Renders `out_interleaved.len() / 2` stereo frames into `out_interleaved`
    /// (`[L0, R0, L1, R1, ...]`).
    pub fn render_frames(&mut self, out_interleaved: &mut [f32]) {
        let frame_count = out_interleaved.len() / 2;
        if out_interleaved.len() % 2 == 1 {
            out_interleaved[out_interleaved.len() - 1] = 0.0;
        }
        let master_gain = self.bus_gain(AudioBus::Master);
        let bgm_gain = self.bus_gain(AudioBus::Bgm);
        let sfx_gain = self.bus_gain(AudioBus::Sfx);
        let ui_gain = self.bus_gain(AudioBus::Ui);
        let bgm_send = self.bus_reverb_send(AudioBus::Bgm);
        let sfx_send = self.bus_reverb_send(AudioBus::Sfx);
        let ui_send = self.bus_reverb_send(AudioBus::Ui);

        let mut offset = 0usize;
        while offset < frame_count {
            let chunk_frames = (frame_count - offset).min(DEFAULT_STREAM_CHUNK_FRAMES);
            self.pull_streaming_bgm_chunk(chunk_frames);

            for local_idx in 0..chunk_frames {
                let frame_idx = offset + local_idx;
                let layer_gains = self.adaptive.next_frame_gains();
                let (mut bgm_l, mut bgm_r) = if self.streaming_bgm.is_some() {
                    (
                        self.stream_scratch[local_idx * 2],
                        self.stream_scratch[local_idx * 2 + 1],
                    )
                } else {
                    (0.0f32, 0.0f32)
                };
                let (mut sfx_l, mut sfx_r) = (0.0f32, 0.0f32);
                let (mut ui_l, mut ui_r) = (0.0f32, 0.0f32);
                let (mut direct_master_l, mut direct_master_r) = (0.0f32, 0.0f32);

                for (voice, meta) in self.voices.iter_mut().zip(self.voice_meta.iter_mut()) {
                    let (raw_l, raw_r, finished) = sample_voice(voice);
                    if finished {
                        voice.stop_after_fade = true;
                        voice.fade_gain = 0.0;
                        continue;
                    }
                    let adaptive_mult = match voice.adaptive_layer {
                        Some(layer) if layer < ADAPTIVE_LAYER_COUNT => layer_gains[layer],
                        _ => 1.0,
                    };
                    let v_gain = voice.fade_gain * adaptive_mult;
                    let (sl, sr) = meta.process_sample(
                        raw_l * voice.gain_l * v_gain,
                        raw_r * voice.gain_r * v_gain,
                    );
                    match voice.bus {
                        AudioBus::Bgm => {
                            bgm_l += sl;
                            bgm_r += sr;
                        }
                        AudioBus::Sfx => {
                            sfx_l += sl;
                            sfx_r += sr;
                        }
                        AudioBus::Ui => {
                            ui_l += sl;
                            ui_r += sr;
                        }
                        AudioBus::Master => {
                            direct_master_l += sl;
                            direct_master_r += sr;
                        }
                    }
                    voice.advance_fade();
                }

                self.retain_voices(|v| !v.stop_after_fade || v.fade_gain > 0.0);

                let (mut out_l, mut out_r);
                if let Some(graph) = self.live_graph.as_ref() {
                    let duck = if self.sidechain_enabled {
                        self.bgm_ducker.process_gain(sfx_l, sfx_r)
                    } else {
                        1.0
                    };
                    let post = graph.mix_frame(
                        &mut self.live_graph_scratch,
                        [bgm_l * duck, bgm_r * duck],
                        [sfx_l, sfx_r],
                        [ui_l, ui_r],
                        [direct_master_l, direct_master_r],
                    );
                    let send_l =
                        post.bgm[0] * bgm_send + post.sfx[0] * sfx_send + post.ui[0] * ui_send;
                    let send_r =
                        post.bgm[1] * bgm_send + post.sfx[1] * sfx_send + post.ui[1] * ui_send;
                    let (wet_l, wet_r) = self.reverb.process_send(send_l, send_r);
                    let wet_post =
                        graph.mix_master_input(&mut self.live_graph_scratch, [wet_l, wet_r]);
                    out_l = post.master[0] + wet_post[0];
                    out_r = post.master[1] + wet_post[1];
                } else {
                    sfx_l *= sfx_gain;
                    sfx_r *= sfx_gain;
                    ui_l *= ui_gain;
                    ui_r *= ui_gain;

                    let duck = if self.sidechain_enabled {
                        self.bgm_ducker.process_gain(sfx_l, sfx_r)
                    } else {
                        1.0
                    };
                    bgm_l *= bgm_gain * duck;
                    bgm_r *= bgm_gain * duck;

                    let send_l = bgm_l * bgm_send + sfx_l * sfx_send + ui_l * ui_send;
                    let send_r = bgm_r * bgm_send + sfx_r * sfx_send + ui_r * ui_send;
                    let (wet_l, wet_r) = self.reverb.process_send(send_l, send_r);

                    out_l = (direct_master_l + bgm_l + sfx_l + ui_l + wet_l) * master_gain;
                    out_r = (direct_master_r + bgm_r + sfx_r + ui_r + wet_r) * master_gain;
                }

                if self.master_filter_enabled {
                    let (fl, fr) = self.master_filter.process_stereo(out_l, out_r);
                    out_l = fl;
                    out_r = fr;
                }

                if let Some(chain) = self.master_effect_chain.as_mut() {
                    let (cl, cr) = chain.process_stereo(out_l, out_r);
                    out_l = cl;
                    out_r = cr;
                }

                out_interleaved[frame_idx * 2] = soft_limit(out_l);
                out_interleaved[frame_idx * 2 + 1] = soft_limit(out_r);
            }
            offset += chunk_frames;
        }
    }

    /// Convenience helper allocating and returning `frames * 2` interleaved stereo `f32` samples.
    #[must_use]
    pub fn render_stereo(&mut self, frames: usize) -> Vec<f32> {
        let mut buf = vec![0.0f32; frames.saturating_mul(2)];
        self.render_frames(&mut buf);
        buf
    }

    fn pull_streaming_bgm_chunk(&mut self, frames: usize) {
        let Some(track) = self.streaming_bgm.as_mut() else {
            return;
        };
        let samples = frames.saturating_mul(2);
        if self.stream_scratch.len() < samples {
            self.stream_scratch.resize(samples, 0.0);
        }
        if track
            .pop_mixed_into(&mut self.stream_scratch[..samples], self.sample_rate)
            .is_err()
        {
            self.stream_scratch[..samples].fill(0.0);
        }
    }
}
