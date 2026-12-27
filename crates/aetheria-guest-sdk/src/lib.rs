//! Ergonomic, zero-`unsafe`, `wasm32`-portable Guest SDK for Aetheria `aetheria:sim@0.2.0`
//! gameplay scripts.
//!
//! Provides:
//! - [`GuestPlugin`]: high-level lifecycle trait (`on_load` / `on_tick`) receiving a typed
//!   [`GuestHost`] handle.
//! - [`GuestHost`]: typed wrapper over `&mut dyn ScriptHostApi` with serde JSON component
//!   inspection/patching, bounded persistent KV helpers, spatial/ray/shape queries, bus event
//!   reading, and deterministic mutation intents.
//! - [`GuestAdapter`], [`define_guest_plugin!`], and [`export_guest_plugin!`]: zero-`unsafe`
//!   bridges generating [`StaticGuestPlugin`] implementations for [`aetheria_script::StaticPluginHost`]
//!   and [`aetheria_script::ScriptRegistry`].

pub mod host;
pub mod macros;

pub use aetheria_ecs::EntityId;
pub use aetheria_math::Vec2;
pub use aetheria_script::{
    ScriptAabb, ScriptBusEvent, ScriptCastShape, ScriptError, ScriptHostApi, ScriptInputState,
    ScriptRaycastHit, ScriptShapeCastHit, StaticGuestPlugin,
};
pub use host::{GuestCodecError, GuestHost};
pub use macros::GuestAdapter;

/// High-level guest script plugin trait backed by [`GuestHost`] (WIT `aetheria:sim@0.2.0`).
pub trait GuestPlugin: Send + Sync {
    /// Invoked once when entering or loading `level_id`.
    fn on_load(&mut self, host: &mut GuestHost<'_>, level_id: &str) -> Result<(), ScriptError> {
        let _ = (host, level_id);
        Ok(())
    }

    /// Invoked once per deterministic simulation tick.
    fn on_tick(
        &mut self,
        host: &mut GuestHost<'_>,
        tick: u64,
        dt_ticks: u32,
    ) -> Result<(), ScriptError>;
}

/// Returns this crate's canonical workspace name.
#[must_use]
pub const fn crate_name() -> &'static str {
    "aetheria-guest-sdk"
}
