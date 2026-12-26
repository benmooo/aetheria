//! Browser script bridge capability allowlist, budget enforcement, and intent validator exports.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use aetheria_math::canonicalize_f32;
use aetheria_script::{
    DEFAULT_FUEL_PER_TICK, DEFAULT_MAX_CUES_PER_TICK, DEFAULT_MAX_EVENT_BYTES,
    DEFAULT_MAX_EVENTS_PER_TICK, DEFAULT_MAX_LINEAR_MEMORY_BYTES, DEFAULT_MAX_PATCHES_PER_TICK,
    DEFAULT_MAX_QUERY_RESULTS, DEFAULT_MAX_UI_SIGNALS_PER_TICK, ScriptCapability,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::memory::{read_utf8_slice, with_state};

fn default_max_event_bytes() -> usize {
    DEFAULT_MAX_EVENT_BYTES
}

fn default_max_query_results() -> u32 {
    DEFAULT_MAX_QUERY_RESULTS
}

#[derive(Debug, Deserialize)]
struct ScriptEntityIdInput {
    index: u32,
    #[serde(rename = "gen")]
    generation: u32,
}

#[derive(Debug, Deserialize)]
struct ScriptIntentCandidateInput {
    kind: String,
    #[serde(default)]
    script_priority: i32,
    invocation_order: Option<u32>,
    entity_id: Option<ScriptEntityIdInput>,
    #[serde(default)]
    floats: BTreeMap<String, Value>,
    payload_json: Option<String>,
    max_results: Option<u32>,
    level_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ScriptIntentValidateInput {
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default = "default_max_event_bytes")]
    max_event_bytes: usize,
    #[serde(default = "default_max_query_results")]
    max_query_results: u32,
    #[serde(default)]
    intents: Vec<ScriptIntentCandidateInput>,
}

fn required_capability_for_intent_kind(kind: &str) -> Option<ScriptCapability> {
    match kind {
        "get_pos" | "get_hp_bp" | "get_input" | "get_component_json" | "query_radius"
        | "query_aabb" | "query_tag" => Some(ScriptCapability::ReadWorld),
        "patch_component_json" => Some(ScriptCapability::MutateWorld),
        "apply_impulse" => Some(ScriptCapability::ApplyImpulse),
        "spawn_prefab" => Some(ScriptCapability::SpawnPrefab),
        "despawn" => Some(ScriptCapability::Despawn),
        "request_level_transition" => Some(ScriptCapability::LevelFlow),
        "emit_event" => Some(ScriptCapability::EmitEvent),
        "emit_cue" | "emit_cue_at" => Some(ScriptCapability::EmitCue),
        "emit_ui_signal" => Some(ScriptCapability::EmitUiSignal),
        "rng_next_u32" => Some(ScriptCapability::Rng),
        _ => None,
    }
}

fn parse_intent_f32(val: &Value) -> Result<f32, &'static str> {
    match val {
        Value::Number(num) => num
            .as_f64()
            .map(|v| v as f32)
            .ok_or("number is not representable as f32"),
        Value::String(s) => match s.as_str() {
            "NaN" | "nan" => Ok(f32::NAN),
            "Infinity" | "+Infinity" | "inf" | "+inf" => Ok(f32::INFINITY),
            "-Infinity" | "-inf" => Ok(f32::NEG_INFINITY),
            other => other.parse::<f32>().map_err(|_| "invalid float string"),
        },
        _ => Err("expected number or float literal string"),
    }
}

