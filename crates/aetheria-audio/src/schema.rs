//! `tables/audio.toml` schema, parser, JSON Schema generator, and structured validator.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_spec::{
    AssetManifest, Diagnostic, DiagnosticSeverity, find_line_col, toml_error_to_diagnostic,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::backend::AudioBus;

const MAX_ALLOWED_GAIN: f32 = 2.0;

fn default_master_gain() -> f32 {
    1.0
}

fn default_bgm_gain() -> f32 {
    0.7
}

fn default_sfx_gain() -> f32 {
    0.9
}

fn default_ui_gain() -> f32 {
    0.8
}

fn default_unit_gain() -> f32 {
    1.0
}

fn default_sfx_bus() -> AudioBus {
    AudioBus::Sfx
}

fn default_bgm_bus() -> AudioBus {
    AudioBus::Bgm
}

fn default_max_voices() -> u32 {
    4
}

fn default_true() -> bool {
    true
}

/// Top-level `tables/audio.toml` specification (Horizons 4–7 Execution Spec §2.1).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioTableSpec {
    /// Mixer bus default gains.
    #[serde(default)]
    pub buses: AudioBusesSpec,
    /// Sound effect cue definitions keyed by cue ID (`[cue.<id>]`).
    #[serde(default)]
    pub cue: BTreeMap<String, AudioCueDef>,
    /// Background music track definitions keyed by track ID (`[bgm.<id>]`).
    #[serde(default)]
    pub bgm: BTreeMap<String, BgmTrackDef>,
}

/// `[buses]` mixer configuration in `tables/audio.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioBusesSpec {
    /// Master output linear gain (default `1.0`).
    #[serde(default = "default_master_gain")]
    pub master_gain: f32,
    /// Background music linear gain (default `0.7`).
    #[serde(default = "default_bgm_gain")]
    pub bgm_gain: f32,
    /// Sound effects linear gain (default `0.9`).
    #[serde(default = "default_sfx_gain")]
    pub sfx_gain: f32,
    /// User interface sound linear gain (default `0.8`).
    #[serde(default = "default_ui_gain")]
    pub ui_gain: f32,
}

impl Default for AudioBusesSpec {
    fn default() -> Self {
        Self {
            master_gain: default_master_gain(),
            bgm_gain: default_bgm_gain(),
            sfx_gain: default_sfx_gain(),
            ui_gain: default_ui_gain(),
        }
    }
}

impl AudioBusesSpec {
    /// Returns the configured linear gain for `bus`.
    #[must_use]
    pub const fn gain_for(&self, bus: AudioBus) -> f32 {
        match bus {
            AudioBus::Master => self.master_gain,
            AudioBus::Bgm => self.bgm_gain,
            AudioBus::Sfx => self.sfx_gain,
            AudioBus::Ui => self.ui_gain,
        }
    }
}

/// `[cue.<id>]` definition inside `tables/audio.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioCueDef {
    /// Asset ID referencing `assets/manifest.toml`.
    pub asset: String,
    /// Target mixer bus (default `"sfx"`).
    #[serde(default = "default_sfx_bus")]
    pub bus: AudioBus,
    /// Per-cue linear gain multiplier (default `1.0`).
    #[serde(default = "default_unit_gain")]
    pub gain: f32,
    /// Presentation-only pitch randomization range `+/- pitch_jitter` (default `0.0`).
    #[serde(default)]
    pub pitch_jitter: f32,
    /// Minimum milliseconds between consecutive triggers of this cue (default `0`).
    #[serde(default)]
    pub min_interval_ms: u32,
    /// Maximum concurrent active voices allowed for this cue (default `4`).
    #[serde(default = "default_max_voices")]
    pub max_voices: u32,
    /// Spatial attenuation radius in world units (`0.0` = non-spatial).
    #[serde(default)]
    pub spatial_falloff_radius: f32,
}

/// `[bgm.<id>]` definition inside `tables/audio.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BgmTrackDef {
    /// Asset ID referencing `assets/manifest.toml`.
    pub asset: String,
    /// Target mixer bus (default `"bgm"`).
    #[serde(default = "default_bgm_bus")]
    pub bus: AudioBus,
    /// Per-track linear gain multiplier (default `0.7`).
    #[serde(default = "default_bgm_gain")]
    pub gain: f32,
    /// Whether the track loops continuously (default `true`).
    #[serde(default = "default_true")]
    pub looping: bool,
    /// Default crossfade duration in milliseconds when switching to this track.
    #[serde(default)]
    pub crossfade_ms: u32,
}

