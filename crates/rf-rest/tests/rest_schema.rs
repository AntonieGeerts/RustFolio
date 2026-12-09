//! `rest_validate_value_from_schema()` / `rest_sanitize_value_from_schema()` /
//! `rest_filter_response_by_context()` / `rest_get_endpoint_args_for_schema()` vs PHP for a
//! broad matrix of JSON-schema keywords, formats and value types.

mod common;

use common::*;
use rf_core::{Value, json};

/// `[value, schema]` cases. Values come in through `json_decode( ..., true )` on both sides.
fn cases() -> Vec<Value> {
    let mut v = vec![
        // type: null / boolean
        json!([null, {"type": "null"}]),
        json!(["", {"type": "null"}]),
        json!([true, {"type": "boolean"}]),
        json!(["true", {"type": "boolean"}]),
        json!(["0", {"type": "boolean"}]),
        json!(["yes", {"type": "boolean"}]),
        json!([2, {"type": "boolean"}]),
        json!([1, {"type": "boolean"}]),
        // integer
        json!([5, {"type": "integer"}]),
        json!(["5", {"type": "integer"}]),
        json!(["5.0", {"type": "integer"}]),
        json!([5.5, {"type": "integer"}]),
        json!(["abc", {"type": "integer"}]),
        json!(["", {"type": "integer"}]),
        json!([3, {"type": "integer", "minimum": 5}]),
        json!([5, {"type": "integer", "minimum": 5, "exclusiveMinimum": true}]),
        json!([11, {"type": "integer", "maximum": 10}]),
        json!([10, {"type": "integer", "maximum": 10, "exclusiveMaximum": true}]),
        json!([0, {"type": "integer", "minimum": 1, "maximum": 10}]),
        json!([11, {"type": "integer", "minimum": 1, "maximum": 10, "exclusiveMinimum": true, "exclusiveMaximum": true}]),
        json!([7, {"type": "integer", "multipleOf": 3}]),
        json!([9, {"type": "integer", "multipleOf": 3}]),
        // number
        json!([1.5, {"type": "number"}]),
        json!(["1.5", {"type": "number"}]),
        json!(["1e3", {"type": "number"}]),
        json!(["x1", {"type": "number"}]),
        json!([0.3, {"type": "number", "multipleOf": 0.1}]),
        json!([0.35, {"type": "number", "multipleOf": 0.1}]),
        json!([2.5, {"type": "number", "maximum": 2}]),
        // string
        json!(["abc", {"type": "string"}]),
        json!([12, {"type": "string"}]),
        json!([[1], {"type": "string"}]),
        json!(["ab", {"type": "string", "minLength": 3}]),
        json!(["abcd", {"type": "string", "maxLength": 3}]),
        json!(["ab", {"type": "string", "minLength": 1, "maxLength": 1}]),
        json!(["héé", {"type": "string", "maxLength": 3}]),
        json!(["abc", {"type": "string", "pattern": "^[a-z]+$"}]),
        json!(["ab1", {"type": "string", "pattern": "^[a-z]+$"}]),
        json!(["a#b", {"type": "string", "pattern": "a#b"}]),
        json!(["abc", {"type": "string", "enum": ["a", "b"]}]),
        json!(["abc", {"type": "string", "enum": ["a"]}]),
        json!(["a", {"type": "string", "enum": ["a", "b"]}]),
        json!([1, {"type": "integer", "enum": [2, 3]}]),
        json!(["2", {"type": "integer", "enum": [2, 3]}]),
        json!([{"a": 1}, {"type": "object", "enum": [{"a": 1}]}]),
        // formats
        json!(["#fff", {"type": "string", "format": "hex-color"}]),
        json!(["#ffffff", {"type": "string", "format": "hex-color"}]),
        json!(["fff", {"type": "string", "format": "hex-color"}]),
        json!(["2024-01-02T03:04:05", {"type": "string", "format": "date-time"}]),
        json!(["2024-01-02T03:04:05Z", {"type": "string", "format": "date-time"}]),
        json!(["2024-01-02T03:04:05+02:00", {"type": "string", "format": "date-time"}]),
        json!(["2024-01-02 03:04:05", {"type": "string", "format": "date-time"}]),
        json!(["2024-13-02T03:04:05", {"type": "string", "format": "date-time"}]),
        json!(["yesterday", {"type": "string", "format": "date-time"}]),
        json!(["a@b.co", {"type": "string", "format": "email"}]),
        json!(["a@b", {"type": "string", "format": "email"}]),
        json!(["not an email", {"type": "string", "format": "email"}]),
        json!(["127.0.0.1", {"type": "string", "format": "ip"}]),
        json!(["::1", {"type": "string", "format": "ip"}]),
        json!(["256.0.0.1", {"type": "string", "format": "ip"}]),
        json!(["123e4567-e89b-12d3-a456-426614174000", {"type": "string", "format": "uuid"}]),
        json!(["123e4567-e89b-12d3-a456", {"type": "string", "format": "uuid"}]),
        json!(["http://example.org/a b", {"type": "string", "format": "uri"}]),
        json!(["javascript:alert(1)", {"type": "string", "format": "uri"}]),
        json!(["<b>x</b>", {"type": "string", "format": "text-field"}]),
        json!(["a\n<b>x</b>\n\tc", {"type": "string", "format": "textarea-field"}]),
        json!(["x", {"format": "hex-color"}]),
        json!([5, {"type": "integer", "format": "hex-color"}]),
        // arrays
        json!([[1, 2], {"type": "array", "items": {"type": "integer"}}]),
        json!(["1,2,3", {"type": "array", "items": {"type": "integer"}}]),
        json!(["1, x", {"type": "array", "items": {"type": "integer"}}]),
        json!([{"a": 1}, {"type": "array", "items": {"type": "integer"}}]),
        json!([[1, 2, 3], {"type": "array", "maxItems": 2}]),
        json!([[1], {"type": "array", "minItems": 2}]),
        json!([[1, 1], {"type": "array", "uniqueItems": true}]),
        json!([[1, "1"], {"type": "array", "uniqueItems": true}]),
        json!([[{"a": 1}, {"a": 1}], {"type": "array", "uniqueItems": true}]),
        json!([[1, 2], {"type": "array", "uniqueItems": true}]),
        json!([["a", "b"], {"type": "array", "items": {"type": "string", "enum": ["a"]}}]),
        json!([[[1], [2, "x"]], {"type": "array", "items": {"type": "array", "items": {"type": "integer"}}}]),
        json!(["", {"type": "array", "items": {"type": "string"}}]),
        // objects
        json!([{"a": 1}, {"type": "object"}]),
        json!(["", {"type": "object"}]),
        json!([[], {"type": "object"}]),
        json!(["x", {"type": "object"}]),
        json!([{"a": "x"}, {"type": "object", "properties": {"a": {"type": "integer"}}}]),
        json!([{"b": 1}, {"type": "object", "properties": {"a": {"type": "integer"}}, "additionalProperties": false}]),
        json!([{"b": "x"}, {"type": "object", "additionalProperties": {"type": "integer"}}]),
        json!([{}, {"type": "object", "properties": {"a": {"type": "integer", "required": true}}}]),
        json!([{}, {"type": "object", "properties": {"a": {"type": "integer"}, "b": {"type": "string"}}, "required": ["a", "b"]}]),
        json!([{"a": 1, "b": 2, "c": 3}, {"type": "object", "maxProperties": 2}]),
        json!([{"a": 1}, {"type": "object", "minProperties": 2}]),
        json!([{"x-1": "a", "y": 2}, {"type": "object", "patternProperties": {"^x-": {"type": "integer"}}, "additionalProperties": false}]),
        json!([{"x-1": 1, "y": 2}, {"type": "object", "patternProperties": {"^x-": {"type": "integer"}}, "additionalProperties": false}]),
        json!([{"a": {"b": "x"}}, {"type": "object", "properties": {"a": {"type": "object", "properties": {"b": {"type": "boolean"}}}}}]),
        // multi-type
        json!(["5", {"type": ["integer", "string"]}]),
        json!(["x", {"type": ["integer", "boolean"]}]),
        json!([null, {"type": ["string", "null"]}]),
        json!(["", {"type": ["object", "array"]}]),
        json!([true, {"type": ["number", "string"]}]),
        json!(["1", {"type": ["boolean", "integer"]}]),
        // anyOf / oneOf
        json!([5, {"anyOf": [{"type": "string"}, {"type": "integer"}]}]),
        json!([[1], {"anyOf": [{"type": "string"}, {"type": "integer"}]}]),
        json!([{"a": 1}, {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}}, {"type": "integer"}]}]),
        json!([{"a": 1}, {"anyOf": [{"title": "Thing", "type": "object", "properties": {"a": {"type": "string"}}}, {"title": "Num", "type": "integer"}]}]),
        json!([5, {"oneOf": [{"type": "integer"}, {"type": "number"}]}]),
        json!([5.5, {"oneOf": [{"type": "integer"}, {"type": "number"}]}]),
        json!(["x", {"oneOf": [{"type": "integer"}, {"type": "number"}]}]),
        json!(["x", {"oneOf": [{"title": "Int", "type": "integer"}, {"type": "boolean"}]}]),
        json!([{"a": 1}, {"oneOf": [{"type": "object", "properties": {"a": {"type": "integer"}}}, {"type": "object", "additionalProperties": {"type": "integer"}}]}]),
        // no type / unknown type
        json!(["x", {}]),
        json!(["x", {"type": "unknown"}]),
    ];
    // Sanitization-specific shapes.
    v.extend([
        json!(["1", {"type": "integer"}]),
        json!(["a,b", {"type": "array", "items": {"type": "string"}}]),
        json!([" A Title ", {"type": "string", "format": "text-field"}]),
        json!(["https://exa mple.org/?q=<x>", {"type": "string", "format": "uri"}]),
        json!(["A@B.CO", {"type": "string", "format": "email"}]),
        json!(["  127.0.0.1 ", {"type": "string", "format": "ip"}]),
        json!([{"a": "1", "b": "2"}, {"type": "object", "properties": {"a": {"type": "integer"}}, "additionalProperties": {"type": "boolean"}}]),
        json!([{"a": "1", "b": "2"}, {"type": "object", "properties": {"a": {"type": "integer"}}, "additionalProperties": false}]),
        json!([{"x-1": "3", "y": "z"}, {"type": "object", "patternProperties": {"^x-": {"type": "integer"}}}]),
        json!([[1, 1, 2], {"type": "array", "uniqueItems": true}]),
        json!(["2.5", {"type": "number"}]),
        json!([["1", "x"], {"type": "array", "items": {"type": ["integer", "string"]}}]),
        json!(["0", {"type": ["boolean", "string"]}]),
        json!([12, {"type": "string", "format": "date-time"}]),
    ]);
    v
}

