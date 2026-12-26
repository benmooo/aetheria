use super::types::FieldDiff;
use serde_json::{Map, Number, Value};
use std::collections::BTreeMap;

/// Recursively sorts all JSON object keys alphabetically without altering float sign bits.
#[must_use]
pub fn sort_json_keys(value: &Value) -> Value {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) | Value::Number(_) => value.clone(),
        Value::Array(items) => Value::Array(items.iter().map(sort_json_keys).collect()),
        Value::Object(map) => {
            let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), sort_json_keys(v));
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
    }
}

/// Recursively sorts all JSON object keys alphabetically and normalizes `-0.0` to `+0.0`.
#[must_use]
pub fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => value.clone(),
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                let norm = aetheria_math::canonicalize_f64(f);
                if norm.to_bits() != f.to_bits()
                    && let Some(pos_zero) = Number::from_f64(norm)
                {
                    return Value::Number(pos_zero);
                }
            }
            Value::Number(n.clone())
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_json).collect()),
        Value::Object(map) => {
            let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_json(v));
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
    }
}

/// Computes field-level structural differences between two canonical JSON values.
#[must_use]
pub fn diff_json_values(a: &Value, b: &Value) -> Vec<FieldDiff> {
    let mut out = Vec::new();
    diff_json_recursive(a, b, "", &mut out);
    out
}

fn diff_json_recursive(a: &Value, b: &Value, path: &str, out: &mut Vec<FieldDiff>) {
    if a == b {
        return;
    }
    match (a, b) {
        (Value::Object(ma), Value::Object(mb)) => {
            let mut keys: BTreeMap<&str, ()> = BTreeMap::new();
            for k in ma.keys() {
                keys.insert(k.as_str(), ());
            }
            for k in mb.keys() {
                keys.insert(k.as_str(), ());
            }
            for key in keys.into_keys() {
                let child_path = if path.is_empty() {
                    key.to_string()
                } else {
                    format!("{path}.{key}")
                };
                match (ma.get(key), mb.get(key)) {
                    (Some(va), Some(vb)) => diff_json_recursive(va, vb, &child_path, out),
                    (Some(va), None) => out.push(FieldDiff {
                        path: child_path,
                        from: va.clone(),
                        to: Value::Null,
                    }),
                    (None, Some(vb)) => out.push(FieldDiff {
                        path: child_path,
                        from: Value::Null,
                        to: vb.clone(),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(aa), Value::Array(ab)) if aa.len() == ab.len() => {
            for (i, (va, vb)) in aa.iter().zip(ab.iter()).enumerate() {
                let child_path = if path.is_empty() {
                    format!("[{i}]")
                } else {
                    format!("{path}[{i}]")
                };
                diff_json_recursive(va, vb, &child_path, out);
            }
        }
        _ => out.push(FieldDiff {
            path: path.to_string(),
            from: a.clone(),
            to: b.clone(),
        }),
    }
}
