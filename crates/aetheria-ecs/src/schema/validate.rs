use super::json::canonicalize_json;
use crate::error::EcsError;
use serde_json::{Number, Value};

/// Merges a partial JSON patch into `current`, checks finiteness, validates against the
/// component's JSON Schema 2020-12 (rejecting unknown fields and type mismatches), and
/// returns the normalized canonical JSON value.
pub fn merge_and_validate_patch(
    current: &Value,
    patch: &Value,
    root_schema: &Value,
    component_name: &str,
) -> Result<Value, EcsError> {
    check_finite_json(patch, "$")?;

    let merged = match (current, patch) {
        (Value::Object(base), Value::Object(delta)) => {
            let mut combined = base.clone();
            for (k, v) in delta {
                combined.insert(k.clone(), v.clone());
            }
            Value::Object(combined)
        }
        (_, replacement) => replacement.clone(),
    };

    validate_against_schema(&merged, root_schema, root_schema, component_name, "$")?;
    Ok(canonicalize_json(&merged))
}

fn check_finite_json(value: &Value, path: &str) -> Result<(), EcsError> {
    match value {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && !f.is_finite()
            {
                return Err(EcsError::InvalidPatch(format!(
                    "non-finite float at {path}"
                )));
            }
            Ok(())
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                check_finite_json(item, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map {
                check_finite_json(v, &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
    }
}

fn resolve_json_ref<'a>(ref_str: &str, root: &'a Value) -> Option<&'a Value> {
    let pointer = ref_str.strip_prefix('#')?;
    if pointer.is_empty() {
        return Some(root);
    }
    root.pointer(pointer)
}

fn validate_against_schema(
    value: &Value,
    schema: &Value,
    root: &Value,
    component_name: &str,
    path: &str,
) -> Result<(), EcsError> {
    match schema {
        Value::Bool(true) => return Ok(()),
        Value::Bool(false) => {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` rejected value at {path}"
            )));
        }
        Value::Object(_) => {}
        _ => return Ok(()),
    }
    let Some(obj) = schema.as_object() else {
        return Ok(());
    };

    if let Some(Value::String(ref_str)) = obj.get("$ref") {
        let Some(target) = resolve_json_ref(ref_str, root) else {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` unresolved schema $ref `{ref_str}` at {path}"
            )));
        };
        return validate_against_schema(value, target, root, component_name, path);
    }

    if let Some(Value::Array(variants)) = obj.get("allOf") {
        for variant in variants {
            validate_against_schema(value, variant, root, component_name, path)?;
        }
    }

    if let Some(Value::Array(variants)) = obj.get("anyOf") {
        let ok = variants
            .iter()
            .any(|s| validate_against_schema(value, s, root, component_name, path).is_ok());
        if !ok {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` value at {path} matches no anyOf variant"
            )));
        }
    }

    if let Some(Value::Array(variants)) = obj.get("oneOf") {
        let matches = variants
            .iter()
            .filter(|s| validate_against_schema(value, s, root, component_name, path).is_ok())
            .count();
        if matches != 1 {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` value at {path} must match exactly one oneOf variant (matched {matches})"
            )));
        }
    }

    if let Some(const_val) = obj.get("const")
        && value != const_val
    {
        return Err(EcsError::InvalidPatch(format!(
            "`{component_name}` value at {path} must equal {const_val}"
        )));
    }

    if let Some(Value::Array(allowed)) = obj.get("enum")
        && !allowed.iter().any(|candidate| candidate == value)
    {
        return Err(EcsError::InvalidPatch(format!(
            "`{component_name}` value at {path} is not in allowed enum set"
        )));
    }

    if let Some(type_spec) = obj.get("type") {
        let type_ok = match type_spec {
            Value::String(expected) => matches_json_type(value, expected),
            Value::Array(expected_list) => expected_list
                .iter()
                .filter_map(Value::as_str)
                .any(|expected| matches_json_type(value, expected)),
            _ => true,
        };
        if !type_ok {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` type mismatch at {path}: expected {type_spec}, got {value}"
            )));
        }
    }

    if let Value::Number(n) = value {
        let Some(f) = n.as_f64() else {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` non-representable number at {path}"
            )));
        };
        if !f.is_finite() {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` non-finite float at {path}"
            )));
        }
        if let Some(min) = obj.get("minimum").and_then(Value::as_f64)
            && f < min
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` value {f} at {path} < minimum {min}"
            )));
        }
        if let Some(max) = obj.get("maximum").and_then(Value::as_f64)
            && f > max
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` value {f} at {path} > maximum {max}"
            )));
        }
        if let Some(ex_min) = obj.get("exclusiveMinimum").and_then(Value::as_f64)
            && f <= ex_min
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` value {f} at {path} <= exclusiveMinimum {ex_min}"
            )));
        }
        if let Some(ex_max) = obj.get("exclusiveMaximum").and_then(Value::as_f64)
            && f >= ex_max
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` value {f} at {path} >= exclusiveMaximum {ex_max}"
            )));
        }
        if let Some(format) = obj.get("format").and_then(Value::as_str) {
            validate_numeric_format(n, format, component_name, path)?;
        }
    }

    if let Value::String(s) = value {
        let len = s.chars().count() as u64;
        if let Some(min_len) = obj.get("minLength").and_then(Value::as_u64)
            && len < min_len
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` string at {path} shorter than minLength {min_len}"
            )));
        }
        if let Some(max_len) = obj.get("maxLength").and_then(Value::as_u64)
            && len > max_len
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` string at {path} longer than maxLength {max_len}"
            )));
        }
    }

    if let Value::Array(items) = value {
        if let Some(min_items) = obj.get("minItems").and_then(Value::as_u64)
            && (items.len() as u64) < min_items
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` array at {path} shorter than minItems {min_items}"
            )));
        }
        if let Some(max_items) = obj.get("maxItems").and_then(Value::as_u64)
            && (items.len() as u64) > max_items
        {
            return Err(EcsError::InvalidPatch(format!(
                "`{component_name}` array at {path} longer than maxItems {max_items}"
            )));
        }
        if let Some(item_schema) = obj.get("items") {
            for (i, item) in items.iter().enumerate() {
                validate_against_schema(
                    item,
                    item_schema,
                    root,
                    component_name,
                    &format!("{path}[{i}]"),
                )?;
            }
        }
    }

    if let Value::Object(map) = value {
        if let Some(Value::Array(required)) = obj.get("required") {
            for req in required.iter().filter_map(Value::as_str) {
                if !map.contains_key(req) {
                    return Err(EcsError::InvalidPatch(format!(
                        "`{component_name}` missing required field `{req}` at {path}"
                    )));
                }
            }
        }

        let props = obj.get("properties").and_then(Value::as_object);
        let additional = obj.get("additionalProperties");

        for (k, v) in map {
            let child_path = format!("{path}.{k}");
            if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                validate_against_schema(v, prop_schema, root, component_name, &child_path)?;
            } else {
                match additional {
                    Some(Value::Bool(true)) => {}
                    Some(extra_schema @ Value::Object(_)) => {
                        validate_against_schema(
                            v,
                            extra_schema,
                            root,
                            component_name,
                            &child_path,
                        )?;
                    }
                    Some(Value::Bool(false)) => {
                        return Err(EcsError::InvalidPatch(format!(
                            "`{component_name}` unknown field `{k}` at {path}"
                        )));
                    }
                    // Reject unknown fields by default on object schemas defining `properties`
                    // (strict patch contract per ADR-0007 §8.4).
                    None if props.is_some() => {
                        return Err(EcsError::InvalidPatch(format!(
                            "`{component_name}` unknown field `{k}` at {path}"
                        )));
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(())
}

fn matches_json_type(value: &Value, expected: &str) -> bool {
    match expected {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

fn validate_numeric_format(
    n: &Number,
    format: &str,
    component_name: &str,
    path: &str,
) -> Result<(), EcsError> {
    let invalid = |msg: &str| {
        Err(EcsError::InvalidPatch(format!(
            "`{component_name}` invalid {format} at {path}: {msg}"
        )))
    };
    match format {
        "uint8" => match n.as_u64() {
            Some(v) if v <= u64::from(u8::MAX) => Ok(()),
            _ => invalid("out of u8 range"),
        },
        "uint16" => match n.as_u64() {
            Some(v) if v <= u64::from(u16::MAX) => Ok(()),
            _ => invalid("out of u16 range"),
        },
        "uint32" => match n.as_u64() {
            Some(v) if v <= u64::from(u32::MAX) => Ok(()),
            _ => invalid("out of u32 range"),
        },
        "uint64" => match n.as_u64() {
            Some(_) => Ok(()),
            _ => invalid("out of u64 range"),
        },
        "int8" => match n.as_i64() {
            Some(v) if (i64::from(i8::MIN)..=i64::from(i8::MAX)).contains(&v) => Ok(()),
            _ => invalid("out of i8 range"),
        },
        "int16" => match n.as_i64() {
            Some(v) if (i64::from(i16::MIN)..=i64::from(i16::MAX)).contains(&v) => Ok(()),
            _ => invalid("out of i16 range"),
        },
        "int32" => match n.as_i64() {
            Some(v) if (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&v) => Ok(()),
            _ => invalid("out of i32 range"),
        },
        "int64" => match n.as_i64() {
            Some(_) => Ok(()),
            _ => invalid("out of i64 range"),
        },
        "float" => match n.as_f64() {
            Some(v) if (v as f32).is_finite() => Ok(()),
            _ => invalid("non-finite f32"),
        },
        "double" => match n.as_f64() {
            Some(v) if v.is_finite() => Ok(()),
            _ => invalid("non-finite f64"),
        },
        _ => Ok(()),
    }
}
