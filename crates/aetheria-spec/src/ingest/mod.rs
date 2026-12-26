//! Deterministic offline CPU asset ingestion pipeline (`asset.ingest`, ADR-0011 §3).
//!
//! Pure, in-memory, `wasm32-unknown-unknown`-portable processing for raw PNG and WAV assets:
//! 1. Alpha-trim & stray-pixel cleanup + row-major grid slicing.
//! 2. Deterministic `libm` CIE76 Lab palette check (`report` default) and quantization
//!    (`none` / `bayer4x4` ordered dithering) against `[palette].allowed_hex`.
//! 3. Deterministic 3×3 Sobel 2D tangent-space normal-map synthesis (`luminance` |
//!    `alpha-bevel` | `hybrid`) matching `lighting_2d.wgsl` / `sdf_primitives.wgsl`,
//!    respecting artist-authored `*_n.png` overrides.
//! 4. Per-frame tight non-transparent AABB + simplified convex hull extraction with
//!    suggested TOML collider snippets.
//! 5. Deterministic RIFF/WAVE decoding, silence trimming, peak/RMS loudness normalization,
//!    and canonical 16-bit PCM WAV encoding.
//! 6. Canonical `assets/manifest.toml` updates with `BLAKE3`, byte size, dimensions,
//!    automatic `assets/sprites/*.toml` normal-map links, `ERR_PATH_ESCAPE` enforcement,
//!    and `game.toml` budget validation.
//!
//! Native hosts can additionally use [`canonicalize_under_root`] and
//! [`write_file_atomic`] / [`commit_ingest_outputs_atomic`] (gated behind
//! `#[cfg(not(target_arch = "wasm32"))]`) to persist outputs atomically.

mod audio;
mod collider;
mod config;
#[cfg(not(target_arch = "wasm32"))]
mod fs_io;
mod image_ops;
mod normal_map;
mod palette;
mod pipeline;

pub use audio::{AudioStats, WavData, decode_wav, encode_wav_pcm16, process_wav};
pub use collider::{FrameCollider, extract_frame_colliders};
pub use config::{
    AudioNormMode, DitherMode, IngestConfig, IngestError, IngestInputFile, IngestOutput,
    NormalHeightMode, PaletteMode, ProcessedAsset, SpriteNormalLink,
};
#[cfg(not(target_arch = "wasm32"))]
pub use fs_io::{canonicalize_under_root, commit_ingest_outputs_atomic, write_file_atomic};
pub use image_ops::{FrameSlice, TrimmedSheet, alpha_trim_and_slice, encode_png_rgba};
pub use normal_map::synthesize_normal_map;
pub use palette::{
    LabColor, PaletteCheckStats, check_or_quantize_palette, cie76_delta_e, cie76_delta_e_sq,
    rgb_to_lab,
};
pub use pipeline::ingest_assets;
