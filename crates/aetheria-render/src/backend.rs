//! Read-only [`RenderBackend`] trait seam and CPU [`SoftwareDrawListBackend`].

use aetheria_perception::{DrawList, render_frame};

use crate::types::{RenderError, RenderOutput, RenderStats, RenderTargetConfig};

/// Strictly read-only rendering backend consuming immutable [`DrawList`] IR.
///
/// Zero mutable simulation handles enter this trait, preserving ADR-0005's
/// zero-write-back boundary while keeping a clean seam for future 2D/3D `wgpu`
/// implementations.
pub trait RenderBackend {
    /// Returns this backend's render target configuration.
    fn config(&self) -> &RenderTargetConfig;

    /// Returns cumulative rendering statistics from the last rendered frame.
    fn stats(&self) -> RenderStats;

    /// Renders an immutable [`DrawList`] into an offscreen [`RenderOutput`].
    fn render_draw_list(&mut self, list: &DrawList) -> Result<RenderOutput, RenderError>;
}

/// CPU offscreen renderer backed by `aetheria-perception`'s deterministic `tiny-skia`
/// rasterizer. Compiles identically on native targets and `wasm32-unknown-unknown`.
#[derive(Clone, Debug)]
pub struct SoftwareDrawListBackend {
    config: RenderTargetConfig,
    encode_png: bool,
    stats: RenderStats,
}

impl SoftwareDrawListBackend {
    /// Creates a new CPU offscreen backend using `config`.
    #[must_use]
    pub const fn new(config: RenderTargetConfig) -> Self {
        Self {
            config,
            encode_png: true,
            stats: RenderStats {
                draw_calls: 0,
                primitives: 0,
                frame_index: 0,
            },
        }
    }

    /// Configures whether [`RenderOutput::png_bytes`] is encoded on each frame.
    #[must_use]
    pub const fn with_png_encoding(mut self, encode_png: bool) -> Self {
        self.encode_png = encode_png;
        self
    }
}

impl RenderBackend for SoftwareDrawListBackend {
    #[inline]
    fn config(&self) -> &RenderTargetConfig {
        &self.config
    }

    #[inline]
    fn stats(&self) -> RenderStats {
        self.stats
    }

    fn render_draw_list(&mut self, list: &DrawList) -> Result<RenderOutput, RenderError> {
        if self.config.width == 0 || self.config.height == 0 {
            return Err(RenderError::InvalidDimensions {
                width: self.config.width,
                height: self.config.height,
            });
        }
        let fb = render_frame(list, self.config.width, self.config.height)
            .map_err(|err| RenderError::Backend(err.to_string()))?;
        let png_bytes = if self.encode_png {
            Some(
                fb.encode_png()
                    .map_err(|err| RenderError::Backend(err.to_string()))?,
            )
        } else {
            None
        };

        let primitives = list.commands.len() as u64;
        // Count distinct layer batches as logical draw calls.
        let mut draw_calls = 0u64;
        let mut prev_layer = None;
        for cmd in &list.commands {
            if prev_layer != Some(cmd.layer) {
                draw_calls += 1;
                prev_layer = Some(cmd.layer);
            }
        }

        let frame_stats = RenderStats {
            draw_calls,
            primitives,
            frame_index: self.stats.frame_index,
        };
        self.stats = RenderStats {
            draw_calls,
            primitives,
            frame_index: self.stats.frame_index.wrapping_add(1),
        };

        Ok(RenderOutput {
            width: fb.width,
            height: fb.height,
            rgba: fb.rgba,
            png_bytes,
            stats: frame_stats,
        })
    }
}
