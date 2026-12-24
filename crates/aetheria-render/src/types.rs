//! Core render target, statistics, output, and Tier-2 `wgpu` configuration types.

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Effect flag bit: hit-flash blend toward white (`meta[2]`).
pub const EFFECT_FLAG_HIT_FLASH: u32 = 1 << 0;
/// Effect flag bit: crisp pixel outline around SDF / alpha-tested sprite (`meta[2]`).
pub const EFFECT_FLAG_PIXEL_OUTLINE: u32 = 1 << 1;
/// Effect flag bit: procedural value-noise dissolve with warm glowing edge (`meta[2]`).
pub const EFFECT_FLAG_NOISE_DISSOLVE: u32 = 1 << 2;
/// Effect flag bit: sinusoidal water ripple / refraction distortion (`meta[2]`).
pub const EFFECT_FLAG_WATER_RIPPLE: u32 = 1 << 3;
/// Effect flag bit: edge rim lighting highlight (`meta[2]`).
pub const EFFECT_FLAG_RIM_LIGHT: u32 = 1 << 4;
/// Bit shift for [`BlendMode`] stored in `meta[2]`.
pub const BLEND_MODE_SHIFT: u32 = 8;
/// Bit mask for [`BlendMode`] (after shifting by [`BLEND_MODE_SHIFT`]).
pub const BLEND_MODE_MASK: u32 = 0x3;
/// Bit shift for pixel outline width stored in `meta[2]`.
pub const OUTLINE_PX_SHIFT: u32 = 16;
/// Bit mask for pixel outline width (after shifting by [`OUTLINE_PX_SHIFT`]).
pub const OUTLINE_PX_MASK: u32 = 0xFF;

/// Hardware blend mode applied to an instanced primitive in `scene_hdr_pass`.
#[repr(u32)]
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
pub enum BlendMode {
    /// Standard straight-alpha blending (default).
    #[default]
    Alpha = 0,
    /// Additive glow blending (`src * srcA + dst`).
    Additive = 1,
    /// Straight-alpha multiplicative blending (`dst * mix(1, src, srcA)`).
    Multiply = 2,
}

impl BlendMode {
    /// Numeric discriminant stored inside `GpuPrimitiveInstance::meta[2]`.
    #[inline]
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Decodes a numeric blend mode discriminant (unknown values default to [`Self::Alpha`]).
    #[inline]
    #[must_use]
    pub const fn from_id(id: u32) -> Self {
        match id {
            1 => Self::Additive,
            2 => Self::Multiply,
            _ => Self::Alpha,
        }
    }
}

/// Per-instance custom material effect parameters packed into `GpuPrimitiveInstance::meta[2..4]`.
///
/// When left at [`MaterialEffect::default()`], both `meta[2]` and `meta[3]` are `0`, preserving
/// bit-for-bit identical default shader output and single-draw batching.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaterialEffect {
    /// Hit-flash blend strength toward white (`0.0..=1.0`, `0.0` = disabled).
    pub hit_flash: f32,
    /// Enables a crisp pixel outline around SDF shapes or alpha-tested sprites.
    pub pixel_outline: bool,
    /// Outline thickness in pixels/world units (`0` defaults to `1` when `pixel_outline` is `true`).
    pub outline_width_px: u8,
    /// Procedural noise dissolve threshold (`0.0..=1.0`, `0.0` = disabled, `1.0` = fully dissolved).
    pub dissolve: f32,
    /// Water ripple / refraction wave strength (`0.0..=1.0`, `0.0` = disabled).
    pub water_ripple: f32,
    /// Directional/edge rim-lighting intensity (`0.0..=1.0`, `0.0` = disabled).
    pub rim_light: f32,
    /// Pipeline blend mode (`Alpha`, `Additive`, or `Multiply`).
    pub blend_mode: BlendMode,
}

impl Default for MaterialEffect {
    fn default() -> Self {
        Self {
            hit_flash: 0.0,
            pixel_outline: false,
            outline_width_px: 0,
            dissolve: 0.0,
            water_ripple: 0.0,
            rim_light: 0.0,
            blend_mode: BlendMode::Alpha,
        }
    }
}

