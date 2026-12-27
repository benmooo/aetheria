//! Adapter metadata, GPU uniform structs, and neutral normal constants for the `wgpu` backend.

use bytemuck::{Pod, Zeroable};

use crate::grading::{ColorGradingConfig, ScreenTransition, ScreenTransitionKind};
use crate::postfx::PostFxConfig;

/// Neutral tangent-space flat normal `(0.5, 0.5, 1.0, 1.0)` encoded in `Rgba8Unorm`.
pub(super) const NEUTRAL_NORMAL_RGBA8: [u8; 4] = [128, 128, 255, 255];

pub(super) const NEUTRAL_NORMAL_CLEAR: wgpu::Color = wgpu::Color {
    r: 128.0 / 255.0,
    g: 128.0 / 255.0,
    b: 1.0,
    a: 1.0,
};

/// Metadata describing the selected `wgpu` adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GpuAdapterInfo {
    /// Human-readable adapter name (e.g., `"Apple M3 Max"` or `"llvmpipe"`).
    pub name: String,
    /// Backend API string (e.g., `"Metal"`, `"Vulkan"`, `"Dx12"`).
    pub backend: String,
    /// Device type string (e.g., `"IntegratedGpu"`, `"DiscreteGpu"`, `"Cpu"`).
    pub device_type: String,
    /// Driver description reported by the backend.
    pub driver: String,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
pub(super) struct LightingUniform {
    pub(super) ambient: [f32; 4],
    pub(super) counts: [u32; 4],
    pub(super) params: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
pub(super) struct BloomUniform {
    pub(super) texel_size: [f32; 4],
    pub(super) extra: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
pub(super) struct PostFxUniform {
    pub(super) curves: [f32; 4],
    pub(super) effects: [f32; 4],
    pub(super) mode_pad: [u32; 4],
    pub(super) grading_params: [f32; 4],
    pub(super) grading_tint: [f32; 4],
    pub(super) transition_color: [f32; 4],
}

const _: () =
    assert!(size_of::<PostFxUniform>() == 96 && size_of::<PostFxUniform>().is_multiple_of(16));

impl PostFxUniform {
    pub(super) fn from_parts(
        postfx: &PostFxConfig,
        grading: &ColorGradingConfig,
        transition: Option<&ScreenTransition>,
        shake_magnitude: f32,
        viewport_h: u32,
        frame_index: u32,
    ) -> Self {
        let g = grading.sanitized();
        let vignette = (postfx.vignette_strength + g.vignette_strength).clamp(0.0, 1.0);
        let chromatic_aberration =
            (postfx.chromatic_aberration + g.chromatic_aberration).clamp(0.0, 0.1);
        let (t_enabled, t_kind, t_progress, t_color) = match transition {
            Some(t) => {
                let kind_id = match t.kind {
                    ScreenTransitionKind::Fade => 0,
                    ScreenTransitionKind::WipeLeft => 1,
                    ScreenTransitionKind::WipeRight => 2,
                    ScreenTransitionKind::Iris => 3,
                };
                let s = ScreenTransition::new(t.kind, t.progress, t.color_rgba);
                let enabled = u32::from(s.progress > 0.0 && s.color_rgba[3] > 0.0);
                (enabled, kind_id, s.progress, s.color_rgba)
            }
            None => (0, 0, 0.0, [0.0, 0.0, 0.0, 0.0]),
        };

        Self {
            curves: [
                postfx.exposure,
                if postfx.bloom.enabled {
                    postfx.bloom.intensity
                } else {
                    0.0
                },
                vignette,
                chromatic_aberration,
            ],
            effects: [
                postfx.scanline_intensity,
                postfx.film_grain,
                shake_magnitude,
                viewport_h as f32,
            ],
            mode_pad: [postfx.tonemap.id(), frame_index, t_enabled, t_kind],
            grading_params: [g.exposure_ev, g.contrast, g.saturation, t_progress],
            grading_tint: [g.tint_rgb[0], g.tint_rgb[1], g.tint_rgb[2], 0.0],
            transition_color: t_color,
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
pub(super) struct Normal2DParityUniform {
    pub(super) ambient_shininess: [f32; 4],
    pub(super) viewport_count: [f32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_fx_uniform_packs_grading_and_transition_with_16_byte_alignment() {
        assert_eq!(size_of::<PostFxUniform>(), 96);
        assert!(size_of::<PostFxUniform>().is_multiple_of(16));

        let postfx = PostFxConfig::crisp_debug();
        let grading = ColorGradingConfig {
            exposure_ev: 1.5,
            contrast: 1.25,
            saturation: 0.75,
            tint_rgb: [1.0, 0.8, 0.6],
            vignette_strength: 0.35,
            chromatic_aberration: 0.02,
        };
        let transition =
            ScreenTransition::new(ScreenTransitionKind::Iris, 0.5, [0.1, 0.2, 0.3, 0.9]);

        let uni = PostFxUniform::from_parts(&postfx, &grading, Some(&transition), 2.5, 720, 42);
        assert_eq!(uni.curves[2], 0.35);
        assert_eq!(uni.curves[3], 0.02);
        assert_eq!(uni.effects[2], 2.5);
        assert_eq!(uni.effects[3], 720.0);
        assert_eq!(uni.mode_pad, [postfx.tonemap.id(), 42, 1, 3]);
        assert_eq!(uni.grading_params, [1.5, 1.25, 0.75, 0.5]);
        assert_eq!(uni.grading_tint, [1.0, 0.8, 0.6, 0.0]);
        assert_eq!(uni.transition_color, [0.1, 0.2, 0.3, 0.9]);
    }
}
