//! Parameter and result types for `audio.inspect` and `ui.validate` commands (Horizon 4).

use aetheria_spec::Diagnostic;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Params for `audio.inspect`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioInspectParams {
    /// Optional project directory path containing `tables/audio.toml` (and optional `assets/manifest.toml`).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional relative path to the audio table TOML inside `project_path` (defaults to `"tables/audio.toml"`).
    #[serde(default)]
    pub table_path: Option<String>,
    /// Optional inline `tables/audio.toml` TOML content (overrides disk reading when provided).
    #[serde(default)]
    pub table_toml: Option<String>,
    /// Optional inline `assets/manifest.toml` TOML content for cross-checking asset references.
    #[serde(default)]
    pub manifest_toml: Option<String>,
    /// When `true`, runs a deterministic dry-run cue dispatch through `NullAudioBackend`.
    #[serde(default)]
    pub dry_run: bool,
    /// Optional cue IDs to trigger during `dry_run` (defaults to all declared cues in sorted order).
    #[serde(default)]
    pub dry_run_cues: Option<Vec<String>>,
    /// Optional presentation seed for `AudioPlanner` during `dry_run`.
    #[serde(default)]
    pub dry_run_seed: Option<u64>,
    /// Optional listener world position `[x, y]` during `dry_run` (defaults to `[0.0, 0.0]`).
    #[serde(default)]
    pub listener: Option<[f32; 2]>,
}

/// Summary row for a single `[cue.<id>]` entry returned by `audio.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioCueSummary {
    /// Cue identifier.
    pub id: String,
    /// Manifest asset ID.
    pub asset: String,
    /// Target mixer bus.
    pub bus: aetheria_audio::AudioBus,
    /// Linear gain multiplier.
    pub gain: f32,
    /// Presentation-only pitch jitter range.
    pub pitch_jitter: f32,
    /// Minimum retrigger debounce interval in milliseconds.
    pub min_interval_ms: u32,
    /// Maximum concurrent active voices.
    pub max_voices: u32,
    /// Spatial attenuation falloff radius (`0.0` = non-spatial).
    pub spatial_falloff_radius: f32,
}

/// Summary row for a single `[bgm.<id>]` entry returned by `audio.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BgmTrackSummary {
    /// Track identifier.
    pub id: String,
    /// Manifest asset ID.
    pub asset: String,
    /// Target mixer bus.
    pub bus: aetheria_audio::AudioBus,
    /// Linear gain multiplier.
    pub gain: f32,
    /// Whether the track loops continuously.
    pub looping: bool,
    /// Default crossfade duration in milliseconds.
    pub crossfade_ms: u32,
}

/// Result for `audio.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioInspectResult {
    /// `true` iff no blocking (`error`/`fatal`) diagnostics occurred.
    pub ok: bool,
    /// Mixer bus gains parsed from `[buses]` (or defaults on parse error).
    pub buses: aetheria_audio::AudioBusesSpec,
    /// Declared SFX cues sorted deterministically by ID.
    pub cues: Vec<AudioCueSummary>,
    /// Declared BGM tracks sorted deterministically by ID.
    pub bgm: Vec<BgmTrackSummary>,
    /// Structured validation diagnostics sorted deterministically.
    pub diagnostics: Vec<Diagnostic>,
    /// Recorded dry-run audio events from `NullAudioBackend` (present when `dry_run == true`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run_events: Option<Vec<aetheria_audio::RecordedAudioEvent>>,
}

/// Params for `ui.validate`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiValidateParams {
    /// Optional project directory path containing `ui/*.toml` (and optional `i18n/en.toml`).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional relative path to a single UI screen TOML inside `project_path`.
    #[serde(default)]
    pub screen_path: Option<String>,
    /// Optional relative directory inside `project_path` to scan for `*.toml` screens (defaults to `"ui"`).
    #[serde(default)]
    pub ui_dir: Option<String>,
    /// Optional inline `ui/*.toml` screen TOML content (overrides disk screen scanning).
    #[serde(default)]
    pub screen_toml: Option<String>,
    /// Optional inline primary locale TOML content.
    #[serde(default)]
    pub locale_toml: Option<String>,
    /// Optional inline fallback locale TOML content.
    #[serde(default)]
    pub fallback_locale_toml: Option<String>,
    /// Optional relative path to a primary locale TOML inside `project_path`.
    #[serde(default)]
    pub locale_path: Option<String>,
    /// Optional target viewport width in pixels (default `640`).
    #[serde(default)]
    pub viewport_w: Option<u32>,
    /// Optional target viewport height in pixels (default `360`).
    #[serde(default)]
    pub viewport_h: Option<u32>,
    /// Optional center gameplay safe-zone percentage (default `50`).
    #[serde(default)]
    pub center_zone_pct: Option<u8>,
    /// Optional maximum allowed center safe-zone occlusion percentage (default `15.0`).
    #[serde(default)]
    pub max_center_occlusion_pct: Option<f32>,
    /// Optional JSON data context string evaluated for dynamic binding layout/clipping checks.
    #[serde(default)]
    pub context_json: Option<String>,
}

/// Structured diagnostic entry returned by `ui.validate`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiScreenDiagnostic {
    /// Source file path or `"<inline>"`.
    pub file: String,
    /// Optional parsed screen ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_id: Option<String>,
    /// Diagnostic severity (`warning` or `error`).
    pub severity: aetheria_ui::UiDiagnosticSeverity,
    /// Machine-readable diagnostic code (`snake_case`).
    pub code: String,
    /// Optional primary widget ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_id: Option<String>,
    /// Human-readable message.
    pub message: String,
}

/// Per-screen summary returned inside `ui.validate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiScreenValidationSummary {
    /// Source file path or `"<inline>"`.
    pub file: String,
    /// Screen identifier.
    pub screen_id: String,
    /// `true` iff zero error diagnostics occurred for this screen.
    pub ok: bool,
    /// Percentage (`0.0..=100.0`) of the center gameplay safe zone occluded by visible widgets.
    pub center_occlusion_pct: f32,
    /// Missing i18n keys (sorted, deduplicated).
    pub missing_i18n_keys: Vec<String>,
    /// Out-of-bounds widget IDs (sorted, deduplicated).
    pub out_of_bounds_widgets: Vec<String>,
    /// Widget IDs with clipped text (sorted, deduplicated).
    pub clipped_text_widgets: Vec<String>,
    /// Overlapping interactive button pairs.
    pub overlapping_button_pairs: Vec<(String, String)>,
    /// Number of emitted `UiDrawCmd` commands from layout solving.
    pub draw_command_count: usize,
    /// Diagnostics scoped to this screen.
    pub diagnostics: Vec<UiScreenDiagnostic>,
}

/// Result for `ui.validate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiValidateResult {
    /// `true` iff every validated screen had zero error diagnostics.
    pub ok: bool,
    /// Per-screen validation summaries in deterministic order.
    pub screens: Vec<UiScreenValidationSummary>,
    /// Maximum `center_occlusion_pct` observed across validated screens.
    pub center_occlusion_pct: f32,
    /// Aggregated diagnostics across all validated screens and input files.
    pub diagnostics: Vec<UiScreenDiagnostic>,
}