/// Emits the canonical `aetheria:sim@0.2.0` script capability allowlist and host limits JSON.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_script_capabilities_json() -> usize {
    let report = json!({
        "wit_package": "aetheria:sim@0.2.0",
        "host_module": "aetheria_host",
        "capabilities": [
            ScriptCapability::ReadWorld.as_str(),
            ScriptCapability::MutateWorld.as_str(),
            ScriptCapability::ApplyImpulse.as_str(),
            ScriptCapability::SpawnPrefab.as_str(),
            ScriptCapability::Despawn.as_str(),
            ScriptCapability::LevelFlow.as_str(),
            ScriptCapability::EmitEvent.as_str(),
            ScriptCapability::EmitCue.as_str(),
            ScriptCapability::EmitUiSignal.as_str(),
            ScriptCapability::Rng.as_str(),
        ],
        "aliases": {
            "spawn": ScriptCapability::SpawnPrefab.as_str(),
            "cues": ScriptCapability::EmitCue.as_str(),
            "ui_signals": ScriptCapability::EmitUiSignal.as_str(),
        },
        "limits": {
            "max_query_results": DEFAULT_MAX_QUERY_RESULTS,
            "max_event_bytes": DEFAULT_MAX_EVENT_BYTES,
            "max_events_per_tick": DEFAULT_MAX_EVENTS_PER_TICK,
            "max_cues_per_tick": DEFAULT_MAX_CUES_PER_TICK,
            "max_ui_signals_per_tick": DEFAULT_MAX_UI_SIGNALS_PER_TICK,
            "max_patches_per_tick": DEFAULT_MAX_PATCHES_PER_TICK,
            "default_fuel_per_tick": DEFAULT_FUEL_PER_TICK,
            "max_linear_memory_bytes": DEFAULT_MAX_LINEAR_MEMORY_BYTES,
        },
        "intent_sort_key": [
            "script_priority",
            "invocation_order",
            "entity_id.index",
            "entity_id.gen",
        ],
    });
    with_state(|s| s.set_result_json(&report))
}