fn clamp_unit(v: f32) -> f32 {
    if v.is_finite() {
        canonicalize_f32(v.clamp(0.0, 1.0))
    } else {
        0.0
    }
}

fn quantize_u8(v: f32) -> u32 {
    let c = clamp_unit(v);
    let q = c * 255.0 + 0.5;
    (q as u32).min(255)
}

impl MaterialEffect {
    /// Returns `true` when no effects are enabled and blend mode is [`BlendMode::Alpha`].
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.pack_meta() == (0, 0)
    }

    /// Sets the hit-flash blend amount (`0.0..=1.0`).
    #[must_use]
    pub fn with_hit_flash(mut self, amount: f32) -> Self {
        self.hit_flash = clamp_unit(amount);
        self
    }

    /// Enables a crisp pixel outline of `width_px` (`0` uses default `1px`).
    #[must_use]
    pub const fn with_pixel_outline(mut self, width_px: u8) -> Self {
        self.pixel_outline = true;
        self.outline_width_px = width_px;
        self
    }

    /// Sets the procedural noise dissolve threshold (`0.0..=1.0`).
    #[must_use]
    pub fn with_dissolve(mut self, threshold: f32) -> Self {
        self.dissolve = clamp_unit(threshold);
        self
    }

    /// Sets the water ripple / refraction distortion strength (`0.0..=1.0`).
    #[must_use]
    pub fn with_water_ripple(mut self, strength: f32) -> Self {
        self.water_ripple = clamp_unit(strength);
        self
    }

    /// Sets the rim lighting highlight intensity (`0.0..=1.0`).
    #[must_use]
    pub fn with_rim_light(mut self, intensity: f32) -> Self {
        self.rim_light = clamp_unit(intensity);
        self
    }

    /// Sets the hardware blend mode.
    #[must_use]
    pub const fn with_blend_mode(mut self, mode: BlendMode) -> Self {
        self.blend_mode = mode;
        self
    }

    /// Packs flags, blend mode, outline width, and quantized parameters into `(meta[2], meta[3])`.
    #[must_use]
    pub fn pack_meta(&self) -> (u32, u32) {
        let mut flags = 0u32;
        let flash_q = quantize_u8(self.hit_flash);
        let dissolve_q = quantize_u8(self.dissolve);
        let ripple_q = quantize_u8(self.water_ripple);
        let rim_q = quantize_u8(self.rim_light);

        if flash_q > 0 {
            flags |= EFFECT_FLAG_HIT_FLASH;
        }
        if self.pixel_outline {
            flags |= EFFECT_FLAG_PIXEL_OUTLINE;
            flags |= u32::from(self.outline_width_px) << OUTLINE_PX_SHIFT;
        }
        if dissolve_q > 0 {
            flags |= EFFECT_FLAG_NOISE_DISSOLVE;
        }
        if ripple_q > 0 {
            flags |= EFFECT_FLAG_WATER_RIPPLE;
        }
        if rim_q > 0 {
            flags |= EFFECT_FLAG_RIM_LIGHT;
        }
        flags |= (self.blend_mode.id() & BLEND_MODE_MASK) << BLEND_MODE_SHIFT;

        let packed_params = flash_q | (dissolve_q << 8) | (ripple_q << 16) | (rim_q << 24);
        (flags, packed_params)
    }

    /// Unpacks `(meta[2], meta[3])` back into a [`MaterialEffect`].
    #[must_use]
    pub fn unpack_meta(flags: u32, packed_params: u32) -> Self {
        let flash_q = packed_params & 0xFF;
        let dissolve_q = (packed_params >> 8) & 0xFF;
        let ripple_q = (packed_params >> 16) & 0xFF;
        let rim_q = (packed_params >> 24) & 0xFF;
        let pixel_outline = (flags & EFFECT_FLAG_PIXEL_OUTLINE) != 0;
        let outline_width_px = if pixel_outline {
            ((flags >> OUTLINE_PX_SHIFT) & OUTLINE_PX_MASK) as u8
        } else {
            0
        };
        Self {
            hit_flash: if (flags & EFFECT_FLAG_HIT_FLASH) != 0 {
                canonicalize_f32(flash_q as f32 / 255.0)
            } else {
                0.0
            },
            pixel_outline,
            outline_width_px,
            dissolve: if (flags & EFFECT_FLAG_NOISE_DISSOLVE) != 0 {
                canonicalize_f32(dissolve_q as f32 / 255.0)
            } else {
                0.0
            },
            water_ripple: if (flags & EFFECT_FLAG_WATER_RIPPLE) != 0 {
                canonicalize_f32(ripple_q as f32 / 255.0)
            } else {
                0.0
            },
            rim_light: if (flags & EFFECT_FLAG_RIM_LIGHT) != 0 {
                canonicalize_f32(rim_q as f32 / 255.0)
            } else {
                0.0
            },
            blend_mode: BlendMode::from_id((flags >> BLEND_MODE_SHIFT) & BLEND_MODE_MASK),
        }
    }

    /// Extracts the [`BlendMode`] encoded inside `meta[2]`.
    #[inline]
    #[must_use]
    pub const fn blend_mode_from_flags(flags: u32) -> BlendMode {
        BlendMode::from_id((flags >> BLEND_MODE_SHIFT) & BLEND_MODE_MASK)
    }
}

