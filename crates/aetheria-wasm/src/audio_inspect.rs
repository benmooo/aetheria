//! Deterministic audio table validation export.

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::memory::{read_utf8_slice, with_state};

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
fn default_max_voices() -> u32 {
    4
}

#[derive(Debug, Deserialize)]
struct AudioBusesInput {
    #[serde(default = "default_master_gain")]
    master_gain: f32,
    #[serde(default = "default_bgm_gain")]
    bgm_gain: f32,
    #[serde(default = "default_sfx_gain")]
    sfx_gain: f32,
    #[serde(default = "default_ui_gain")]
    ui_gain: f32,
}

impl Default for AudioBusesInput {
    fn default() -> Self {
        Self {
            master_gain: default_master_gain(),
            bgm_gain: default_bgm_gain(),
            sfx_gain: default_sfx_gain(),
            ui_gain: default_ui_gain(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct AudioCueInput {
    asset: String,
    #[serde(default = "default_unit_gain")]
    gain: f32,
    #[serde(default)]
    pitch_jitter: f32,
    #[serde(default = "default_max_voices")]
    max_voices: u32,
    #[serde(default)]
    spatial_falloff_radius: f32,
}

#[derive(Debug, Deserialize)]
struct AudioBgmInput {
    asset: String,
    #[serde(default = "default_bgm_gain")]
    gain: f32,
}

#[derive(Debug, Default, Deserialize)]
struct AudioTableInput {
    #[serde(default)]
    buses: AudioBusesInput,
    #[serde(default)]
    cue: BTreeMap<String, AudioCueInput>,
    #[serde(default)]
    bgm: BTreeMap<String, AudioBgmInput>,
}

fn check_audio_gain(label: &str, gain: f32, diags: &mut Vec<Value>, has_error: &mut bool) {
    if !gain.is_finite() || !(0.0..=2.0).contains(&gain) {
        *has_error = true;
        diags.push(json!({
            "severity": "error",
            "code": "invalid_audio_gain",
            "message": format!("{label} `{gain}` must be finite and in [0.0, 2.0]"),
        }));
    } else if gain > 1.0 {
        diags.push(json!({
            "severity": "warning",
            "code": "audio_gain_above_unity",
            "message": format!("{label} `{gain}` exceeds 1.0 and may clip"),
        }));
    }
}

/// Validates a `tables/audio.toml`-shaped JSON table deterministically (zero sim mutation).
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_audio_inspect_json(json_ptr: *const u8, json_len: usize) -> usize {
    let raw = match read_utf8_slice(json_ptr, json_len) {
        Ok(s) => s,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let table: AudioTableInput = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            return with_state(|s| s.set_error(&format!("invalid audio table JSON: {err}")));
        }
    };

    let mut diags = Vec::new();
    let mut has_error = false;
    check_audio_gain(
        "buses.master_gain",
        table.buses.master_gain,
        &mut diags,
        &mut has_error,
    );
    check_audio_gain(
        "buses.bgm_gain",
        table.buses.bgm_gain,
        &mut diags,
        &mut has_error,
    );
    check_audio_gain(
        "buses.sfx_gain",
        table.buses.sfx_gain,
        &mut diags,
        &mut has_error,
    );
    check_audio_gain(
        "buses.ui_gain",
        table.buses.ui_gain,
        &mut diags,
        &mut has_error,
    );

    for (id, cue) in &table.cue {
        if id.trim().is_empty() || cue.asset.trim().is_empty() {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "empty_audio_asset_ref",
                "message": format!("cue `{id}` must have non-empty id and asset"),
            }));
        }
        check_audio_gain(
            &format!("cue.{id}.gain"),
            cue.gain,
            &mut diags,
            &mut has_error,
        );
        if !cue.pitch_jitter.is_finite() || cue.pitch_jitter < 0.0 || cue.pitch_jitter >= 1.0 {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "invalid_pitch_jitter",
                "message": format!("cue `{id}` pitch_jitter `{}` must be in [0.0, 1.0)", cue.pitch_jitter),
            }));
        } else if cue.pitch_jitter > 0.5 {
            diags.push(json!({
                "severity": "warning",
                "code": "extreme_pitch_jitter",
                "message": format!("cue `{id}` pitch_jitter `{}` exceeds 0.5", cue.pitch_jitter),
            }));
        }
        if cue.max_voices == 0 {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "invalid_max_voices",
                "message": format!("cue `{id}` max_voices must be >= 1"),
            }));
        }
        if !cue.spatial_falloff_radius.is_finite() || cue.spatial_falloff_radius < 0.0 {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "invalid_spatial_falloff",
                "message": format!("cue `{id}` spatial_falloff_radius must be finite and >= 0"),
            }));
        }
    }

    for (id, track) in &table.bgm {
        if id.trim().is_empty() || track.asset.trim().is_empty() {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "empty_audio_asset_ref",
                "message": format!("bgm `{id}` must have non-empty id and asset"),
            }));
        }
        check_audio_gain(
            &format!("bgm.{id}.gain"),
            track.gain,
            &mut diags,
            &mut has_error,
        );
    }

    let report = json!({
        "ok": !has_error,
        "cue_count": table.cue.len(),
        "bgm_count": table.bgm.len(),
        "bus_gains": {
            "master": canonicalize_f32(table.buses.master_gain),
            "bgm": canonicalize_f32(table.buses.bgm_gain),
            "sfx": canonicalize_f32(table.buses.sfx_gain),
            "ui": canonicalize_f32(table.buses.ui_gain),
        },
        "diagnostics": diags,
    });
    with_state(|s| s.set_result_json(&report))
}
