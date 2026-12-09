//! JSON-schema validation used by `WP_Block_Type::prepare_attributes_for_render()`:
//! a port of `rest_validate_value_from_schema()` and its helpers from
//! wp-includes/rest-api.php. Values are interpreted with PHP semantics (maps keyed
//! `0..n-1` are lists, numeric strings are numbers, ...).
//!
//! Error codes match WordPress; messages are the English WordPress messages.

// Results carry rf-core's `WpError` as-is, mirroring WordPress' WP_Error returns.
#![allow(clippy::result_large_err)]

use rf_core::{Value, WpError};
use serde_json::Map;

fn type_err(param: &str, ty: &str) -> WpError {
    WpError::with_data("rest_invalid_type", format!("{param} is not of type {ty}."), serde_json::json!({ "param": param }))
}

/// PHP `is_numeric()` for a value.
pub fn value_is_numeric(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => rf_core::php::is_numeric(s),
        _ => false,
    }
}

fn value_as_f64(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        Value::Bool(b) => *b as i64 as f64,
        _ => 0.0,
    }
}

/// `rest_is_boolean()`.
pub fn rest_is_boolean(v: &Value) -> bool {
    match v {
        Value::Bool(_) => true,
        Value::String(s) => matches!(s.to_ascii_lowercase().as_str(), "false" | "true" | "0" | "1"),
        Value::Number(n) => n.as_i64().is_some_and(|i| i == 0 || i == 1) && !n.is_f64(),
        _ => false,
    }
}

/// `rest_is_integer()`.
pub fn rest_is_integer(v: &Value) -> bool {
    match v {
        Value::Number(n) if !n.is_f64() => true,
        Value::String(s) => {
            // `/^\s*[+-]?[0-9]+\s*$/`
            let t = s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'));
            let d = t.strip_prefix(['+', '-']).unwrap_or(t);
            if !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()) {
                return true;
            }
            if !rf_core::php::is_numeric(s) {
                return false;
            }
            let f = rf_core::php::floatval(s.trim());
            f.floor() == f
        }
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            f.floor() == f
        }
        _ => false,
    }
}

/// `wp_parse_list()` for a scalar.
fn wp_parse_list_scalar(v: &Value) -> Vec<Value> {
    let s = rf_core::php::to_php_string(v);
    s.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|p| !p.is_empty()).map(|p| Value::String(p.to_string())).collect()
}

fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::Bool(_) | Value::Number(_) | Value::String(_))
}

/// `wp_is_numeric_array()` for a value.
fn wp_is_numeric_array(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(m) => m.keys().all(|k| is_php_int_key(k)),
        _ => false,
    }
}

fn is_php_int_key(k: &str) -> bool {
    if k == "0" {
        return true;
    }
    let d = k.strip_prefix('-').unwrap_or(k);
    !d.is_empty() && !d.starts_with('0') && d.bytes().all(|c| c.is_ascii_digit()) && k.parse::<i64>().is_ok()
}

/// `rest_is_array()`.
pub fn rest_is_array(v: &Value) -> bool {
    if is_scalar(v) {
        return true; // wp_parse_list() always yields a list
    }
    wp_is_numeric_array(v)
}

/// `rest_sanitize_array()`.
fn rest_sanitize_array(v: &Value) -> Vec<Value> {
    if is_scalar(v) {
        return wp_parse_list_scalar(v);
    }
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `rest_is_object()`.
pub fn rest_is_object(v: &Value) -> bool {
    matches!(v, Value::Object(_) | Value::Array(_)) || *v == Value::String(String::new())
}

/// `rest_sanitize_object()` — always a map (lists become index-keyed maps).
fn rest_sanitize_object(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        _ => Map::new(),
    }
}

/// `rest_get_best_type_for_value()`.
pub fn rest_get_best_type_for_value(v: &Value, types: &[String]) -> String {
    if *v == Value::String(String::new()) && types.iter().any(|t| t == "string") {
        return "string".into();
    }
    for t in types {
        let ok = match t.as_str() {
            "array" => rest_is_array(v),
            "object" => rest_is_object(v),
            "integer" => rest_is_integer(v),
            "number" => value_is_numeric(v),
            "boolean" => rest_is_boolean(v),
            "string" => v.is_string(),
            "null" => v.is_null(),
            _ => false,
        };
        if ok {
            return t.clone();
        }
    }
    String::new()
}

const ALLOWED_TYPES: [&str; 7] = ["array", "object", "string", "number", "integer", "boolean", "null"];

fn schema_types(t: &Value) -> Vec<String> {
    crate::php_json::php_values(t).into_iter().map(rf_core::php::to_php_string).collect()
}

