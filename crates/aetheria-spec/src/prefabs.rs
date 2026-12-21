//! `prefabs/*.toml` parsing, inheritance resolution, cycle/depth checks, and schema validation.

use std::collections::BTreeMap;

use aetheria_ecs::SchemaRegistry;
use aetheria_ecs::schema::{canonicalize_json, merge_and_validate_patch};
use aetheria_math::canonicalize_f64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col};

/// Maximum allowed prefab `extends` inheritance chain depth (`docs/specs/file-formats.md` §3).
pub const MAX_PREFAB_INHERITANCE_DEPTH: usize = 8;

/// Raw TOML prefab file (`prefabs/*.toml`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefabFile {
    /// Map of prefab ID to definition.
    #[serde(default)]
    pub prefab: BTreeMap<String, PrefabDef>,
}

/// Raw `[prefab.<id>]` definition.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefabDef {
    /// Optional single-inheritance parent prefab ID.
    #[serde(default)]
    pub extends: Option<String>,
    /// Map of canonical component name to TOML value payload.
    #[serde(default)]
    pub components: BTreeMap<String, toml::Value>,
}

/// Compiled, inheritance-resolved, `postcard`-safe prefab definition.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompiledPrefab {
    /// Prefab identifier.
    pub id: String,
    /// Optional direct parent prefab ID.
    pub extends: Option<String>,
    /// Resolved canonical key-sorted JSON payload strings keyed by canonical component name.
    pub components: BTreeMap<String, String>,
}

/// Source-tracked raw prefab entry prior to inheritance resolution.
pub(crate) struct RawPrefabEntry {
    pub file: String,
    pub source: String,
    pub def: PrefabDef,
}

/// Converts a `toml::Value` into a canonical finite `serde_json::Value`, rejecting `NaN`/`Inf`
/// and normalizing `-0.0` to `+0.0`.
pub(crate) fn toml_to_finite_json(value: &toml::Value, path: &str) -> Result<Value, String> {
    match value {
        toml::Value::String(s) => Ok(Value::String(s.clone())),
        toml::Value::Integer(i) => Ok(Value::Number(Number::from(*i))),
        toml::Value::Float(f) => {
            if !f.is_finite() {
                return Err(format!("non-finite float `{f}` at `{path}`"));
            }
            let norm = canonicalize_f64(*f);
            Number::from_f64(norm)
                .map(Value::Number)
                .ok_or_else(|| format!("unrepresentable float `{f}` at `{path}`"))
        }
        toml::Value::Boolean(b) => Ok(Value::Bool(*b)),
        toml::Value::Datetime(dt) => Ok(Value::String(dt.to_string())),
        toml::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (idx, item) in items.iter().enumerate() {
                out.push(toml_to_finite_json(item, &format!("{path}[{idx}]"))?);
            }
            Ok(Value::Array(out))
        }
        toml::Value::Table(table) => {
            let mut sorted: BTreeMap<&str, Value> = BTreeMap::new();
            for (k, v) in table {
                sorted.insert(k.as_str(), toml_to_finite_json(v, &format!("{path}.{k}"))?);
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.to_string(), v);
            }
            Ok(Value::Object(out))
        }
    }
}

/// Unwraps `{ "value": [...] }` shorthand when a component schema expects a JSON array
/// (matches `docs/specs/file-formats.md` §3).
fn maybe_unwrap_value_shorthand(val: Value, schema: &Value) -> Value {
    let expects_array = schema
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t == "array");
    if expects_array
        && let Value::Object(ref map) = val
        && map.len() == 1
        && let Some(inner @ Value::Array(_)) = map.get("value")
    {
        return inner.clone();
    }
    val
}

