//! Shared helpers for [`super::SessionManager`] command handlers.

use std::path::{Path, PathBuf};

use aetheria_ecs::{EntityId, World};
use aetheria_sim::{REPLAY_FORMAT_VERSION, ReplayCheckpoint, ReplayLog, SimRunner};
use aetheria_ui::{LocaleTable, UiDiagnosticSeverity};
use aetheria_verify::StudioRole;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{EMBEDDED_BLUEPRINT_URI, WorldSession};
use crate::commands::UiScreenDiagnostic;
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;

pub(super) fn resolve_optional_project_root(
    raw_project: Option<&str>,
) -> Result<Option<PathBuf>, ProtocolError> {
    let Some(raw) = raw_project else {
        return Ok(None);
    };
    if raw == EMBEDDED_BLUEPRINT_URI {
        return Ok(None);
    }
    let root = Path::new(raw);
    let canon = std::fs::canonicalize(root).map_err(|err| {
        ProtocolError::path_escape(format!("Invalid project_path `{raw}`: {err}"))
    })?;
    if !canon.is_dir() {
        return Err(ProtocolError::invalid_params(format!(
            "project_path `{raw}` is not a directory"
        )));
    }
    Ok(Some(canon))
}

pub(super) fn load_optional_locale(
    canon_root: Option<&Path>,
    inline_toml: Option<&str>,
    explicit_rel: Option<&str>,
    default_rel: &str,
    diagnostics: &mut Vec<UiScreenDiagnostic>,
) -> Result<Option<LocaleTable>, ProtocolError> {
    if let Some(src) = inline_toml {
        return match LocaleTable::from_toml_str(src) {
            Ok(t) => Ok(Some(t)),
            Err(err) => {
                diagnostics.push(UiScreenDiagnostic {
                    file: "<inline_locale>".to_string(),
                    screen_id: None,
                    severity: UiDiagnosticSeverity::Error,
                    code: "locale_parse".to_string(),
                    widget_id: None,
                    message: err.to_string(),
                });
                Ok(None)
            }
        };
    }

    let Some(root) = canon_root else {
        return Ok(None);
    };
    let rel = explicit_rel.unwrap_or(default_rel);
    let resolved = validate_scoped_path(root, Path::new(rel))?;
    if !resolved.is_file() {
        if explicit_rel.is_some() {
            diagnostics.push(UiScreenDiagnostic {
                file: rel.to_string(),
                screen_id: None,
                severity: UiDiagnosticSeverity::Error,
                code: "missing_locale".to_string(),
                widget_id: None,
                message: format!("Locale file `{rel}` not found inside project root."),
            });
        }
        return Ok(None);
    }
    let src = std::fs::read_to_string(&resolved).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("Failed reading locale `{rel}`: {err}"),
        )
    })?;
    match LocaleTable::from_toml_str(&src) {
        Ok(t) => Ok(Some(t)),
        Err(err) => {
            diagnostics.push(UiScreenDiagnostic {
                file: rel.to_string(),
                screen_id: None,
                severity: UiDiagnosticSeverity::Error,
                code: "locale_parse".to_string(),
                widget_id: None,
                message: err.to_string(),
            });
            Ok(None)
        }
    }
}

pub(super) fn parse_params<T: DeserializeOwned>(value: Value) -> Result<T, ProtocolError> {
    serde_json::from_value(value)
        .map_err(|err| ProtocolError::invalid_params(format!("Invalid params: {err}")))
}

pub(super) fn to_val<T: Serialize>(value: T) -> Result<Value, ProtocolError> {
    serde_json::to_value(value)
        .map_err(|err| ProtocolError::new(ErrorCode::ErrInternal, err.to_string()))
}

pub(super) fn build_replay_log(s: &WorldSession) -> ReplayLog {
    let total_ticks = s.sim.tick().as_u64();
    let final_hash = s.sim.last_hash().to_hex();
    let mut checkpoints = s.recorded_checkpoints.clone();
    if checkpoints.last().is_none_or(|c| c.tick != total_ticks) {
        checkpoints.push(ReplayCheckpoint {
            tick: total_ticks,
            hash: final_hash,
        });
    }
    ReplayLog {
        format_version: REPLAY_FORMAT_VERSION,
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
        blueprint: s.sim.project().manifest.project.blueprint.clone(),
        spec_hash: s.sim.project().spec_hash.to_hex(),
        script_hashes: s
            .sim
            .scripts()
            .script_hashes()
            .into_iter()
            .map(|(k, v)| (k, v.to_hex()))
            .collect(),
        level_id: s.level_id.clone(),
        seed: s.seed,
        tick_hz: s.sim.project().manifest.simulation.tick_hz,
        total_ticks,
        hold_mode: s.recorded_inputs.hold_mode,
        inputs: s.recorded_inputs.to_replay_entries(),
        expected_checkpoints: checkpoints,
        expected_violations: Vec::new(),
    }
}

/// Standard RFC 4648 base64 encoder (zero external dependency).
pub(super) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Standard RFC 4648 base64 decoder (zero external dependency).
pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, &'static str> {
    fn val(b: u8) -> Result<u8, &'static str> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("unexpected base64 character"),
        }
    }

    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return Err("base64 length must be a multiple of 4");
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

pub(super) fn parse_studio_role(raw: &str) -> Result<StudioRole, ProtocolError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "systems" => Ok(StudioRole::Systems),
        "level_design" | "level-design" | "leveldesign" => Ok(StudioRole::LevelDesign),
        "balance" => Ok(StudioRole::Balance),
        "qa" => Ok(StudioRole::Qa),
        other => Err(ProtocolError::invalid_params(format!(
            "unknown studio role `{other}` (expected systems|level_design|balance|qa)"
        ))),
    }
}

pub(super) fn entity_component_names(world: &World, entity: EntityId) -> Vec<String> {
    let mut names = Vec::new();
    for meta in world.registry().iter() {
        if world
            .get_component_json(entity, meta.canonical_name)
            .ok()
            .flatten()
            .is_some()
        {
            names.push(meta.canonical_name.to_string());
        }
    }
    names.sort();
    names
}
