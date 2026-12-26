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

/// Error returned when resolving prefab `extends` inheritance chains.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum PrefabInheritanceError {
    /// A prefab extends a parent ID that is not defined in the input map.
    #[error("prefab `{prefab}` extends unknown parent prefab `{parent}`")]
    MissingParent {
        /// Child prefab identifier.
        prefab: String,
        /// Missing parent prefab identifier.
        parent: String,
    },
    /// A cyclic `extends` chain was detected (including self-inheritance).
    #[error("cyclic prefab inheritance detected: {}", chain.join(" -> "))]
    CycleDetected {
        /// Cycle path starting and ending at the repeated prefab ID.
        chain: Vec<String>,
    },
    /// An `extends` chain exceeded [`MAX_PREFAB_INHERITANCE_DEPTH`].
    #[error("prefab `{prefab}` exceeds maximum inheritance depth {max_depth}")]
    MaxDepthExceeded {
        /// Child prefab identifier.
        prefab: String,
        /// Maximum allowed inheritance depth.
        max_depth: usize,
    },
}

/// Validates and returns the inheritance chain `[child, parent, ..., root]` for `id`.
fn resolve_chain<'a>(
    id: &str,
    extends_of: impl Fn(&str) -> Option<Option<&'a str>>,
) -> Result<Vec<String>, PrefabInheritanceError> {
    let mut chain: Vec<String> = vec![id.to_string()];
    let mut cursor = extends_of(id).flatten();

    while let Some(parent_id) = cursor {
        if let Some(pos) = chain.iter().position(|x| x == parent_id) {
            let mut cycle_path: Vec<String> = chain[pos..].to_vec();
            cycle_path.push(parent_id.to_string());
            return Err(PrefabInheritanceError::CycleDetected { chain: cycle_path });
        }

        let Some(parent_extends) = extends_of(parent_id) else {
            return Err(PrefabInheritanceError::MissingParent {
                prefab: id.to_string(),
                parent: parent_id.to_string(),
            });
        };

        let depth = chain.len();
        if depth > MAX_PREFAB_INHERITANCE_DEPTH {
            return Err(PrefabInheritanceError::MaxDepthExceeded {
                prefab: id.to_string(),
                max_depth: MAX_PREFAB_INHERITANCE_DEPTH,
            });
        }

        chain.push(parent_id.to_string());
        cursor = parent_extends;
    }

    Ok(chain)
}

/// Recursively merges TOML `child` over `parent` so child fields override parent fields
/// while preserving untouched parent keys. Non-table values replace the parent value.
fn merge_toml_values(parent: &toml::Value, child: &toml::Value) -> toml::Value {
    match (parent, child) {
        (toml::Value::Table(p_map), toml::Value::Table(c_map)) => {
            let mut merged = p_map.clone();
            for (key, c_val) in c_map {
                let next = match merged.get(key) {
                    Some(p_val) => merge_toml_values(p_val, c_val),
                    None => c_val.clone(),
                };
                merged.insert(key.clone(), next);
            }
            toml::Value::Table(merged)
        }
        _ => child.clone(),
    }
}

/// Recursively merges JSON `child` over `parent` so child object fields override
/// parent fields while preserving untouched parent keys. Non-object values replace.
fn merge_json_values(parent: Value, child: Value) -> Value {
    match (parent, child) {
        (Value::Object(p_map), Value::Object(c_map)) => {
            let mut sorted: BTreeMap<String, Value> = p_map.into_iter().collect();
            for (key, c_val) in c_map {
                let next = match sorted.remove(&key) {
                    Some(p_val) => merge_json_values(p_val, c_val),
                    None => c_val,
                };
                sorted.insert(key, next);
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        (_, c_val) => c_val,
    }
}

/// Resolves single- and multi-level `extends` inheritance chains across a map of
/// [`PrefabDef`]s using deterministic child-overrides-parent field merging.
///
/// Validates missing parents, cycles (including self-extends), and
/// [`MAX_PREFAB_INHERITANCE_DEPTH`].
pub fn resolve_prefab_inheritance(
    prefabs: &BTreeMap<String, PrefabDef>,
) -> Result<BTreeMap<String, PrefabDef>, PrefabInheritanceError> {
    let mut resolved = BTreeMap::new();
    for (id, def) in prefabs {
        let chain = resolve_chain(id, |key| {
            prefabs.get(key).map(|entry| entry.extends.as_deref())
        })?;
        let mut merged_components: BTreeMap<String, toml::Value> = BTreeMap::new();
        for ancestor_id in chain.iter().rev() {
            let ancestor = &prefabs[ancestor_id];
            for (comp_name, comp_val) in &ancestor.components {
                let merged_val = match merged_components.get(comp_name) {
                    Some(parent_val) => merge_toml_values(parent_val, comp_val),
                    None => comp_val.clone(),
                };
                merged_components.insert(comp_name.clone(), merged_val);
            }
        }
        resolved.insert(
            id.clone(),
            PrefabDef {
                extends: def.extends.clone(),
                components: merged_components,
            },
        );
    }
    Ok(resolved)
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

        let chain = match resolve_chain(id, |key| raw.get(key).map(|r| r.def.extends.as_deref())) {
            Ok(chain) => chain,
            Err(PrefabInheritanceError::CycleDetected { chain }) => {
                out.push(Diagnostic::new(
                    &entry.file,
                    line,
                    col,
                    "ERR_PREFAB_CYCLE",
                    DiagnosticSeverity::Error,
                    format!(
                        "Cyclic prefab inheritance detected: {}.",
                        chain.join(" -> ")
                    ),
                    "Break the `extends` cycle so prefabs form an acyclic hierarchy.",
                ));
                continue;
            }
            Err(PrefabInheritanceError::MissingParent { parent, .. }) => {
                out.push(Diagnostic::new(
                    &entry.file,
                    line,
                    col,
                    "missing_prefab_ref",
                    DiagnosticSeverity::Error,
                    format!("Prefab `{id}` extends unknown parent prefab `{parent}`."),
                    format!(
                        "Define [prefab.{parent}] in prefabs/*.toml or update `extends` on `{id}`."
                    ),
                ));
                continue;
            }
            Err(PrefabInheritanceError::MaxDepthExceeded { max_depth, .. }) => {
                out.push(Diagnostic::new(
                    &entry.file,
                    line,
                    col,
                    "prefab_inheritance_depth",
                    DiagnosticSeverity::Error,
                    format!("Prefab `{id}` exceeds maximum inheritance depth {max_depth}."),
                    "Flatten the prefab hierarchy so `extends` chains have depth <= 8.",
                ));
                continue;
            }
        };

        // Merge components from root ancestor down to child (child overrides parent fields).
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
                let merged_val = match merged_json.remove(comp_name) {
                    Some(parent_val) => merge_json_values(parent_val, json_val),
                    None => json_val,
                };
                merged_json.insert(comp_name.clone(), merged_val);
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
