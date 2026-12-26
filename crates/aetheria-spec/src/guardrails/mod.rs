//! Declarative content pipeline guardrails (`AKA-186`):
//! pure in-memory PNG decoding, palette coherence validation, deterministic
//! auto-collider AABB + convex-hull extraction, and cross-reference auditing.

mod rules;
#[cfg(test)]
mod tests;
mod validate;

pub use rules::{
    AutoAabb, AutoCollider, GuardrailConfig, GuardrailReport, IntPoint, Rgb8, RgbaImage,
    generate_auto_collider,
};
pub use validate::{check_palette_coherence, decode_png_rgba, run_content_guardrails};