/// `rest_handle_multi_type_schema()`.
fn rest_handle_multi_type_schema(v: &Value, types: &[String]) -> String {
    let invalid: Vec<&String> = types.iter().filter(|t| !ALLOWED_TYPES.contains(&t.as_str())).collect();
    let best = rest_get_best_type_for_value(v, types);
    if best.is_empty() {
        if invalid.is_empty() {
            return String::new();
        }
        return invalid[0].clone();
    }
    best
}

/// `rest_validate_value_from_schema( $value, $args, $param )`.
pub fn rest_validate_value_from_schema(value: &Value, args: &Value, param: &str) -> Result<(), WpError> {
    let mut args = match args {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        _ => Map::new(),
    };
    if let Some(any_of) = args.get("anyOf").cloned() {
        let matching = rest_find_any_matching_schema(value, &args, &any_of, param)?;
        if !args.contains_key("type")
            && let Some(t) = matching.get("type") {
                args.insert("type".into(), t.clone());
            }
    }
    if let Some(one_of) = args.get("oneOf").cloned() {
        let matching = rest_find_one_matching_schema(value, &args, &one_of, param, false)?;
        if !args.contains_key("type")
            && let Some(t) = matching.get("type") {
                args.insert("type".into(), t.clone());
            }
    }
    let mut ty = match args.get("type") {
        Some(Value::String(s)) => s.clone(),
        Some(t @ (Value::Array(_) | Value::Object(_))) => {
            let types = schema_types(t);
            let best = rest_handle_multi_type_schema(value, &types);
            if best.is_empty() {
                return Err(type_err(param, &types.join(",")));
            }
            best
        }
        Some(other) if !other.is_null() => rf_core::php::to_php_string(other),
        _ => String::new(),
    };
    if ty.is_empty() && !args.contains_key("type") {
        ty = String::new();
    }
    match ty.as_str() {
        "null" => {
            if !value.is_null() {
                return Err(type_err(param, "null"));
            }
        }
        "boolean" => {
            if !rest_is_boolean(value) {
                return Err(type_err(param, "boolean"));
            }
        }
        "object" => rest_validate_object_value_from_schema(value, &args, param)?,
        "array" => rest_validate_array_value_from_schema(value, &args, param)?,
        "number" => rest_validate_number_value_from_schema(value, &args, param, "number")?,
        "string" => rest_validate_string_value_from_schema(value, &args, param)?,
        "integer" => {
            rest_validate_number_value_from_schema(value, &args, param, "integer")?;
            if !rest_is_integer(value) {
                return Err(type_err(param, "integer"));
            }
        }
        _ => {}
    }
    if let Some(e) = args.get("enum")
        && !crate::php_json::php_empty(e) {
            rest_validate_enum(value, &args, &ty, param)?;
        }
    if let Some(Value::String(format)) = args.get("format")
        && (ty.is_empty() || ty == "string" || !ALLOWED_TYPES.contains(&ty.as_str())) {
            let s = rf_core::php::to_php_string(value);
            match format.as_str() {
                "hex-color" => {
                    if !is_hex_color(&s) {
                        return Err(WpError::new("rest_invalid_hex_color", "Invalid hex color."));
                    }
                }
                "uuid" => {
                    if !is_uuid(&s) {
                        return Err(WpError::new("rest_invalid_uuid", format!("{param} is not a valid UUID.")));
                    }
                }
                "ip"
                    if s.parse::<std::net::IpAddr>().is_err() => {
                        return Err(WpError::new("rest_invalid_ip", format!("{param} is not a valid IP address.")));
                    }
                // TODO(rf-formatting/rf-l10n): 'email' (is_email) and 'date-time' (rest_parse_date)
                // are accepted here; full validation lives in the REST layer.
                _ => {}
            }
        }
    Ok(())
}

fn is_hex_color(s: &str) -> bool {
    let Some(h) = s.strip_prefix('#') else { return false };
    (h.len() == 3 || h.len() == 6) && h.bytes().all(|c| c.is_ascii_hexdigit())
}

