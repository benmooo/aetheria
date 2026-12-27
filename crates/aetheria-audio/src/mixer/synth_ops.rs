//! Mixer registration helpers for procedural synthesis clips.

use crate::backend::AudioError;
use crate::synth::ProceduralSynth;

use super::mixer_impl::SoftwareMixerBackend;

impl SoftwareMixerBackend {
    /// Renders `synth` and registers the resulting interleaved stereo PCM buffer under
    /// `asset_id`, ready for playback through [`crate::AudioBackend`].
    ///
    /// Mono clips are duplicated to both stereo channels; stereo clips are registered
    /// directly (truncated to `frames * 2` samples if needed).
    ///
    /// # Errors
    /// Returns [`AudioError::InvalidParameter`] when `asset_id` is empty or synthesis
    /// parameters are invalid.
    pub fn register_synthesized_clip(
        &mut self,
        asset_id: &str,
        synth: &ProceduralSynth,
    ) -> Result<(), AudioError> {
        if asset_id.trim().is_empty() {
            return Err(AudioError::InvalidParameter(
                "asset_id must not be empty".to_owned(),
            ));
        }
        let clip = synth.render()?;
        let stereo = match clip.channels {
            1 => {
                let frames = clip.frames.min(clip.samples.len());
                let mut stereo = Vec::with_capacity(frames.saturating_mul(2));
                for &sample in &clip.samples[..frames] {
                    stereo.push(sample);
                    stereo.push(sample);
                }
                stereo
            }
            2 => {
                let frames = clip.frames.min(clip.samples.len() / 2);
                let mut samples = clip.samples;
                samples.truncate(frames.saturating_mul(2));
                samples
            }
            other => {
                return Err(AudioError::InvalidParameter(format!(
                    "synthesized clip channels must be 1 or 2, got {other}"
                )));
            }
        };
        self.register_stereo_pcm(asset_id, clip.sample_rate, stereo);
        Ok(())
    }
}
