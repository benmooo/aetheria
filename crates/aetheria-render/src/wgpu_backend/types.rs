//! Adapter metadata, GPU uniform structs, and neutral normal constants for the `wgpu` backend.

use bytemuck::{Pod, Zeroable};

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
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
pub(super) struct Normal2DParityUniform {
    pub(super) ambient_shininess: [f32; 4],
    pub(super) viewport_count: [f32; 4],
}