/// Parses a `tables/audio.toml` document into an [`AudioTableSpec`].
pub fn parse_audio_table(file: &str, source: &str) -> Result<AudioTableSpec, Vec<Diagnostic>> {
    toml::from_str::<AudioTableSpec>(source).map_err(|err| {
        vec![toml_error_to_diagnostic(
            file,
            source,
            &err,
            "audio_toml_parse",
        )]
    })
}

/// Validates an [`AudioTableSpec`] and returns canonically sorted structured [`Diagnostic`]s.
#[must_use]
pub fn validate_audio_table(file: &str, source: &str, table: &AudioTableSpec) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();

    validate_gain_field(
        file,
        source,
        "master_gain",
        "buses.master_gain",
        table.buses.master_gain,
        &mut diagnostics,
    );
    validate_gain_field(
        file,
        source,
        "bgm_gain",
        "buses.bgm_gain",
        table.buses.bgm_gain,
        &mut diagnostics,
    );
    validate_gain_field(
        file,
        source,
        "sfx_gain",
        "buses.sfx_gain",
        table.buses.sfx_gain,
        &mut diagnostics,
    );
    validate_gain_field(
        file,
        source,
        "ui_gain",
        "buses.ui_gain",
        table.buses.ui_gain,
        &mut diagnostics,
    );

    for (cue_id, cue) in &table.cue {
        let (line, col) = find_line_col(source, cue_id);
        if cue_id.trim().is_empty() {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "empty_cue_id",
                DiagnosticSeverity::Error,
                "Audio cue ID must not be empty.",
                "Provide a non-empty key under [cue.<id>].",
            ));
        }
        if cue.asset.trim().is_empty() {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "empty_audio_asset_ref",
                DiagnosticSeverity::Error,
                format!("Audio cue `{cue_id}` has an empty asset reference."),
                "Set `asset` to a valid ID from assets/manifest.toml.",
            ));
        }
        validate_gain_field(
            file,
            source,
            cue_id,
            &format!("cue.{cue_id}.gain"),
            cue.gain,
            &mut diagnostics,
        );
        if !cue.pitch_jitter.is_finite() || cue.pitch_jitter < 0.0 || cue.pitch_jitter >= 1.0 {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_pitch_jitter",
                DiagnosticSeverity::Error,
                format!(
                    "Audio cue `{cue_id}` pitch_jitter `{}` must be finite and in [0.0, 1.0).",
                    cue.pitch_jitter
                ),
                "Set pitch_jitter between 0.0 and 0.5 (typical range: 0.03–0.08).",
            ));
        } else if cue.pitch_jitter > 0.5 {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "extreme_pitch_jitter",
                DiagnosticSeverity::Warn,
                format!(
                    "Audio cue `{cue_id}` pitch_jitter `{}` exceeds 0.5 and may distort playback.",
                    cue.pitch_jitter
                ),
                "Consider lowering pitch_jitter to <= 0.5.",
            ));
        }
        if cue.max_voices == 0 {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_max_voices",
                DiagnosticSeverity::Error,
                format!("Audio cue `{cue_id}` max_voices must be at least 1."),
                "Set max_voices to 1 or higher (typical range: 2–8).",
            ));
        }
        if !cue.spatial_falloff_radius.is_finite() || cue.spatial_falloff_radius < 0.0 {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_spatial_falloff",
                DiagnosticSeverity::Error,
                format!(
                    "Audio cue `{cue_id}` spatial_falloff_radius `{}` must be finite and >= 0.0.",
                    cue.spatial_falloff_radius
                ),
                "Use 0.0 for non-spatial sounds or a positive world-unit radius.",
            ));
        }
    }

    for (track_id, track) in &table.bgm {
        let (line, col) = find_line_col(source, track_id);
        if track_id.trim().is_empty() {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "empty_bgm_id",
                DiagnosticSeverity::Error,
                "BGM track ID must not be empty.",
                "Provide a non-empty key under [bgm.<id>].",
            ));
        }
        if track.asset.trim().is_empty() {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "empty_audio_asset_ref",
                DiagnosticSeverity::Error,
                format!("BGM track `{track_id}` has an empty asset reference."),
                "Set `asset` to a valid ID from assets/manifest.toml.",
            ));
        }
        validate_gain_field(
            file,
            source,
            track_id,
            &format!("bgm.{track_id}.gain"),
            track.gain,
            &mut diagnostics,
        );
    }

    diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    diagnostics
}

