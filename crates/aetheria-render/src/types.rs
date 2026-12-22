//! Core render target, statistics, output, and Tier-2 `wgpu` configuration types.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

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