/// Errors returned by rendering backends and PNG readback encoding.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum RenderError {
    /// Target width or height was zero.
    #[error("invalid render target dimensions: {width}x{height}")]
    InvalidDimensions {
        /// Requested target width in pixels.
        width: u32,
        /// Requested target height in pixels.
        height: u32,
    },
    /// Render graph DAG contained a cycle.
    #[error("render graph cycle detected: {0}")]
    GraphCycle(String),
    /// No suitable GPU adapter was found for the requested backend.
    #[error("no suitable GPU adapter available")]
    NoAdapter,
    /// GPU device or pipeline initialization failed.
    #[error("GPU device initialization failed: {0}")]
    DeviceInit(String),
    /// Underlying rasterizer or encoder failed.
    #[error("render backend error: {0}")]
    Backend(String),
    /// Asset integrity check failed (missing manifest entry, BLAKE3 digest or byte-size mismatch).
    #[error("asset integrity error: {0}")]
    AssetIntegrity(String),
    /// Asset exceeded declared dimension or memory budget.
    #[error("asset budget exceeded: {0}")]
    AssetBudgetExceeded(String),
    /// Asset image decoding or sprite-sheet grid slicing failed.
    #[error("asset decode error: {0}")]
    AssetDecode(String),
    /// Live presentation surface error (reconfiguration, acquisition, or format mismatch).
    #[error("surface error: {0}")]
    Surface(String),
}

/// Configuration for a render target (offscreen or swapchain).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderTargetConfig {
    /// Output width in pixels (must be `> 0`).
    pub width: u32,
    /// Output height in pixels (must be `> 0`).
    pub height: u32,
    /// Enables vertical sync when presenting to a display surface.
    pub vsync: bool,
    /// Allows automatic fallback to CPU software rasterization when no GPU is available.
    pub software_fallback: bool,
}

impl Default for RenderTargetConfig {
    fn default() -> Self {
        Self {
            width: 320,
            height: 240,
            vsync: false,
            software_fallback: true,
        }
    }
}

/// Per-frame deterministic rendering counters.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderStats {
    /// Number of logical draw calls issued for this frame.
    pub draw_calls: u64,
    /// Number of primitives drawn from the [`aetheria_perception::DrawList`].
    pub primitives: u64,
    /// Zero-based monotonically incremented frame counter.
    pub frame_index: u64,
}