/// Validates a batch of script intents against ADR-0010 §3 capabilities, finite-float
/// canonicalization, bounded caps, and canonical `(script_priority, invocation_order, EntityId)`
/// sorting without mutating simulation state.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_script_validate_intent_json(
    json_ptr: *const u8,
    json_len: usize,
) -> usize {
    let raw = match read_utf8_slice(json_ptr, json_len) {
        Ok(s) => s,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let input: ScriptIntentValidateInput = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            return with_state(|s| {
                s.set_error(&format!("invalid script intent validation JSON: {err}"))
            });
        }
    };

    let effective_max_query = input.max_query_results.min(DEFAULT_MAX_QUERY_RESULTS);
    let effective_max_event_bytes = if input.max_event_bytes == 0 {
        DEFAULT_MAX_EVENT_BYTES
    } else {
        input.max_event_bytes.min(DEFAULT_MAX_EVENT_BYTES)
    };

    let mut allowed = std::collections::BTreeSet::new();
    let mut diagnostics: Vec<Value> = Vec::new();
    let mut error_codes: Vec<String> = Vec::new();
    let mut push_error = |code: &str, diag: Value| {
        if !error_codes.iter().any(|c| c == code) {
            error_codes.push(code.to_string());
        }
        diagnostics.push(diag);
    };

    for cap_name in &input.capabilities {
        if let Some(cap) = ScriptCapability::parse(cap_name) {
            allowed.insert(cap);
        } else {
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "capability": cap_name,
                    "message": format!("unknown script capability `{cap_name}`"),
                }),
            );
        }
    }

    let mut accepted: Vec<((i32, u32, EntityId), Value)> = Vec::new();

    for (idx, item) in input.intents.iter().enumerate() {
        let mut item_ok = true;
        let invocation_order = item.invocation_order.unwrap_or(idx as u32);
        let entity_id = item
            .entity_id
            .as_ref()
            .map_or(EntityId::INVALID, |e| EntityId::new(e.index, e.generation));

        match required_capability_for_intent_kind(&item.kind) {
            Some(req_cap) => {
                if !allowed.contains(&req_cap) {
                    item_ok = false;
                    push_error(
                        "ERR_CAPABILITY_DENIED",
                        json!({
                            "severity": "error",
                            "code": "ERR_CAPABILITY_DENIED",
                            "index": idx,
                            "capability": req_cap.as_str(),
                            "message": format!(
                                "ERR_CAPABILITY_DENIED: intent `{}` requires capability `{}`",
                                item.kind,
                                req_cap.as_str()
                            ),
                        }),
                    );
                }
            }
            None => {
                item_ok = false;
                push_error(
                    "ERR_INVALID_SCRIPT",
                    json!({
                        "severity": "error",
                        "code": "ERR_INVALID_SCRIPT",
                        "index": idx,
                        "message": format!("unknown intent kind `{}`", item.kind),
                    }),
                );
            }
        }

        let mut normalized_floats = serde_json::Map::new();
        for (field, raw_val) in &item.floats {
            match parse_intent_f32(raw_val) {
                Ok(v) if !v.is_finite() => {
                    item_ok = false;
                    let bits = format!("0x{:08x}", v.to_bits());
                    push_error(
                        "script_invalid_float",
                        json!({
                            "severity": "error",
                            "code": "script_invalid_float",
                            "index": idx,
                            "field": field,
                            "value_bits": bits,
                            "message": format!(
                                "script_invalid_float: non-finite float in `{field}` (bits {bits})"
                            ),
                        }),
                    );
                }
                Ok(v) => {
                    let norm = canonicalize_f32(v);
                    normalized_floats.insert(field.clone(), json!(norm));
                }
                Err(msg) => {
                    item_ok = false;
                    push_error(
                        "ERR_INVALID_SCRIPT",
                        json!({
                            "severity": "error",
                            "code": "ERR_INVALID_SCRIPT",
                            "index": idx,
                            "field": field,
                            "message": format!("invalid float field `{field}`: {msg}"),
                        }),
                    );
                }
            }
        }

        if item.kind == "query_radius"
            && let Some(r) = normalized_floats.get("radius").and_then(Value::as_f64)
            && r < 0.0
        {
            item_ok = false;
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "index": idx,
                    "field": "radius",
                    "message": "query_radius radius must be non-negative",
                }),
            );
        }

        if item.kind == "query_aabb"
            && let (Some(min_x), Some(min_y), Some(max_x), Some(max_y)) = (
                normalized_floats.get("min_x").and_then(Value::as_f64),
                normalized_floats.get("min_y").and_then(Value::as_f64),
                normalized_floats.get("max_x").and_then(Value::as_f64),
                normalized_floats.get("max_y").and_then(Value::as_f64),
            )
            && (min_x > max_x || min_y > max_y)
        {
            item_ok = false;
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "index": idx,
                    "message": format!("query_aabb has inverted bounds ({min_x},{min_y})..({max_x},{max_y})"),
                }),
            );
        }

        if item.kind == "request_level_transition"
            && item.level_id.as_deref().unwrap_or("").is_empty()
        {
            item_ok = false;
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "index": idx,
                    "field": "level_id",
                    "message": "request_level_transition level_id must be non-empty",
                }),
            );
        }

        let mut canonical_payload: Option<String> = None;
        if let Some(payload) = item.payload_json.as_deref() {
            if payload.len() > effective_max_event_bytes {
                item_ok = false;
                push_error(
                    "ERR_PAYLOAD_TOO_LARGE",
                    json!({
                        "severity": "error",
                        "code": "ERR_PAYLOAD_TOO_LARGE",
                        "index": idx,
                        "message": format!(
                            "ERR_PAYLOAD_TOO_LARGE: payload {} bytes exceeds limit {effective_max_event_bytes}",
                            payload.len()
                        ),
                    }),
                );
            } else if matches!(
                item.kind.as_str(),
                "patch_component_json" | "emit_ui_signal"
            ) {
                match serde_json::from_str::<Value>(payload) {
                    Ok(parsed) => {
                        let canon = aetheria_ecs::schema::canonicalize_json(&parsed);
                        canonical_payload = serde_json::to_string(&canon).ok();
                    }
                    Err(err) => {
                        item_ok = false;
                        push_error(
                            "ERR_INVALID_SCRIPT",
                            json!({
                                "severity": "error",
                                "code": "ERR_INVALID_SCRIPT",
                                "index": idx,
                                "field": "payload_json",
                                "message": format!("invalid JSON payload for `{}`: {err}", item.kind),
                            }),
                        );
                    }
                }
            } else {
                canonical_payload = Some(payload.to_string());
            }
        }

        if item_ok {
            let mut entry = json!({
                "script_priority": item.script_priority,
                "invocation_order": invocation_order,
                "entity_id": {
                    "index": entity_id.index,
                    "gen": entity_id.r#gen,
                },
                "kind": item.kind,
                "floats": normalized_floats,
            });
            if let Some(max_res) = item.max_results {
                entry["clamped_max_results"] = json!(max_res.min(effective_max_query));
            }
            if let Some(payload) = canonical_payload {
                entry["payload_json"] = json!(payload);
            }
            accepted.push(((item.script_priority, invocation_order, entity_id), entry));
        }
    }

    accepted.sort_by_key(|(key, _)| *key);
    let canonical_intents: Vec<Value> = accepted.into_iter().map(|(_, v)| v).collect();

    let report = json!({
        "ok": error_codes.is_empty(),
        "error_codes": error_codes,
        "diagnostics": diagnostics,
        "canonical_intents": canonical_intents,
        "clamped_max_query_results": effective_max_query,
        "max_event_bytes": effective_max_event_bytes,
    });
    with_state(|s| s.set_result_json(&report))
}