#[test]
fn validate_and_sanitize_match_php() {
    let db = "rf_test_rest_schema_values";
    let Some(app) = boot(db, |_| {}) else { return };
    let cases = Value::Array(cases());
    let encoded = rf_core::util::wp_json_encode(&cases);
    let php_out = php(
        db,
        0,
        &format!(
            r#"$cases = json_decode({lit}, true);
$out = array();
foreach ( $cases as $c ) {{
    list( $value, $schema ) = $c;
    $v = rest_validate_value_from_schema( $value, $schema, 'p' );
    $s = rest_sanitize_value_from_schema( $value, $schema, 'p' );
    $out[] = array(
        'valid' => is_wp_error( $v ) ? rest_convert_error_to_response( $v )->get_data() : $v,
        'sanitized' => is_wp_error( $s ) ? rest_convert_error_to_response( $s )->get_data() : $s,
    );
}}
echo wp_json_encode( $out );"#,
            lit = php_lit(&encoded)
        ),
    );
    let ctx = ctx(&app, 0);
    let mut out = Vec::new();
    for c in cases.as_array().unwrap() {
        let value = &c[0];
        let schema = &c[1];
        let v = match rf_rest::schema::rest_validate_value_from_schema(&ctx, value, schema, "p") {
            Ok(()) => Value::Bool(true),
            Err(e) => rf_rest::api::rest_convert_error_to_response(&e).data,
        };
        let s = match rf_rest::schema::rest_sanitize_value_from_schema(&ctx, value, schema, "p") {
            Ok(v) => v,
            Err(e) => rf_rest::api::rest_convert_error_to_response(&e).data,
        };
        out.push(json!({"valid": v, "sanitized": s}));
    }
    let php_v: Value = serde_json::from_str(php_out.trim()).expect("php json");
    let php_cases = php_v.as_array().unwrap();
    let mut failures = Vec::new();
    for (i, (p, r)) in php_cases.iter().zip(out.iter()).enumerate() {
        let (pe, re) = (
            rf_core::util::wp_json_encode(p),
            rf_core::util::wp_json_encode(r),
        );
        if pe != re {
            failures.push(format!(
                "case {i} {}\n php: {pe}\nrust: {re}",
                rf_core::util::wp_json_encode(&cases[i])
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} cases differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn context_filter_and_endpoint_args_match_php() {
    let db = "rf_test_rest_schema_context";
    let Some(app) = boot(db, |_| {}) else { return };
    let schema = json!({
        "$schema": "http://json-schema.org/draft-04/schema#",
        "title": "thing",
        "type": "object",
        "properties": {
            "id": {"type": "integer", "context": ["view", "edit", "embed"], "readonly": true},
            "title": {
                "type": "object",
                "context": ["view", "edit"],
                "arg_options": {"sanitize_callback": null},
                "properties": {
                    "raw": {"type": "string", "context": ["edit"]},
                    "rendered": {"type": "string", "context": ["view", "edit"], "readonly": true}
                }
            },
            "meta": {
                "type": "object",
                "context": ["view", "edit"],
                "properties": {"a": {"type": "string", "context": ["edit"]}},
                "additionalProperties": {"type": "string", "context": ["edit"]}
            },
            "list": {
                "type": "array",
                "context": ["view"],
                "items": {"type": "object", "properties": {"x": {"type": "string", "context": ["edit"]}, "y": {"type": "string"}}}
            },
            "choice": {"type": "string", "enum": ["a", "b"], "default": "a", "context": ["edit"], "description": "Choice."},
            "multi": {"anyOf": [{"type": "object", "properties": {"q": {"type": "string", "context": ["edit"]}}}, {"type": "string"}], "context": ["view", "edit"]},
            "req": {"type": "string", "required": true, "minLength": 2},
            "noctx": {"type": "string"}
        }
    });
    let data = json!({
        "id": 1,
        "title": {"raw": "R", "rendered": "Rd"},
        "meta": {"a": "1", "b": "2"},
        "list": [{"x": "1", "y": "2"}],
        "choice": "b",
        "multi": {"q": "1", "r": "2"},
        "req": "zz",
        "noctx": "n"
    });
    let lit_s = php_lit(&rf_core::util::wp_json_encode(&schema));
    let lit_d = php_lit(&rf_core::util::wp_json_encode(&data));
    let php_out = php(
        db,
        0,
        &format!(
            r#"$schema = json_decode({lit_s}, true); $data = json_decode({lit_d}, true);
$out = array();
foreach ( array( 'view', 'edit', 'embed' ) as $c ) {{ $out[ $c ] = rest_filter_response_by_context( $data, $schema, $c ); }}
foreach ( array( 'GET', 'POST', 'PUT' ) as $m ) {{ $out[ $m ] = rest_get_endpoint_args_for_schema( $schema, $m ); }}
$out['additional'] = rest_default_additional_properties_to_false( $schema );
echo wp_json_encode( $out );"#
        ),
    );
    let ctx = ctx(&app, 0);
    let mut out = rf_core::Map::new();
    for c in ["view", "edit", "embed"] {
        out.insert(
            c.into(),
            rf_rest::schema::rest_filter_response_by_context(&ctx, data.clone(), &schema, c),
        );
    }
    for m in ["GET", "POST", "PUT"] {
        out.insert(
            m.into(),
            Value::Object(rf_rest::schema::rest_get_endpoint_args_for_schema(&schema, m)),
        );
    }
    out.insert(
        "additional".into(),
        rf_rest::schema::rest_default_additional_properties_to_false(&schema),
    );
    assert_same(
        "context/endpoint args",
        php_out.trim(),
        &rf_core::util::wp_json_encode(&Value::Object(out)),
        &[],
    );
}

fn php_lit(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}
