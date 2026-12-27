//! Parameter and result types for `perceive.*` and `slice.*` commands.

use aetheria_sim::InputFrame;
use aetheria_verify::ReplayBranchReport;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// perceive.*
// ---------------------------------------------------------------------------

/// Params for `perceive.digest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDigestParams {
    /// Target session identifier.
    pub world_id: String,
    /// Soft token budget target (default `600`).
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
    /// Spatial focus radius in world units (default `192.0`).
    #[serde(default = "default_focus_radius")]
    pub focus_radius: f32,
    /// Include static wall tiles when `true`.
    #[serde(default)]
    pub include_static: bool,
}

const fn default_max_tokens() -> usize {
    600
}

const fn default_focus_radius() -> f32 {
    192.0
}

/// Result for `perceive.digest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDigestResult {
    /// Serialized Tier-0 `SemanticDigest` JSON.
    pub digest: Value,
}

/// Params for `perceive.frame`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveFrameParams {
    /// Target session identifier.
    pub world_id: String,
    /// Output image width in pixels.
    #[serde(default = "default_frame_width")]
    pub width: u32,
    /// Output image height in pixels.
    #[serde(default = "default_frame_height")]
    pub height: u32,
    /// Optional `LayerMask` bitflags override (defaults to `LayerMask::DEFAULT_DEBUG`).
    #[serde(default)]
    pub layer_mask: Option<u32>,
    /// When `true`, embeds the encoded PNG bytes as standard base64 in `png_base64`.
    #[serde(default)]
    pub include_png_base64: bool,
    /// Render backend selector: `"cpu"` (default) or `"wgpu"`.
    #[serde(default)]
    pub backend: Option<String>,
    /// Optional `PostFxConfig` preset when using `"wgpu"`:
    /// `"crisp_debug"`, `"studio_default"`, or `"cinematic_dungeon"`.
    #[serde(default)]
    pub postfx_preset: Option<String>,
}

const fn default_frame_width() -> u32 {
    320
}

const fn default_frame_height() -> u32 {
    240
}

/// Result for `perceive.frame`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveFrameResult {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Encoded PNG byte length.
    pub png_bytes: usize,
    /// Canonical `BLAKE3` digest of rendered PNG bytes.
    pub png_blake3: String,
    /// Number of `DrawList` commands rendered.
    pub draw_command_count: usize,
    /// Identifier of the backend that produced this frame (e.g., `"cpu_tiny_skia"` or `"wgpu:<adapter>"`).
    pub backend_used: String,
    /// Standard base64-encoded PNG bytes (present when `include_png_base64 == true`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_base64: Option<String>,
}

/// Params for `perceive.diff`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDiffParams {
    /// Baseline RGBA8 pixels.
    pub baseline_rgba: Vec<u8>,
    /// Candidate RGBA8 pixels.
    pub candidate_rgba: Vec<u8>,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Per-channel delta tolerance (`2` default).
    #[serde(default = "default_channel_tolerance")]
    pub channel_tolerance: u8,
    /// Maximum allowed diff percentage (`0.0` default for Tier 1).
    #[serde(default)]
    pub max_diff_pct: f64,
}

const fn default_channel_tolerance() -> u8 {
    2
}

/// Result for `perceive.diff`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDiffResult {
    /// Serialized `VisualDiffReport` JSON (without raw diff pixels).
    pub report: Value,
}

// ---------------------------------------------------------------------------
// slice.*
// ---------------------------------------------------------------------------

/// Params for `slice.export`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceExportParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional output directory inside project root.
    #[serde(default)]
    pub output_dir: Option<String>,
}

/// Result for `slice.export`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceExportResult {
    /// Bundle manifest describing level, hashes, and wasm32 target metadata.
    pub manifest: Value,
    /// Resolved bundle path when written.
    pub bundle_path: Option<String>,
    /// Canonical replay log bundled with the slice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay: Option<aetheria_sim::ReplayLog>,
    /// Entry-point viewer filename inside the bundle (`"index.html"`).
    pub viewer_url: String,
    /// Expected files belonging to the standalone slice bundle.
    pub files: Vec<String>,
}