/// Offscreen rendered frame buffer with optional PNG encoding and stats.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderOutput {
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA8 pixel buffer (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
    /// Optional PNG-encoded bytes produced by the backend.
    pub png_bytes: Option<Vec<u8>>,
    /// Deterministic frame rendering counters.
    pub stats: RenderStats,
}

/// Preferred GPU graphics API backend for Tier-2 `wgpu` rendering (ADR-0005 §6).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum GpuBackendKind {
    /// Vulkan (Linux/Windows/Android; Mesa Lavapipe in headless CI).
    Vulkan,
    /// Apple Metal (macOS/iOS).
    Metal,
    /// DirectX 12 (Windows; WARP in headless CI).
    Dx12,
    /// Browser WebGPU API.
    WebGpu,
    /// Browser WebGL2 fallback API.
    WebGl2,
}

/// Software rasterizer hint for zero-GPU CI and container environments.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum SoftwareRasterizerHint {
    /// Require hardware GPU; fail if unavailable.
    None,
    /// Prefer Mesa Lavapipe (Vulkan software rasterizer on Linux CI).
    Lavapipe,
    /// Prefer Microsoft WARP (DX12 software rasterizer on Windows CI).
    Warp,
    /// Fall back directly to CPU `tiny-skia` [`crate::SoftwareDrawListBackend`].
    CpuTinySkia,
}

/// Declarative configuration descriptor for a Tier-2 `wgpu` backend (ADR-0005 §6).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WgpuConfig {
    /// Primary graphics API backend to request.
    pub preferred_backend: GpuBackendKind,
    /// Ordered fallback backends if the preferred API is unavailable.
    pub fallback_backends: Vec<GpuBackendKind>,
    /// Software rasterizer fallback policy for headless CI.
    pub software_hint: SoftwareRasterizerHint,
    /// Enables display vsync when rendering to a swapchain.
    pub present_mode_vsync: bool,
    /// Target viewport width in pixels.
    pub target_width: u32,
    /// Target viewport height in pixels.
    pub target_height: u32,
    /// Reads rendered pixels back to CPU memory (for golden visual diffs/CI).
    pub offscreen_readback: bool,
}

impl WgpuConfig {
    /// Default native configuration prioritizing Metal/Vulkan/DX12 with CPU fallback.
    #[must_use]
    pub fn native_default(width: u32, height: u32) -> Self {
        Self {
            preferred_backend: GpuBackendKind::Metal,
            fallback_backends: vec![GpuBackendKind::Vulkan, GpuBackendKind::Dx12],
            software_hint: SoftwareRasterizerHint::CpuTinySkia,
            present_mode_vsync: true,
            target_width: width,
            target_height: height,
            offscreen_readback: false,
        }
    }

    /// Headless Linux CI configuration targeting Mesa Lavapipe.
    #[must_use]
    pub fn ci_headless_linux(width: u32, height: u32) -> Self {
        Self {
            preferred_backend: GpuBackendKind::Vulkan,
            fallback_backends: Vec::new(),
            software_hint: SoftwareRasterizerHint::Lavapipe,
            present_mode_vsync: false,
            target_width: width,
            target_height: height,
            offscreen_readback: true,
        }
    }

    /// Headless Windows CI configuration targeting Microsoft WARP.
    #[must_use]
    pub fn ci_headless_windows(width: u32, height: u32) -> Self {
        Self {
            preferred_backend: GpuBackendKind::Dx12,
            fallback_backends: Vec::new(),
            software_hint: SoftwareRasterizerHint::Warp,
            present_mode_vsync: false,
            target_width: width,
            target_height: height,
            offscreen_readback: true,
        }
    }

    /// Browser configuration targeting WebGPU with WebGL2 fallback.
    #[must_use]
    pub fn web_default(width: u32, height: u32) -> Self {
        Self {
            preferred_backend: GpuBackendKind::WebGpu,
            fallback_backends: vec![GpuBackendKind::WebGl2],
            software_hint: SoftwareRasterizerHint::CpuTinySkia,
            present_mode_vsync: true,
            target_width: width,
            target_height: height,
            offscreen_readback: false,
        }
    }
}