/// Resolves prefab inheritance chains, checks cycles and max depth, converts components
/// to canonical JSON (rejecting non-finite floats), and validates components against
/// `registry` when provided.
pub(crate) fn compile_prefabs(
    raw: &BTreeMap<String, RawPrefabEntry>,
    registry: Option<&SchemaRegistry>,
    out: &mut Vec<Diagnostic>,
) -> BTreeMap<String, CompiledPrefab> {
    let mut compiled = BTreeMap::new();

    for (id, entry) in raw {
        let (line, col) = find_line_col(&entry.source, id);

        // Walk `extends` chain collecting ancestors from child -> root.
        let mut chain: Vec<String> = vec![id.clone()];
        let mut cursor = entry.def.extends.as_deref();
        let mut valid_chain = true;

        while let Some(parent_id) = cursor {
            if let Some(pos) = chain.iter().position(|x| x == parent_id) {
                let mut cycle_path: Vec<&str> = chain[pos..].iter().map(String::as_str).collect();
                cycle_path.push(parent_id);
                out.push(Diagnostic::new(
                    &entry.file,
                    line,
                    col,
                    "ERR_PREFAB_CYCLE",
                    DiagnosticSeverity::Error,
                    format!(
                        "Cyclic prefab inheritance detected: {}.",
                        cycle_path.join(" -> ")
                    ),
                    "Break the `extends` cycle so prefabs form an acyclic hierarchy.",
                ));
                valid_chain = false;
                break;
            }

            let Some(parent) = raw.get(parent_id) else {
                out.push(Diagnostic::new(
                    &entry.file,
                    line,
                    col,
                    "missing_prefab_ref",
                    DiagnosticSeverity::Error,
                    format!("Prefab `{id}` extends unknown parent prefab `{parent_id}`."),
                    format!(
                        "Define [prefab.{parent_id}] in prefabs/*.toml or update `extends` on `{id}`."
                    ),
                ));
                valid_chain = false;
                break;
            };

            let depth = chain.len();
            if depth > MAX_PREFAB_INHERITANCE_DEPTH {
                out.push(Diagnostic::new(
                    &entry.file,
                    line,
                    col,
                    "prefab_inheritance_depth",
                    DiagnosticSeverity::Error,
                    format!(
                        "Prefab `{id}` exceeds maximum inheritance depth {MAX_PREFAB_INHERITANCE_DEPTH}."
                    ),
                    "Flatten the prefab hierarchy so `extends` chains have depth <= 8.",
                ));
                valid_chain = false;
                break;
            }

            chain.push(parent_id.to_string());
            cursor = parent.def.extends.as_deref();
        }

        if !valid_chain {
            continue;
        }

        // Merge components from root ancestor down to child (child overrides parent key).
        let mut merged_json: BTreeMap<String, Value> = BTreeMap::new();
        let mut failed_component = false;

        for ancestor_id in chain.iter().rev() {
            let ancestor = &raw[ancestor_id];
            for (comp_name, raw_val) in &ancestor.def.components {
                let (cline, ccol) = find_line_col(&ancestor.source, comp_name);
                let json_val = match toml_to_finite_json(raw_val, comp_name) {
                    Ok(v) => v,
                    Err(msg) => {
                        out.push(Diagnostic::new(
                            &ancestor.file,
                            cline,
                            ccol,
                            "non_finite_float",
                            DiagnosticSeverity::Error,
                            format!("Prefab `{ancestor_id}` component `{comp_name}`: {msg}."),
                            "Replace NaN/Inf values with finite numbers.",
                        ));
                        failed_component = true;
                        continue;
                    }
                };
                merged_json.insert(comp_name.clone(), json_val);
            }
        }

        if failed_component {
            continue;
        }

        let mut canonical_components: BTreeMap<String, String> = BTreeMap::new();
        for (comp_name, raw_val) in merged_json {
            let validated_val = if let Some(reg) = registry {
                let Some(meta) = reg.get_by_name(&comp_name) else {
                    let (cline, ccol) = find_line_col(&entry.source, &comp_name);
                    out.push(Diagnostic::new(
                        &entry.file,
                        cline,
                        ccol,
                        "unknown_component",
                        DiagnosticSeverity::Error,
                        format!("Prefab `{id}` references unregistered component `{comp_name}`."),
                        "Register the component in SchemaRegistry or fix the component name.",
                    ));
                    continue;
                };
                let candidate = maybe_unwrap_value_shorthand(raw_val, &meta.json_schema);
                match merge_and_validate_patch(
                    &Value::Null,
                    &candidate,
                    &meta.json_schema,
                    &comp_name,
                ) {
                    Ok(clean) => clean,
                    Err(err) => {
                        let (cline, ccol) = find_line_col(&entry.source, &comp_name);
                        out.push(Diagnostic::new(
                            &entry.file,
                            cline,
                            ccol,
                            "component_schema_mismatch",
                            DiagnosticSeverity::Error,
                            format!("Prefab `{id}` invalid component `{comp_name}`: {err}."),
                            "Update the component fields to match its JSON Schema 2020-12 definition.",
                        ));
                        continue;
                    }
                }
            } else {
                canonicalize_json(&raw_val)
            };

            match serde_json::to_string(&validated_val) {
                Ok(encoded) => {
                    canonical_components.insert(comp_name, encoded);
                }
                Err(err) => {
                    out.push(Diagnostic::new(
                        &entry.file,
                        line,
                        col,
                        "component_encode_error",
                        DiagnosticSeverity::Error,
                        format!("Prefab `{id}` failed to encode component `{comp_name}`: {err}."),
                        "Ensure component fields serialize cleanly as canonical JSON.",
                    ));
                }
            }
        }

        compiled.insert(
            id.clone(),
            CompiledPrefab {
                id: id.clone(),
                extends: entry.def.extends.clone(),
                components: canonical_components,
            },
        );
    }

    compiled
}