/// Params for `slice.compare`.
///
/// Supports two modes:
/// 1. Classic two-session A/B comparison: supply both `world_id_a` and `world_id_b`.
/// 2. Counterfactual branch comparison: supply `world_id` (plus optional `fork_tick`,
///    `horizon_ticks`, `baseline_inputs`, and `branch_inputs`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceCompareParams {
    /// First loaded session identifier (classic two-session mode).
    #[serde(default)]
    pub world_id_a: Option<String>,
    /// Second loaded session identifier (classic two-session mode).
    #[serde(default)]
    pub world_id_b: Option<String>,
    /// Target session identifier for single-world counterfactual branch comparison.
    #[serde(default)]
    pub world_id: Option<String>,
    /// Simulation tick at which to fork baseline and counterfactual branches (defaults to current tick).
    #[serde(default)]
    pub fork_tick: Option<u64>,
    /// Number of ticks to step both branches after `fork_tick` (defaults to `60`).
    #[serde(default)]
    pub horizon_ticks: Option<u64>,
    /// Per-tick quantized input frames for the baseline branch (defaults to empty).
    #[serde(default)]
    pub baseline_inputs: Option<Vec<InputFrame>>,
    /// Per-tick quantized input frames for the counterfactual branch (defaults to empty).
    #[serde(default)]
    pub branch_inputs: Option<Vec<InputFrame>>,
}

/// Result for `slice.compare`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceCompareResult {
    /// Deterministic metric deltas between variant A and variant B.
    pub metric_deltas: Value,
    /// PNG BLAKE3 digest for variant A.
    pub png_hash_a: String,
    /// PNG BLAKE3 digest for variant B.
    pub png_hash_b: String,
    /// Counterfactual replay branch comparison report (present in counterfactual `world_id` mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_report: Option<ReplayBranchReport>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use schemars::schema_for;
    use serde_json::json;

    #[test]
    fn slice_compare_params_deserializes_classic_and_counterfactual_modes() {
        let classic: SliceCompareParams = serde_json::from_value(json!({
            "world_id_a": "w_0001",
            "world_id_b": "w_0002"
        }))
        .expect("classic params");
        assert_eq!(classic.world_id_a.as_deref(), Some("w_0001"));
        assert_eq!(classic.world_id_b.as_deref(), Some("w_0002"));
        assert!(classic.world_id.is_none());

        let cf: SliceCompareParams = serde_json::from_value(json!({
            "world_id": "w_0001",
            "fork_tick": 10,
            "horizon_ticks": 30,
            "baseline_inputs": [{ "player_id": 0, "move_x": 1, "move_y": 0, "aim_x": 0, "aim_y": 0, "buttons": 0 }],
            "branch_inputs": [{ "player_id": 0, "move_x": -1, "move_y": 0, "aim_x": 0, "aim_y": 0, "buttons": 4 }]
        }))
        .expect("counterfactual params");
        assert_eq!(cf.world_id.as_deref(), Some("w_0001"));
        assert_eq!(cf.fork_tick, Some(10));
        assert_eq!(cf.horizon_ticks, Some(30));
        assert_eq!(cf.baseline_inputs.as_ref().map(Vec::len), Some(1));
        assert_eq!(cf.branch_inputs.as_ref().map(Vec::len), Some(1));

        let schema = serde_json::to_value(schema_for!(SliceCompareParams)).expect("schema");
        let props = schema["properties"].as_object().expect("properties");
        assert!(props.contains_key("world_id_a"));
        assert!(props.contains_key("world_id_b"));
        assert!(props.contains_key("world_id"));
        assert!(props.contains_key("fork_tick"));
        assert!(props.contains_key("horizon_ticks"));
        assert!(props.contains_key("baseline_inputs"));
        assert!(props.contains_key("branch_inputs"));
    }
}