/// Validates an [`AudioTableSpec`] and cross-checks all referenced asset IDs against
/// an [`AssetManifest`].
#[must_use]
pub fn validate_audio_table_with_manifest(
    file: &str,
    source: &str,
    table: &AudioTableSpec,
    manifest: &AssetManifest,
) -> Vec<Diagnostic> {
    let mut diagnostics = validate_audio_table(file, source, table);
    let mut manifest_kinds: BTreeMap<&str, &str> = BTreeMap::new();
    let mut seen_ids: BTreeSet<&str> = BTreeSet::new();
    for entry in &manifest.asset {
        seen_ids.insert(entry.id.as_str());
        manifest_kinds.insert(entry.id.as_str(), entry.kind.as_str());
    }

    for (cue_id, cue) in &table.cue {
        if cue.asset.trim().is_empty() {
            continue;
        }
        let (line, col) = find_line_col(source, &cue.asset);
        if !seen_ids.contains(cue.asset.as_str()) {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "unknown_audio_asset",
                DiagnosticSeverity::Error,
                format!(
                    "Audio cue `{cue_id}` references missing manifest asset `{}`.",
                    cue.asset
                ),
                "Add the asset entry to assets/manifest.toml or fix the `asset` ID.",
            ));
        } else if let Some(&kind) = manifest_kinds.get(cue.asset.as_str())
            && kind != "audio"
        {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "unexpected_audio_asset_kind",
                DiagnosticSeverity::Warn,
                format!(
                    "Audio cue `{cue_id}` references asset `{}` with kind `{kind}` (expected `audio`).",
                    cue.asset
                ),
                "Set the asset entry `kind = \"audio\"` in assets/manifest.toml.",
            ));
        }
    }

    for (track_id, track) in &table.bgm {
        if track.asset.trim().is_empty() {
            continue;
        }
        let (line, col) = find_line_col(source, &track.asset);
        if !seen_ids.contains(track.asset.as_str()) {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "unknown_audio_asset",
                DiagnosticSeverity::Error,
                format!(
                    "BGM track `{track_id}` references missing manifest asset `{}`.",
                    track.asset
                ),
                "Add the asset entry to assets/manifest.toml or fix the `asset` ID.",
            ));
        } else if let Some(&kind) = manifest_kinds.get(track.asset.as_str())
            && kind != "audio"
        {
            diagnostics.push(Diagnostic::new(
                file,
                line,
                col,
                "unexpected_audio_asset_kind",
                DiagnosticSeverity::Warn,
                format!(
                    "BGM track `{track_id}` references asset `{}` with kind `{kind}` (expected `audio`).",
                    track.asset
                ),
                "Set the asset entry `kind = \"audio\"` in assets/manifest.toml.",
            ));
        }
    }

    diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    diagnostics
}

fn validate_gain_field(
    file: &str,
    source: &str,
    needle: &str,
    field_label: &str,
    gain: f32,
    out: &mut Vec<Diagnostic>,
) {
    let (line, col) = find_line_col(source, needle);
    if !gain.is_finite() || gain < 0.0 || gain > MAX_ALLOWED_GAIN {
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_audio_gain",
            DiagnosticSeverity::Error,
            format!("{field_label} `{gain}` must be finite and in [0.0, {MAX_ALLOWED_GAIN}]."),
            "Use a linear gain between 0.0 (silent) and 1.0 (unity), max 2.0.",
        ));
    } else if gain > 1.0 {
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "audio_gain_above_unity",
            DiagnosticSeverity::Warn,
            format!("{field_label} `{gain}` exceeds 1.0 and may clip during mixing."),
            "Keep linear gains <= 1.0 unless intentional headroom compensation is used.",
        ));
    }
}

/// Generates the JSON Schema 2020-12 document for [`AudioTableSpec`] (`schemars` 1.0).
#[must_use]
pub fn audio_table_json_schema() -> schemars::Schema {
    schemars::schema_for!(AudioTableSpec)
}