fn is_uuid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&parts).all(|(n, p)| p.len() == *n && p.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn rest_find_any_matching_schema(value: &Value, args: &Map<String, Value>, any_of: &Value, param: &str) -> Result<Map<String, Value>, WpError> {
    let mut last_err = None;
    for schema in crate::php_json::php_values(any_of) {
        let mut schema = schema.as_object().cloned().unwrap_or_default();
        if !schema.contains_key("type")
            && let Some(t) = args.get("type") {
                schema.insert("type".into(), t.clone());
            }
        match rest_validate_value_from_schema(value, &Value::Object(schema.clone()), param) {
            Ok(()) => return Ok(schema),
            Err(e) => last_err = Some(e),
        }
    }
    Err(match last_err {
        Some(e) if any_of.as_array().is_some_and(|a| a.len() == 1) => e,
        _ => WpError::with_data(
            "rest_no_matching_schema",
            format!("{param} does not match any of the expected formats."),
            serde_json::json!({}),
        ),
    })
}

fn rest_find_one_matching_schema(
    value: &Value,
    args: &Map<String, Value>,
    one_of: &Value,
    param: &str,
    stop_after_first_match: bool,
) -> Result<Map<String, Value>, WpError> {
    let mut matching: Vec<Map<String, Value>> = Vec::new();
    let mut last_err = None;
    for schema in crate::php_json::php_values(one_of) {
        let mut schema = schema.as_object().cloned().unwrap_or_default();
        if !schema.contains_key("type")
            && let Some(t) = args.get("type") {
                schema.insert("type".into(), t.clone());
            }
        match rest_validate_value_from_schema(value, &Value::Object(schema.clone()), param) {
            Ok(()) => {
                if stop_after_first_match {
                    return Ok(schema);
                }
                matching.push(schema);
            }
            Err(e) => last_err = Some(e),
        }
    }
    if matching.is_empty() {
        return Err(match last_err {
            Some(e) if one_of.as_array().is_some_and(|a| a.len() == 1) => e,
            _ => WpError::new("rest_no_matching_schema", format!("{param} does not match any of the expected formats.")),
        });
    }
    if matching.len() > 1 {
        return Err(WpError::new("rest_one_of_multiple_matches", format!("{param} matches more than one of the expected formats.")));
    }
    Ok(matching.remove(0))
}

/// `rest_are_values_equal()`.
fn rest_are_values_equal(a: &Value, b: &Value) -> bool {
    let as_arr = |v: &Value| -> Option<Map<String, Value>> {
        match v {
            Value::Object(m) => Some(m.clone()),
            Value::Array(l) => Some(l.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect()),
            _ => None,
        }
    };
    if let (Some(x), Some(y)) = (as_arr(a), as_arr(b)) {
        if x.len() != y.len() {
            return false;
        }
        return x.iter().all(|(k, v)| y.get(k).is_some_and(|w| rest_are_values_equal(v, w)));
    }
    if let (Value::Number(x), Value::Number(y)) = (a, b) {
        if x.is_f64() != y.is_f64() {
            return x.as_f64() == y.as_f64();
        }
        return crate::php_json::php_identical(a, b);
    }
    crate::php_json::php_identical(a, b)
}

/// Minimal `rest_sanitize_value_from_schema()` for scalar types (used by enum checks).
fn sanitize_for_type(v: &Value, ty: &str) -> Value {
    match ty {
        "integer" => Value::from(rf_core::php::value_intval(v)),
        "number" => serde_json::Number::from_f64(value_as_f64(v)).map(Value::Number).unwrap_or(Value::Null),
        "boolean" => {
            let b = match v {
                Value::String(s) => !matches!(s.to_ascii_lowercase().as_str(), "false" | "0" | ""),
                other => rf_core::php::truthy(other),
            };
            Value::Bool(b)
        }
        "string" => match v {
            Value::String(_) => v.clone(),
            Value::Number(_) | Value::Bool(_) => Value::String(rf_core::php::to_php_string(v)),
            _ => v.clone(),
        },
        _ => v.clone(),
    }
}

/// `rest_validate_enum()`.
fn rest_validate_enum(value: &Value, args: &Map<String, Value>, ty: &str, param: &str) -> Result<(), WpError> {
    let sanitized = sanitize_for_type(value, ty);
    let list = crate::php_json::php_values(args.get("enum").unwrap_or(&Value::Null)).into_iter().cloned().collect::<Vec<_>>();
    if list.iter().any(|e| rest_are_values_equal(&sanitized, e)) {
        return Ok(());
    }
    let encoded: Vec<String> = list
        .iter()
        .map(|e| if is_scalar(e) { rf_core::php::to_php_string(e) } else { crate::php_json::php_json_encode_default(e) })
        .collect();
    if encoded.len() == 1 {
        return Err(WpError::new("rest_not_in_enum", format!("{param} is not {}.", encoded[0])));
    }
    Err(WpError::new("rest_not_in_enum", format!("{param} is not one of {}.", wp_sprintf_l(&encoded))))
}

/// `wp_sprintf_l()` English list formatting ("a, b, and c").
fn wp_sprintf_l(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        n => format!("{}, and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

fn rest_validate_object_value_from_schema(value: &Value, args: &Map<String, Value>, param: &str) -> Result<(), WpError> {
    if !rest_is_object(value) {
        return Err(type_err(param, "object"));
    }
    let value = rest_sanitize_object(value);
    if let Some(req @ (Value::Array(_) | Value::Object(_))) = args.get("required") {
        for name in crate::php_json::php_values(req) {
            let name = rf_core::php::to_php_string(name);
            if !value.contains_key(&name) {
                return Err(WpError::new("rest_property_required", format!("{name} is a required property of {param}.")));
            }
        }
    } else if let Some(Value::Object(props)) = args.get("properties") {
        for (name, prop) in props {
            if prop.get("required") == Some(&Value::Bool(true)) && !value.contains_key(name) {
                return Err(WpError::new("rest_property_required", format!("{name} is a required property of {param}.")));
            }
        }
    }
    for (property, v) in &value {
        if let Some(schema) = args.get("properties").and_then(|p| p.get(property)) {
            rest_validate_value_from_schema(v, schema, &format!("{param}[{property}]"))?;
            continue;
        }
        if let Some(Value::Object(patterns)) = args.get("patternProperties") {
            let mut matched = None;
            for (pattern, schema) in patterns {
                if rest_validate_json_schema_pattern(pattern, property) {
                    matched = Some(schema);
                    break;
                }
            }
            if let Some(schema) = matched {
                rest_validate_value_from_schema(v, schema, &format!("{param}[{property}]"))?;
                continue;
            }
        }
        match args.get("additionalProperties") {
            Some(Value::Bool(false)) => {
                return Err(WpError::new("rest_additional_properties_forbidden", format!("{property} is not a valid property of Object.")));
            }
            Some(s @ (Value::Object(_) | Value::Array(_))) => {
                rest_validate_value_from_schema(v, s, &format!("{param}[{property}]"))?;
            }
            _ => {}
        }
    }
    if let Some(min) = args.get("minProperties")
        && (value.len() as f64) < value_as_f64(min) {
            return Err(WpError::new("rest_too_few_properties", format!("{param} must contain at least {} properties.", rf_core::php::to_php_string(min))));
        }
    if let Some(max) = args.get("maxProperties")
        && (value.len() as f64) > value_as_f64(max) {
            return Err(WpError::new("rest_too_many_properties", format!("{param} must contain at most {} properties.", rf_core::php::to_php_string(max))));
        }
    Ok(())
}

fn rest_validate_array_value_from_schema(value: &Value, args: &Map<String, Value>, param: &str) -> Result<(), WpError> {
    if !rest_is_array(value) {
        return Err(type_err(param, "array"));
    }
    let value = rest_sanitize_array(value);
    if let Some(items) = args.get("items") {
        for (index, v) in value.iter().enumerate() {
            rest_validate_value_from_schema(v, items, &format!("{param}[{index}]"))?;
        }
    }
    if let Some(min) = args.get("minItems")
        && (value.len() as f64) < value_as_f64(min) {
            return Err(WpError::new("rest_too_few_items", format!("{param} must contain at least {} items.", rf_core::php::to_php_string(min))));
        }
    if let Some(max) = args.get("maxItems")
        && (value.len() as f64) > value_as_f64(max) {
            return Err(WpError::new("rest_too_many_items", format!("{param} must contain at most {} items.", rf_core::php::to_php_string(max))));
        }
    if args.get("uniqueItems").is_some_and(rf_core::php::truthy) {
        let mut seen: Vec<String> = Vec::new();
        for item in &value {
            let key = rf_core::php::serialize(&stabilize(item));
            if seen.contains(&key) {
                return Err(WpError::new("rest_duplicate_items", format!("{param} has duplicate items.")));
            }
            seen.push(key);
        }
    }
    Ok(())
}

/// `rest_stabilize_value()` — recursively sorts maps by key.
fn stabilize(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), stabilize(&m[k]))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(stabilize).collect()),
        other => other.clone(),
    }
}

