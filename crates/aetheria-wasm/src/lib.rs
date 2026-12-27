//! Zero-glue `extern "C"` WebAssembly slice export for Aetheria (`AKA-184` + `AKA-192`).
//!
//! Compiles directly via `cargo build --target wasm32-unknown-unknown --release -p aetheria-wasm`
//! with zero `wasm-bindgen-cli` runtime glue. Supports multiple concurrent world handles
//! (enabling side-by-side Variant A vs Variant B comparison in the Director Console).

mod apkg;
mod audio_inspect;
mod knobs_bench;
mod memory;
mod profiler;
mod render_frame;
mod render_scene;
mod render_scene_types;
mod rollback;
mod script_bridge;
mod state;
mod ui_validate;

#[cfg(test)]
mod tests;

const DEFAULT_LEVEL_ID: &str = "floor_01_hub";
const DEFAULT_PLAYER_DIAMETER: f32 = 12.0;
const MAX_RENDER_DIM: u32 = 2048;
/// Matches `viewer/src/engine/webrtcTransport.ts` `DEFAULT_MAX_PACKET_BYTES`.
const DEFAULT_MAX_PACKET_BYTES: usize = 1200;
/// Matches `viewer/src/engine/webrtcTransport.ts` `DEFAULT_MAX_RECV_QUEUE`.
const DEFAULT_MAX_RECV_QUEUE: usize = 1024;
const DEFAULT_MAX_SEND_QUEUE: usize = 1024;

pub use apkg::aetheria_load_apkg;
pub use audio_inspect::aetheria_audio_inspect_json;
pub use knobs_bench::{
    aetheria_export_replay, aetheria_patch_knob, aetheria_run_benchmark,
    aetheria_verify_reachability,
};
pub use memory::{aetheria_alloc, aetheria_dealloc, aetheria_result_ptr, aetheria_rgba_ptr};
pub use profiler::{
    profiler_disable, profiler_enable, profiler_export_summary_json, profiler_export_trace_json,
};
pub use render_frame::{aetheria_render_hud_frame, aetheria_render_rgba};
pub use render_scene::export_render_scene_json;
pub use rollback::{
    net_session_create, net_session_destroy, net_session_drain_send, net_session_poll_events,
    net_session_push_recv, net_session_step,
};
pub use script_bridge::{aetheria_script_capabilities_json, aetheria_script_validate_intent_json};
pub use state::{
    aetheria_create_world, aetheria_destroy_world, aetheria_get_digest, aetheria_get_draw_list,
    aetheria_get_knobs, aetheria_rewind, aetheria_step,
};
pub use ui_validate::aetheria_ui_validate_json;