fn rest_validate_number_value_from_schema(value: &Value, args: &Map<String, Value>, param: &str, ty: &str) -> Result<(), WpError> {
    if !value_is_numeric(value) {
        return Err(type_err(param, ty));
    }
    let x = value_as_f64(value);
    if let Some(m) = args.get("multipleOf") {
        let m = value_as_f64(m);
        if x % m != 0.0 {
            return Err(WpError::new("rest_invalid_multiple", format!("{param} must be a multiple of {m}.")));
        }
    }
    let min = args.get("minimum").filter(|v| !v.is_null()).map(value_as_f64);
    let max = args.get("maximum").filter(|v| !v.is_null()).map(value_as_f64);
    let ex_min = args.get("exclusiveMinimum").is_some_and(rf_core::php::truthy);
    let ex_max = args.get("exclusiveMaximum").is_some_and(rf_core::php::truthy);
    let oob = |msg: String| Err(WpError::new("rest_out_of_bounds", msg));
    match (min, max) {
        (Some(mn), None) => {
            if ex_min && x <= mn {
                return oob(format!("{param} must be greater than {}", mn as i64));
            }
            if !ex_min && x < mn {
                return oob(format!("{param} must be greater than or equal to {}", mn as i64));
            }
        }
        (None, Some(mx)) => {
            if ex_max && x >= mx {
                return oob(format!("{param} must be less than {}", mx as i64));
            }
            if !ex_max && x > mx {
                return oob(format!("{param} must be less than or equal to {}", mx as i64));
            }
        }
        (Some(mn), Some(mx)) => {
            let (a, b) = (mn as i64, mx as i64);
            if ex_min && ex_max && (x >= mx || x <= mn) {
                return oob(format!("{param} must be between {a} (exclusive) and {b} (exclusive)"));
            }
            if ex_min && !ex_max && (x > mx || x <= mn) {
                return oob(format!("{param} must be between {a} (exclusive) and {b} (inclusive)"));
            }
            if ex_max && !ex_min && (x >= mx || x < mn) {
                return oob(format!("{param} must be between {a} (inclusive) and {b} (exclusive)"));
            }
            if !ex_min && !ex_max && (x > mx || x < mn) {
                return oob(format!("{param} must be between {a} (inclusive) and {b} (inclusive)"));
            }
        }
        (None, None) => {}
    }
    Ok(())
}

fn rest_validate_string_value_from_schema(value: &Value, args: &Map<String, Value>, param: &str) -> Result<(), WpError> {
    let Value::String(s) = value else {
        return Err(type_err(param, "string"));
    };
    let len = s.chars().count() as f64;
    if let Some(min) = args.get("minLength")
        && len < value_as_f64(min) {
            return Err(WpError::new("rest_too_short", format!("{param} must be at least {} characters long.", rf_core::php::to_php_string(min))));
        }
    if let Some(max) = args.get("maxLength")
        && len > value_as_f64(max) {
            return Err(WpError::new("rest_too_long", format!("{param} must be at most {} characters long.", rf_core::php::to_php_string(max))));
        }
    if let Some(Value::String(p)) = args.get("pattern")
        && !rest_validate_json_schema_pattern(p, s) {
            return Err(WpError::new("rest_invalid_pattern", format!("{param} does not match pattern {p}.")));
        }
    Ok(())
}

/// `rest_validate_json_schema_pattern()` — unanchored regex match (`#pattern#u`).
pub fn rest_validate_json_schema_pattern(pattern: &str, value: &str) -> bool {
    match regex::Regex::new(pattern) {
        Ok(re) => re.is_match(value),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ok(v: Value, s: Value) -> bool {
        rest_validate_value_from_schema(&v, &s, "x").is_ok()
    }

    #[test]
    fn types() {
        assert!(ok(json!("a"), json!({"type":"string"})));
        assert!(!ok(json!(1), json!({"type":"string"})));
        assert!(ok(json!(1), json!({"type":"number"})));
        assert!(ok(json!("1.5"), json!({"type":"number"})));
        assert!(ok(json!(2.0), json!({"type":"integer"})));
        assert!(!ok(json!(2.5), json!({"type":"integer"})));
        assert!(ok(json!("0"), json!({"type":"boolean"})));
        assert!(!ok(json!("yes"), json!({"type":"boolean"})));
        assert!(ok(json!([1, 2]), json!({"type":"object"})));
        assert!(ok(json!("a,b"), json!({"type":"array"})));
        assert!(!ok(json!({"a":1}), json!({"type":"array"})));
        assert!(ok(json!(null), json!({"type":["string","null"]})));
        assert!(!ok(json!("c"), json!({"type":"string","enum":["a","b"]})));
        assert!(ok(json!("b"), json!({"type":"string","enum":["a","b"]})));
        assert!(ok(json!({"a":"x"}), json!({"type":"object","properties":{"a":{"type":"string"}}})));
        assert!(!ok(json!({"a":1}), json!({"type":"object","properties":{"a":{"type":"string"}}})));
        assert!(ok(json!("anything"), json!({})));
    }
}
