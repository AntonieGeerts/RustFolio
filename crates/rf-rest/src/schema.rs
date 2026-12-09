//! JSON Schema support of the REST API (wp-includes/rest-api.php, wp-includes/json-schema.php):
//! `rest_validate_value_from_schema()`, `rest_sanitize_value_from_schema()` and all their
//! helpers, `rest_filter_response_by_context()`, `rest_default_additional_properties_to_false()`,
//! `rest_get_endpoint_args_for_schema()`, `rest_get_allowed_schema_keywords()`,
//! `wp_get_json_schema_allowed_keywords()`, `wp_prepare_json_schema_for_client()`.
//!
//! Values use PHP semantics: maps keyed `0..n-1` are lists, numeric strings are numbers,
//! JSON integers are PHP ints and JSON floats PHP floats. Error codes and messages are the
//! WordPress ones (translated through rf-l10n).

use crate::util::{
    array_values, float, float_value, int, is_array, is_numeric, is_scalar, isset, sprintf,
    sprintf_list, to_map, tr, tr_n, wp_is_numeric_array, wp_parse_list,
};
use once_cell::sync::Lazy;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, WpError, json};
use std::collections::HashMap;
use std::sync::Mutex;

/// The types accepted by the `type` keyword.
pub const ALLOWED_TYPES: [&str; 7] = [
    "array", "object", "string", "number", "integer", "boolean", "null",
];

fn err(code: &str, msg: String) -> WpError {
    WpError::new(code, msg)
}

fn type_err(ctx: &Ctx, param: &str, ty: &str) -> WpError {
    WpError::with_data(
        "rest_invalid_type",
        sprintf(&tr(ctx, "%1$s is not of type %2$s."), &[param, ty]),
        json!({ "param": param }),
    )
}

/// `rest_get_allowed_schema_keywords()`.
pub fn rest_get_allowed_schema_keywords() -> Vec<&'static str> {
    vec![
        "title",
        "description",
        "default",
        "type",
        "format",
        "enum",
        "items",
        "properties",
        "additionalProperties",
        "patternProperties",
        "minProperties",
        "maxProperties",
        "minimum",
        "maximum",
        "exclusiveMinimum",
        "exclusiveMaximum",
        "multipleOf",
        "minLength",
        "maxLength",
        "pattern",
        "minItems",
        "maxItems",
        "uniqueItems",
        "anyOf",
        "oneOf",
    ]
}

/// `wp_get_json_schema_allowed_keywords( $schema_profile )` (filter
/// `wp_json_schema_allowed_keywords`).
pub fn wp_get_json_schema_allowed_keywords(ctx: &Ctx, profile: &str) -> Vec<String> {
    let rest: Vec<String> = rest_get_allowed_schema_keywords()
        .into_iter()
        .map(str::to_string)
        .collect();
    let list = if profile == "draft-04" {
        let mut l: Vec<String> = vec!["$schema".into(), "id".into(), "$ref".into()];
        l.extend(rest.iter().cloned());
        l.extend(
            [
                "required",
                "allOf",
                "not",
                "definitions",
                "dependencies",
                "additionalItems",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        l
    } else {
        rest
    };
    if !rf_core::hooks::has_filter(ctx, "wp_json_schema_allowed_keywords") {
        return list;
    }
    let v = rf_core::hooks::apply_filters(
        ctx,
        "wp_json_schema_allowed_keywords",
        json!(list),
        &[json!(profile)],
    );
    array_values(&v).iter().map(to_php_string).collect()
}

/// `wp_prepare_json_schema_for_client( $schema, $schema_profile )`.
pub fn wp_prepare_json_schema_for_client(ctx: &Ctx, schema: &Value, profile: &str) -> Value {
    let allowed = wp_get_json_schema_allowed_keywords(ctx, profile);
    prepare_schema_for_client(schema, &allowed)
}

fn prepare_schema_for_client(schema: &Value, allowed: &[String]) -> Value {
    let mut s = to_map(schema);
    if s.get("type").and_then(Value::as_str) == Some("object")
        && let Some(d) = s.get("default")
        && !d.is_null()
        && is_array(d)
        && !truthy(d)
    {
        s.insert("default".into(), Value::Object(Map::new()));
    }
    let mut s: Map<String, Value> = s
        .into_iter()
        .filter(|(k, _)| allowed.iter().any(|a| a == k))
        .collect();
    if let Some(Value::Object(props)) = s.get_mut("properties") {
        let has_required_array = false;
        let mut required: Vec<Value> = Vec::new();
        for (prop, ps) in props.iter_mut() {
            if let Value::Object(pm) = ps
                && !wp_is_numeric_array(&Value::Object(pm.clone()))
                && let Some(Value::Bool(b)) = pm.get("required").cloned()
            {
                if !has_required_array && b {
                    required.push(Value::String(prop.clone()));
                }
                pm.shift_remove("required");
            }
        }
        let has_arr = matches!(
            s.get("required"),
            Some(Value::Array(_)) | Some(Value::Object(_))
        );
        if !has_arr && !required.is_empty() {
            s.insert("required".into(), Value::Array(required));
        }
    }
    if matches!(s.get("required"), Some(Value::Bool(_))) {
        s.shift_remove("required");
    }
    for kw in [
        "properties",
        "patternProperties",
        "definitions",
        "dependencies",
    ] {
        if let Some(Value::Object(m)) = s.get_mut(kw) {
            for (_, child) in m.iter_mut() {
                if is_array(child) && !wp_is_numeric_array(child) {
                    *child = prepare_schema_for_client(child, allowed);
                }
            }
        }
    }
    for kw in ["not", "additionalProperties", "additionalItems"] {
        if let Some(v) = s.get_mut(kw)
            && is_array(v)
            && !wp_is_numeric_array(v)
        {
            *v = prepare_schema_for_client(v, allowed);
        }
    }
    if let Some(items) = s.get_mut("items")
        && is_array(items)
    {
        if !wp_is_numeric_array(items) {
            *items = prepare_schema_for_client(items, allowed);
        } else {
            let list: Vec<Value> = array_values(items)
                .into_iter()
                .map(|it| {
                    if is_array(&it) && !wp_is_numeric_array(&it) {
                        prepare_schema_for_client(&it, allowed)
                    } else {
                        it
                    }
                })
                .collect();
            *items = Value::Array(list);
        }
    }
    for kw in ["anyOf", "oneOf", "allOf"] {
        if let Some(v) = s.get_mut(kw)
            && is_array(v)
        {
            let list: Vec<Value> = array_values(v)
                .into_iter()
                .map(|it| {
                    if is_array(&it) && !wp_is_numeric_array(&it) {
                        prepare_schema_for_client(&it, allowed)
                    } else {
                        it
                    }
                })
                .collect();
            *v = Value::Array(list);
        }
    }
    Value::Object(s)
}

// ---------------------------------------------------------------------------------------
// Type predicates
// ---------------------------------------------------------------------------------------

/// `rest_is_boolean( $maybe_bool )`.
pub fn rest_is_boolean(v: &Value) -> bool {
    match v {
        Value::Bool(_) => true,
        Value::String(s) => matches!(
            s.to_ascii_lowercase().as_str(),
            "false" | "true" | "0" | "1"
        ),
        Value::Number(n) => !n.is_f64() && n.as_i64().is_some_and(|i| i == 0 || i == 1),
        _ => false,
    }
}

/// `rest_is_integer( $maybe_integer )`.
pub fn rest_is_integer(v: &Value) -> bool {
    match v {
        Value::Number(n) if !n.is_f64() => true,
        Value::String(s) => {
            let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c');
            let t = s.trim_matches(ws);
            let d = t.strip_prefix(['+', '-']).unwrap_or(t);
            if !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()) {
                return true;
            }
            if !rf_core::php::is_numeric(s) {
                return false;
            }
            let f = float(v);
            f.floor() == f
        }
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            f.floor() == f
        }
        _ => false,
    }
}

/// `rest_is_array( $maybe_array )`.
pub fn rest_is_array(v: &Value) -> bool {
    if is_scalar(v) {
        return true;
    }
    wp_is_numeric_array(v)
}

/// `rest_sanitize_array( $maybe_array )`.
pub fn rest_sanitize_array(v: &Value) -> Vec<Value> {
    if is_scalar(v) {
        return wp_parse_list(v);
    }
    array_values(v)
}

/// `rest_is_object( $maybe_object )`.
pub fn rest_is_object(v: &Value) -> bool {
    matches!(v, Value::Object(_) | Value::Array(_)) || *v == Value::String(String::new())
}

/// `rest_sanitize_object( $maybe_object )`.
pub fn rest_sanitize_object(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(_) | Value::Array(_) => to_map(v),
        _ => Map::new(),
    }
}

/// `rest_sanitize_boolean( $value )`.
pub fn rest_sanitize_boolean(v: &Value) -> bool {
    if let Value::String(s) = v {
        let l = s.to_ascii_lowercase();
        if l == "false" || l == "0" {
            return false;
        }
        return truthy(&Value::String(l));
    }
    truthy(v)
}

/// `rest_get_best_type_for_value( $value, $types )`.
pub fn rest_get_best_type_for_value(v: &Value, types: &[String]) -> String {
    if *v == Value::String(String::new()) && types.iter().any(|t| t == "string") {
        return "string".into();
    }
    for t in types {
        let ok = match t.as_str() {
            "array" => rest_is_array(v),
            "object" => rest_is_object(v),
            "integer" => rest_is_integer(v),
            "number" => is_numeric(v),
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

fn schema_types(t: &Value) -> Vec<String> {
    array_values(t).iter().map(to_php_string).collect()
}

/// `rest_handle_multi_type_schema( $value, $args, $param )`.
pub fn rest_handle_multi_type_schema(v: &Value, args: &Map<String, Value>, param: &str) -> String {
    let types = args.get("type").map(schema_types).unwrap_or_default();
    let invalid: Vec<&String> = types
        .iter()
        .filter(|t| !ALLOWED_TYPES.contains(&t.as_str()))
        .collect();
    if !invalid.is_empty() {
        tracing::debug!("rest_handle_multi_type_schema: invalid types for {param}");
    }
    let best = rest_get_best_type_for_value(v, &types);
    if best.is_empty() {
        return invalid.first().map(|s| (*s).clone()).unwrap_or_default();
    }
    best
}

/// `rest_stabilize_value( $value )`.
pub fn rest_stabilize_value(v: &Value) -> Value {
    match v {
        Value::Object(_) | Value::Array(_) => {
            let m = to_map(v);
            let mut keys: Vec<&String> = m.keys().collect();
            // PHP ksort(): numeric keys compare numerically, others as strings.
            keys.sort_by(|a, b| match (a.parse::<i64>(), b.parse::<i64>()) {
                (Ok(x), Ok(y)) => x.cmp(&y),
                _ => a.cmp(b),
            });
            Value::Object(
                keys.into_iter()
                    .map(|k| (k.clone(), rest_stabilize_value(&m[k])))
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// `rest_validate_array_contains_unique_items( $input_array )`.
pub fn rest_validate_array_contains_unique_items(list: &[Value]) -> bool {
    let mut seen: Vec<String> = Vec::new();
    for item in list {
        let key = rf_core::php::serialize(&rest_stabilize_value(item));
        if seen.contains(&key) {
            return false;
        }
        seen.push(key);
    }
    true
}

static PATTERN_CACHE: Lazy<Mutex<HashMap<String, Option<PatternRe>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

#[derive(Clone)]
enum PatternRe {
    Std(regex::Regex),
    Fancy(fancy_regex::Regex),
}

impl PatternRe {
    fn is_match(&self, s: &str) -> bool {
        match self {
            PatternRe::Std(r) => r.is_match(s),
            PatternRe::Fancy(r) => r.is_match(s).unwrap_or(false),
        }
    }
}

/// `rest_validate_json_schema_pattern( $pattern, $value )`: unanchored PCRE match
/// (`#pattern#u`).
pub fn rest_validate_json_schema_pattern(pattern: &str, value: &str) -> bool {
    let re = {
        let mut cache = PATTERN_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry(pattern.to_string())
            .or_insert_with(|| match regex::Regex::new(pattern) {
                Ok(r) => Some(PatternRe::Std(r)),
                Err(_) => fancy_regex::Regex::new(pattern).ok().map(PatternRe::Fancy),
            })
            .clone()
    };
    re.is_some_and(|r| r.is_match(value))
}

/// `rest_find_matching_pattern_property_schema( $property, $args )`.
pub fn rest_find_matching_pattern_property_schema(
    property: &str,
    args: &Map<String, Value>,
) -> Option<Value> {
    if let Some(pp) = args.get("patternProperties").filter(|v| !v.is_null()) {
        for (pattern, child) in to_map(pp) {
            if rest_validate_json_schema_pattern(&pattern, property) {
                return Some(child);
            }
        }
    }
    None
}

/// One failed alternative of `anyOf` / `oneOf`.
struct CombiningError {
    error: WpError,
    schema: Map<String, Value>,
    index: String,
}

/// `rest_format_combining_operation_error( $param, $error )`.
fn rest_format_combining_operation_error(ctx: &Ctx, param: &str, e: &CombiningError) -> WpError {
    let position = index_value(&e.index);
    let reason = e.error.get_error_message().to_string();
    if let Some(title) = e.schema.get("title").filter(|v| !v.is_null()) {
        let title = to_php_string(title);
        return WpError::with_data(
            "rest_no_matching_schema",
            sprintf(
                &tr(ctx, "%1$s is not a valid %2$s. Reason: %3$s"),
                &[param, &title, &reason],
            ),
            json!({ "position": position }),
        );
    }
    WpError::with_data(
        "rest_no_matching_schema",
        sprintf(
            &tr(ctx, "%1$s does not match the expected format. Reason: %2$s"),
            &[param, &reason],
        ),
        json!({ "position": position }),
    )
}

fn index_value(k: &str) -> Value {
    match k.parse::<i64>() {
        Ok(i) if crate::util::is_php_int_key(k) => Value::from(i),
        _ => Value::String(k.to_string()),
    }
}

/// `rest_get_combining_operation_error( $value, $param, $errors )`.
fn rest_get_combining_operation_error(
    ctx: &Ctx,
    value: &Value,
    param: &str,
    errors: &[CombiningError],
) -> WpError {
    if errors.len() == 1 {
        return rest_format_combining_operation_error(ctx, param, &errors[0]);
    }
    let filtered: Vec<&CombiningError> = errors
        .iter()
        .filter(|e| {
            let code = e.error.get_error_code();
            let data_param = e
                .error
                .get_error_data(None)
                .and_then(|d| d.get("param"))
                .map(to_php_string);
            code != "rest_invalid_type" || data_param.is_some_and(|p| p != param)
        })
        .collect();
    if filtered.len() == 1 {
        return rest_format_combining_operation_error(ctx, param, filtered[0]);
    }
    if filtered.len() > 1
        && filtered[0].schema.get("type").and_then(Value::as_str) == Some("object")
    {
        let mut result: Option<&CombiningError> = None;
        let mut number = 0usize;
        let vmap = to_map(value);
        for e in &filtered {
            if let Some(props) = e.schema.get("properties").filter(|v| !v.is_null()) {
                let n = to_map(props)
                    .keys()
                    .filter(|k| vmap.contains_key(*k))
                    .count();
                if n > number {
                    result = Some(e);
                    number = n;
                }
            }
        }
        if let Some(r) = result {
            return rest_format_combining_operation_error(ctx, param, r);
        }
    }
    let titles: Vec<String> = errors
        .iter()
        .filter_map(|e| {
            e.schema
                .get("title")
                .filter(|v| !v.is_null())
                .map(to_php_string)
        })
        .collect();
    if titles.len() == errors.len() {
        return err(
            "rest_no_matching_schema",
            sprintf_list(ctx, &tr(ctx, "%1$s is not a valid %2$l."), param, &titles),
        );
    }
    err(
        "rest_no_matching_schema",
        sprintf(
            &tr(ctx, "%s does not match any of the expected formats."),
            &[param],
        ),
    )
}

fn alternatives(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
        _ => Vec::new(),
    }
}

/// `rest_find_any_matching_schema( $value, $args, $param )`.
pub fn rest_find_any_matching_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<Map<String, Value>, WpError> {
    let mut errors = Vec::new();
    for (index, schema) in alternatives(args.get("anyOf").unwrap_or(&Value::Null)) {
        let mut schema = to_map(&schema);
        if !isset(schema.get("type"))
            && let Some(t) = args.get("type").filter(|v| !v.is_null())
        {
            schema.insert("type".into(), t.clone());
        }
        match rest_validate_value_from_schema_map(ctx, value, &schema, param) {
            Ok(()) => return Ok(schema),
            Err(e) => errors.push(CombiningError {
                error: e,
                schema,
                index,
            }),
        }
    }
    Err(rest_get_combining_operation_error(
        ctx, value, param, &errors,
    ))
}

/// `rest_find_one_matching_schema( $value, $args, $param, $stop_after_first_match )`.
pub fn rest_find_one_matching_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
    stop_after_first_match: bool,
) -> Result<Map<String, Value>, WpError> {
    let mut matching: Vec<(Map<String, Value>, String)> = Vec::new();
    let mut errors = Vec::new();
    for (index, schema) in alternatives(args.get("oneOf").unwrap_or(&Value::Null)) {
        let mut schema = to_map(&schema);
        if !isset(schema.get("type"))
            && let Some(t) = args.get("type").filter(|v| !v.is_null())
        {
            schema.insert("type".into(), t.clone());
        }
        match rest_validate_value_from_schema_map(ctx, value, &schema, param) {
            Ok(()) => {
                if stop_after_first_match {
                    return Ok(schema);
                }
                matching.push((schema, index));
            }
            Err(e) => errors.push(CombiningError {
                error: e,
                schema,
                index,
            }),
        }
    }
    if matching.is_empty() {
        return Err(rest_get_combining_operation_error(
            ctx, value, param, &errors,
        ));
    }
    if matching.len() > 1 {
        let positions: Vec<Value> = matching.iter().map(|(_, i)| index_value(i)).collect();
        let titles: Vec<String> = matching
            .iter()
            .filter_map(|(s, _)| s.get("title").filter(|v| !v.is_null()).map(to_php_string))
            .collect();
        if titles.len() == matching.len() {
            return Err(WpError::with_data(
                "rest_one_of_multiple_matches",
                sprintf_list(
                    ctx,
                    &tr(ctx, "%1$s matches %2$l, but should match only one."),
                    param,
                    &titles,
                ),
                json!({ "positions": positions }),
            ));
        }
        return Err(WpError::with_data(
            "rest_one_of_multiple_matches",
            sprintf(
                &tr(ctx, "%s matches more than one of the expected formats."),
                &[param],
            ),
            json!({ "positions": positions }),
        ));
    }
    Ok(matching.remove(0).0)
}

/// PHP `===` for scalars.
fn php_identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if x.is_f64() != y.is_f64() {
                return false;
            }
            if x.is_f64() {
                x.as_f64() == y.as_f64()
            } else {
                x.as_i64() == y.as_i64() && x.as_u64() == y.as_u64()
            }
        }
        _ => a == b,
    }
}

/// `rest_are_values_equal( $value1, $value2 )`.
pub fn rest_are_values_equal(a: &Value, b: &Value) -> bool {
    if is_array(a) && is_array(b) {
        let (x, y) = (to_map(a), to_map(b));
        if x.len() != y.len() {
            return false;
        }
        return x
            .iter()
            .all(|(k, v)| y.get(k).is_some_and(|w| rest_are_values_equal(v, w)));
    }
    if let (Value::Number(x), Value::Number(y)) = (a, b)
        && x.is_f64() != y.is_f64()
    {
        return x.as_f64() == y.as_f64();
    }
    php_identical(a, b)
}

/// `rest_validate_enum( $value, $args, $param )`.
pub fn rest_validate_enum(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<(), WpError> {
    let sanitized = rest_sanitize_value_from_schema_map(ctx, value, args, param)?;
    let list = array_values(args.get("enum").unwrap_or(&Value::Null));
    if list.iter().any(|e| rest_are_values_equal(&sanitized, e)) {
        return Ok(());
    }
    let encoded: Vec<String> = list
        .iter()
        .map(|e| {
            if is_scalar(e) {
                to_php_string(e)
            } else {
                rf_core::util::wp_json_encode(e)
            }
        })
        .collect();
    if encoded.len() == 1 {
        return Err(err(
            "rest_not_in_enum",
            sprintf(&tr(ctx, "%1$s is not %2$s."), &[param, &encoded[0]]),
        ));
    }
    Err(err(
        "rest_not_in_enum",
        sprintf_list(ctx, &tr(ctx, "%1$s is not one of %2$l."), param, &encoded),
    ))
}

// ---------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------

/// `rest_validate_value_from_schema( $value, $args, $param )`: `Ok(())` = `true`.
pub fn rest_validate_value_from_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Value,
    param: &str,
) -> Result<(), WpError> {
    rest_validate_value_from_schema_map(ctx, value, &to_map(args), param)
}

/// [`rest_validate_value_from_schema`] on an args map.
pub fn rest_validate_value_from_schema_map(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<(), WpError> {
    let mut args = args.clone();
    if isset(args.get("anyOf")) {
        let matching = rest_find_any_matching_schema(ctx, value, &args, param)?;
        if !isset(args.get("type"))
            && let Some(t) = matching.get("type").filter(|v| !v.is_null())
        {
            args.insert("type".into(), t.clone());
        }
    }
    if isset(args.get("oneOf")) {
        let matching = rest_find_one_matching_schema(ctx, value, &args, param, false)?;
        if !isset(args.get("type"))
            && let Some(t) = matching.get("type").filter(|v| !v.is_null())
        {
            args.insert("type".into(), t.clone());
        }
    }
    if let Some(t @ (Value::Array(_) | Value::Object(_))) = args.get("type").cloned() {
        let best = rest_handle_multi_type_schema(value, &args, param);
        if best.is_empty() {
            return Err(WpError::with_data(
                "rest_invalid_type",
                sprintf(
                    &tr(ctx, "%1$s is not of type %2$s."),
                    &[param, &schema_types(&t).join(",")],
                ),
                json!({ "param": param }),
            ));
        }
        args.insert("type".into(), Value::String(best));
    }
    let ty: Option<String> = args.get("type").filter(|v| !v.is_null()).map(to_php_string);
    match ty.as_deref() {
        Some("null") => {
            if !value.is_null() {
                return Err(type_err(ctx, param, "null"));
            }
        }
        Some("boolean") => {
            if !rest_is_boolean(value) {
                return Err(type_err(ctx, param, "boolean"));
            }
        }
        Some("object") => rest_validate_object_value_from_schema(ctx, value, &args, param)?,
        Some("array") => rest_validate_array_value_from_schema(ctx, value, &args, param)?,
        Some("number") => rest_validate_number_value_from_schema(ctx, value, &args, param)?,
        Some("string") => rest_validate_string_value_from_schema(ctx, value, &args, param)?,
        Some("integer") => rest_validate_integer_value_from_schema(ctx, value, &args, param)?,
        _ => {}
    }
    if args.get("enum").is_some_and(truthy) {
        rest_validate_enum(ctx, value, &args, param)?;
    }
    let format_applies = match ty.as_deref() {
        None => true,
        Some("string") => true,
        Some(t) => !ALLOWED_TYPES.contains(&t),
    };
    if let Some(format) = args.get("format").filter(|v| !v.is_null())
        && format_applies
    {
        let s = to_php_string(value);
        match to_php_string(format).as_str() {
            "hex-color" => {
                if crate::api::rest_parse_hex_color(&s).is_none() {
                    return Err(err("rest_invalid_hex_color", tr(ctx, "Invalid hex color.")));
                }
            }
            "date-time" => {
                if crate::api::rest_parse_date(ctx, &s, false).is_none() {
                    return Err(err("rest_invalid_date", tr(ctx, "Invalid date.")));
                }
            }
            "email" => {
                if rf_formatting::sanitize::is_email(ctx, &s).is_none() {
                    return Err(err("rest_invalid_email", tr(ctx, "Invalid email address.")));
                }
            }
            "ip" => {
                if crate::api::rest_is_ip_address(&s).is_none() {
                    return Err(err(
                        "rest_invalid_ip",
                        sprintf(&tr(ctx, "%s is not a valid IP address."), &[param]),
                    ));
                }
            }
            "uuid" if !wp_is_uuid(&s, None) => {
                return Err(err(
                    "rest_invalid_uuid",
                    sprintf(&tr(ctx, "%s is not a valid UUID."), &[param]),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `wp_is_uuid( $uuid, $version )`.
pub fn wp_is_uuid(uuid: &str, version: Option<u8>) -> bool {
    let parts: Vec<&str> = uuid.split('-').collect();
    let shape = parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&parts)
            .all(|(n, p)| p.len() == *n && p.bytes().all(|c| c.is_ascii_hexdigit()));
    if !shape {
        return false;
    }
    match version {
        Some(4) => {
            let p2 = parts[2].as_bytes();
            let p3 = parts[3].as_bytes();
            p2[0] == b'4' && matches!(p3[0].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b')
        }
        Some(_) => false,
        None => true,
    }
}

fn rest_validate_object_value_from_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<(), WpError> {
    if !rest_is_object(value) {
        return Err(type_err(ctx, param, "object"));
    }
    let value = rest_sanitize_object(value);
    let required_msg = |name: &str| {
        err(
            "rest_property_required",
            sprintf(
                &tr(ctx, "%1$s is a required property of %2$s."),
                &[name, param],
            ),
        )
    };
    match args.get("required") {
        Some(req @ (Value::Array(_) | Value::Object(_))) => {
            for name in array_values(req) {
                let name = to_php_string(&name);
                if !value.contains_key(&name) {
                    return Err(required_msg(&name));
                }
            }
        }
        _ => {
            if let Some(props) = args.get("properties").filter(|v| !v.is_null()) {
                for (name, prop) in to_map(props) {
                    if prop.get("required") == Some(&Value::Bool(true))
                        && !value.contains_key(&name)
                    {
                        return Err(required_msg(&name));
                    }
                }
            }
        }
    }
    let props = args.get("properties").map(to_map).unwrap_or_default();
    for (property, v) in &value {
        let child_param = format!("{param}[{property}]");
        if let Some(schema) = props.get(property).filter(|v| !v.is_null()) {
            rest_validate_value_from_schema(ctx, v, schema, &child_param)?;
            continue;
        }
        if let Some(schema) = rest_find_matching_pattern_property_schema(property, args) {
            rest_validate_value_from_schema(ctx, v, &schema, &child_param)?;
            continue;
        }
        match args.get("additionalProperties") {
            Some(Value::Bool(false)) => {
                return Err(err(
                    "rest_additional_properties_forbidden",
                    sprintf(
                        &tr(ctx, "%1$s is not a valid property of Object."),
                        &[property],
                    ),
                ));
            }
            Some(s @ (Value::Object(_) | Value::Array(_))) => {
                rest_validate_value_from_schema(ctx, v, s, &child_param)?;
            }
            _ => {}
        }
    }
    let count = value.len() as f64;
    if let Some(min) = args.get("minProperties").filter(|v| !v.is_null())
        && count < float(min)
    {
        let n = int(min);
        return Err(err(
            "rest_too_few_properties",
            sprintf(
                &tr_n(
                    ctx,
                    "%1$s must contain at least %2$s property.",
                    "%1$s must contain at least %2$s properties.",
                    n,
                ),
                &[param, &rf_l10n::number_format_i18n(ctx, float(min), 0)],
            ),
        ));
    }
    if let Some(max) = args.get("maxProperties").filter(|v| !v.is_null())
        && count > float(max)
    {
        let n = int(max);
        return Err(err(
            "rest_too_many_properties",
            sprintf(
                &tr_n(
                    ctx,
                    "%1$s must contain at most %2$s property.",
                    "%1$s must contain at most %2$s properties.",
                    n,
                ),
                &[param, &rf_l10n::number_format_i18n(ctx, float(max), 0)],
            ),
        ));
    }
    Ok(())
}

fn rest_validate_array_value_from_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<(), WpError> {
    if !rest_is_array(value) {
        return Err(type_err(ctx, param, "array"));
    }
    let value = rest_sanitize_array(value);
    if let Some(items) = args.get("items").filter(|v| !v.is_null()) {
        for (index, v) in value.iter().enumerate() {
            rest_validate_value_from_schema(ctx, v, items, &format!("{param}[{index}]"))?;
        }
    }
    let count = value.len() as f64;
    if let Some(min) = args.get("minItems").filter(|v| !v.is_null())
        && count < float(min)
    {
        return Err(err(
            "rest_too_few_items",
            sprintf(
                &tr_n(
                    ctx,
                    "%1$s must contain at least %2$s item.",
                    "%1$s must contain at least %2$s items.",
                    int(min),
                ),
                &[param, &rf_l10n::number_format_i18n(ctx, float(min), 0)],
            ),
        ));
    }
    if let Some(max) = args.get("maxItems").filter(|v| !v.is_null())
        && count > float(max)
    {
        return Err(err(
            "rest_too_many_items",
            sprintf(
                &tr_n(
                    ctx,
                    "%1$s must contain at most %2$s item.",
                    "%1$s must contain at most %2$s items.",
                    int(max),
                ),
                &[param, &rf_l10n::number_format_i18n(ctx, float(max), 0)],
            ),
        ));
    }
    if args.get("uniqueItems").is_some_and(truthy)
        && !rest_validate_array_contains_unique_items(&value)
    {
        return Err(err(
            "rest_duplicate_items",
            sprintf(&tr(ctx, "%s has duplicate items."), &[param]),
        ));
    }
    Ok(())
}

fn rest_validate_number_value_from_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<(), WpError> {
    if !is_numeric(value) {
        let ty = args.get("type").map(to_php_string).unwrap_or_default();
        return Err(type_err(ctx, param, &ty));
    }
    let x = float(value);
    if let Some(m) = args.get("multipleOf").filter(|v| !v.is_null()) {
        let r = x % float(m);
        if r != 0.0 || r.is_nan() {
            return Err(err(
                "rest_invalid_multiple",
                sprintf(
                    &tr(ctx, "%1$s must be a multiple of %2$s."),
                    &[param, &to_php_string(m)],
                ),
            ));
        }
    }
    let min = args.get("minimum").filter(|v| !v.is_null());
    let max = args.get("maximum").filter(|v| !v.is_null());
    let ex_min = args.get("exclusiveMinimum").is_some_and(truthy);
    let ex_max = args.get("exclusiveMaximum").is_some_and(truthy);
    let oob = |msg: String| Err(err("rest_out_of_bounds", msg));
    let d = |v: &Value| (float(v) as i64).to_string();
    match (min, max) {
        (Some(mn), None) => {
            let m = float(mn);
            if ex_min && x <= m {
                return oob(sprintf(
                    &tr(ctx, "%1$s must be greater than %2$d"),
                    &[param, &d(mn)],
                ));
            }
            if !ex_min && x < m {
                return oob(sprintf(
                    &tr(ctx, "%1$s must be greater than or equal to %2$d"),
                    &[param, &d(mn)],
                ));
            }
        }
        (None, Some(mx)) => {
            let m = float(mx);
            if ex_max && x >= m {
                return oob(sprintf(
                    &tr(ctx, "%1$s must be less than %2$d"),
                    &[param, &d(mx)],
                ));
            }
            if !ex_max && x > m {
                return oob(sprintf(
                    &tr(ctx, "%1$s must be less than or equal to %2$d"),
                    &[param, &d(mx)],
                ));
            }
        }
        (Some(mn), Some(mx)) => {
            let (a, b) = (float(mn), float(mx));
            let (sa, sb) = (d(mn), d(mx));
            if ex_min && ex_max && (x >= b || x <= a) {
                return oob(sprintf(
                    &tr(
                        ctx,
                        "%1$s must be between %2$d (exclusive) and %3$d (exclusive)",
                    ),
                    &[param, &sa, &sb],
                ));
            }
            if ex_min && !ex_max && (x > b || x <= a) {
                return oob(sprintf(
                    &tr(
                        ctx,
                        "%1$s must be between %2$d (exclusive) and %3$d (inclusive)",
                    ),
                    &[param, &sa, &sb],
                ));
            }
            if ex_max && !ex_min && (x >= b || x < a) {
                return oob(sprintf(
                    &tr(
                        ctx,
                        "%1$s must be between %2$d (inclusive) and %3$d (exclusive)",
                    ),
                    &[param, &sa, &sb],
                ));
            }
            if !ex_min && !ex_max && (x > b || x < a) {
                return oob(sprintf(
                    &tr(
                        ctx,
                        "%1$s must be between %2$d (inclusive) and %3$d (inclusive)",
                    ),
                    &[param, &sa, &sb],
                ));
            }
        }
        (None, None) => {}
    }
    Ok(())
}

fn rest_validate_string_value_from_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<(), WpError> {
    let Value::String(s) = value else {
        return Err(type_err(ctx, param, "string"));
    };
    let len = s.chars().count() as f64;
    if let Some(min) = args.get("minLength").filter(|v| !v.is_null())
        && len < float(min)
    {
        return Err(err(
            "rest_too_short",
            sprintf(
                &tr_n(
                    ctx,
                    "%1$s must be at least %2$s character long.",
                    "%1$s must be at least %2$s characters long.",
                    int(min),
                ),
                &[param, &rf_l10n::number_format_i18n(ctx, float(min), 0)],
            ),
        ));
    }
    if let Some(max) = args.get("maxLength").filter(|v| !v.is_null())
        && len > float(max)
    {
        return Err(err(
            "rest_too_long",
            sprintf(
                &tr_n(
                    ctx,
                    "%1$s must be at most %2$s character long.",
                    "%1$s must be at most %2$s characters long.",
                    int(max),
                ),
                &[param, &rf_l10n::number_format_i18n(ctx, float(max), 0)],
            ),
        ));
    }
    if let Some(p) = args.get("pattern").filter(|v| !v.is_null()) {
        let p = to_php_string(p);
        if !rest_validate_json_schema_pattern(&p, s) {
            return Err(err(
                "rest_invalid_pattern",
                sprintf(&tr(ctx, "%1$s does not match pattern %2$s."), &[param, &p]),
            ));
        }
    }
    Ok(())
}

fn rest_validate_integer_value_from_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<(), WpError> {
    rest_validate_number_value_from_schema(ctx, value, args, param)?;
    if !rest_is_integer(value) {
        return Err(type_err(ctx, param, "integer"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Sanitization
// ---------------------------------------------------------------------------------------

/// `rest_sanitize_value_from_schema( $value, $args, $param )`.
pub fn rest_sanitize_value_from_schema(
    ctx: &Ctx,
    value: &Value,
    args: &Value,
    param: &str,
) -> Result<Value, WpError> {
    rest_sanitize_value_from_schema_map(ctx, value, &to_map(args), param)
}

/// [`rest_sanitize_value_from_schema`] on an args map.
pub fn rest_sanitize_value_from_schema_map(
    ctx: &Ctx,
    value: &Value,
    args: &Map<String, Value>,
    param: &str,
) -> Result<Value, WpError> {
    let mut args = args.clone();
    let mut value = value.clone();
    if isset(args.get("anyOf")) {
        let matching = rest_find_any_matching_schema(ctx, &value, &args, param)?;
        if !isset(args.get("type")) {
            args.insert(
                "type".into(),
                matching.get("type").cloned().unwrap_or(Value::Null),
            );
        }
        value = rest_sanitize_value_from_schema_map(ctx, &value, &matching, param)?;
    }
    if isset(args.get("oneOf")) {
        let matching = rest_find_one_matching_schema(ctx, &value, &args, param, false)?;
        if !isset(args.get("type")) {
            args.insert(
                "type".into(),
                matching.get("type").cloned().unwrap_or(Value::Null),
            );
        }
        value = rest_sanitize_value_from_schema_map(ctx, &value, &matching, param)?;
    }
    if let Some(Value::Array(_) | Value::Object(_)) = args.get("type") {
        let best = rest_handle_multi_type_schema(&value, &args, param);
        if best.is_empty() {
            return Ok(Value::Null);
        }
        args.insert("type".into(), Value::String(best));
    }
    let ty: Option<String> = args.get("type").filter(|v| !v.is_null()).map(to_php_string);
    match ty.as_deref() {
        Some("array") => {
            let mut list = rest_sanitize_array(&value);
            if let Some(items) = args.get("items").filter(|v| truthy(v)) {
                for (index, v) in list.iter_mut().enumerate() {
                    *v = rest_sanitize_value_from_schema(
                        ctx,
                        v,
                        items,
                        &format!("{param}[{index}]"),
                    )?;
                }
            }
            if args.get("uniqueItems").is_some_and(truthy)
                && !rest_validate_array_contains_unique_items(&list)
            {
                return Err(err(
                    "rest_duplicate_items",
                    sprintf(&tr(ctx, "%s has duplicate items."), &[param]),
                ));
            }
            return Ok(Value::Array(list));
        }
        Some("object") => {
            let obj = rest_sanitize_object(&value);
            let props = args.get("properties").map(to_map).unwrap_or_default();
            let mut out = Map::new();
            for (property, v) in obj {
                let child_param = format!("{param}[{property}]");
                if let Some(schema) = props.get(&property).filter(|v| !v.is_null()) {
                    let s = rest_sanitize_value_from_schema(ctx, &v, schema, &child_param)?;
                    out.insert(property, s);
                    continue;
                }
                if let Some(schema) = rest_find_matching_pattern_property_schema(&property, &args) {
                    let s = rest_sanitize_value_from_schema(ctx, &v, &schema, &child_param)?;
                    out.insert(property, s);
                    continue;
                }
                match args.get("additionalProperties") {
                    Some(Value::Bool(false)) => {}
                    Some(s @ (Value::Object(_) | Value::Array(_))) => {
                        let s = rest_sanitize_value_from_schema(ctx, &v, s, &child_param)?;
                        out.insert(property, s);
                    }
                    _ => {
                        out.insert(property, v);
                    }
                }
            }
            if out.is_empty() {
                return Ok(Value::Array(Vec::new()));
            }
            return Ok(Value::Object(out));
        }
        Some("null") => return Ok(Value::Null),
        Some("integer") => return Ok(Value::from(int(&value))),
        Some("number") => return Ok(float_value(float(&value))),
        Some("boolean") => return Ok(Value::Bool(rest_sanitize_boolean(&value))),
        _ => {}
    }
    let format_applies = match ty.as_deref() {
        None => true,
        Some("string") => true,
        Some(t) => !ALLOWED_TYPES.contains(&t),
    };
    if let Some(format) = args.get("format").filter(|v| !v.is_null())
        && format_applies
    {
        let s = to_php_string(&value);
        match to_php_string(format).as_str() {
            "hex-color" => {
                return Ok(Value::String(
                    rf_formatting::sanitize::sanitize_hex_color(&s).unwrap_or_default(),
                ));
            }
            "date-time" | "email" | "ip" | "uuid" | "text-field" => {
                return Ok(Value::String(rf_formatting::sanitize::sanitize_text_field(
                    ctx, &s,
                )));
            }
            "uri" => {
                return Ok(Value::String(rf_formatting::escape::sanitize_url(
                    ctx, &s, None,
                )));
            }
            "textarea-field" => {
                return Ok(Value::String(
                    rf_formatting::sanitize::sanitize_textarea_field(ctx, &s),
                ));
            }
            _ => {}
        }
    }
    if ty.as_deref() == Some("string") {
        return Ok(Value::String(to_php_string(&value)));
    }
    Ok(value)
}

// ---------------------------------------------------------------------------------------
// Schema-based helpers
// ---------------------------------------------------------------------------------------

/// `rest_filter_response_by_context( $response_data, $schema, $context )`.
pub fn rest_filter_response_by_context(
    ctx: &Ctx,
    data: Value,
    schema: &Value,
    context: &str,
) -> Value {
    let mut schema = to_map(schema);
    let mut data = data;
    if isset(schema.get("anyOf"))
        && let Ok(matching) = rest_find_any_matching_schema(ctx, &data, &schema, "")
    {
        if !isset(schema.get("type")) {
            schema.insert(
                "type".into(),
                matching.get("type").cloned().unwrap_or(Value::Null),
            );
        }
        data = rest_filter_response_by_context(ctx, data, &Value::Object(matching), context);
    }
    if isset(schema.get("oneOf"))
        && let Ok(matching) = rest_find_one_matching_schema(ctx, &data, &schema, "", true)
    {
        if !isset(schema.get("type")) {
            schema.insert(
                "type".into(),
                matching.get("type").cloned().unwrap_or(Value::Null),
            );
        }
        data = rest_filter_response_by_context(ctx, data, &Value::Object(matching), context);
    }
    if !is_array(&data) {
        return data;
    }
    let ty = if let Some(t) = schema.get("type").filter(|v| !v.is_null()) {
        t.clone()
    } else if isset(schema.get("properties")) {
        Value::String("object".into())
    } else {
        return data;
    };
    let has = |name: &str| match &ty {
        Value::String(s) => s == name,
        Value::Array(_) | Value::Object(_) => {
            array_values(&ty).iter().any(|v| v.as_str() == Some(name))
        }
        _ => false,
    };
    let mut is_array_type = has("array");
    let mut is_object_type = has("object");
    if is_array_type && is_object_type {
        if rest_is_array(&data) {
            is_object_type = false;
        } else {
            is_array_type = false;
        }
    }
    let has_additional = is_object_type
        && matches!(
            schema.get("additionalProperties"),
            Some(Value::Object(_) | Value::Array(_))
        );
    let was_list = matches!(data, Value::Array(_));
    let mut map = to_map(&data);
    let original_len = map.len();
    let keys: Vec<String> = map.keys().cloned().collect();
    let props = schema.get("properties").map(to_map).unwrap_or_default();
    for key in keys {
        let check: Value = if is_array_type {
            schema.get("items").cloned().unwrap_or(Value::Null)
        } else if is_object_type {
            if let Some(p) = props.get(&key).filter(|v| !v.is_null()) {
                p.clone()
            } else if let Some(p) = rest_find_matching_pattern_property_schema(&key, &schema) {
                p
            } else if has_additional {
                schema
                    .get("additionalProperties")
                    .cloned()
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            }
        } else {
            Value::Null
        };
        let Some(check_ctx) = check.get("context").filter(|v| !v.is_null()) else {
            continue;
        };
        let allowed = array_values(check_ctx)
            .iter()
            .any(|v| v.as_str() == Some(context));
        if !allowed {
            if is_array_type {
                return Value::Array(Vec::new());
            }
            map.shift_remove(&key);
        } else if let Some(v) = map.get(&key).cloned()
            && is_array(&v)
        {
            let nv = rest_filter_response_by_context(ctx, v, &check, context);
            map.insert(key, nv);
        }
    }
    if map.is_empty() && original_len > 0 {
        return Value::Array(Vec::new());
    }
    if was_list {
        return Value::Array(map.into_iter().map(|(_, v)| v).collect());
    }
    if map.is_empty() {
        return data_empty_like(&data);
    }
    Value::Object(map)
}

fn data_empty_like(data: &Value) -> Value {
    match data {
        Value::Object(m) if m.is_empty() => Value::Object(Map::new()),
        _ => Value::Array(Vec::new()),
    }
}

/// `rest_default_additional_properties_to_false( $schema )`.
pub fn rest_default_additional_properties_to_false(schema: &Value) -> Value {
    let mut s = to_map(schema);
    let types: Vec<String> = match s.get("type") {
        Some(Value::String(t)) => vec![t.clone()],
        Some(t @ (Value::Array(_) | Value::Object(_))) => {
            array_values(t).iter().map(to_php_string).collect()
        }
        Some(Value::Null) | None => Vec::new(),
        Some(other) => vec![to_php_string(other)],
    };
    if types.iter().any(|t| t == "object") {
        for kw in ["properties", "patternProperties"] {
            if let Some(v) = s.get(kw).filter(|v| !v.is_null()).cloned() {
                let m: Map<String, Value> = to_map(&v)
                    .into_iter()
                    .map(|(k, c)| (k, rest_default_additional_properties_to_false(&c)))
                    .collect();
                s.insert(kw.into(), Value::Object(m));
            }
        }
        if !isset(s.get("additionalProperties")) {
            s.insert("additionalProperties".into(), Value::Bool(false));
        }
    }
    if types.iter().any(|t| t == "array")
        && let Some(items) = s.get("items").filter(|v| !v.is_null()).cloned()
    {
        s.insert(
            "items".into(),
            rest_default_additional_properties_to_false(&items),
        );
    }
    Value::Object(s)
}

/// `rest_get_endpoint_args_for_schema( $schema, $method )`. Callbacks are given by name
/// (`rest_validate_request_arg` / `rest_sanitize_request_arg`, or names from `arg_options`).
pub fn rest_get_endpoint_args_for_schema(schema: &Value, method: &str) -> Map<String, Value> {
    let props = schema
        .get("properties")
        .filter(|v| truthy(v))
        .map(to_map)
        .unwrap_or_default();
    let valid: Vec<&str> = rest_get_allowed_schema_keywords()
        .into_iter()
        .filter(|k| *k != "default" && *k != "required")
        .collect();
    let creatable = method == crate::server::CREATABLE;
    let mut out = Map::new();
    for (field_id, params) in props {
        if params.get("readonly").is_some_and(truthy) {
            continue;
        }
        let mut arg = Map::new();
        arg.insert(
            "validate_callback".into(),
            json!("rest_validate_request_arg"),
        );
        arg.insert(
            "sanitize_callback".into(),
            json!("rest_sanitize_request_arg"),
        );
        if creatable && let Some(d) = params.get("default").filter(|v| !v.is_null()) {
            arg.insert("default".into(), d.clone());
        }
        if creatable && params.get("required").is_some_and(truthy) {
            arg.insert("required".into(), Value::Bool(true));
        }
        for kw in &valid {
            if let Some(v) = params.get(*kw).filter(|v| !v.is_null()) {
                arg.insert((*kw).to_string(), v.clone());
            }
        }
        if let Some(opts) = params.get("arg_options").filter(|v| !v.is_null()) {
            let mut opts = to_map(opts);
            if !creatable {
                opts.shift_remove("required");
                opts.shift_remove("default");
            }
            for (k, v) in opts {
                arg.insert(k, v);
            }
        }
        out.insert(field_id, Value::Object(arg));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx::cli(rf_core::testing::offline_app())
    }

    fn v(ctx: &Ctx, val: Value, s: Value) -> Result<(), String> {
        rest_validate_value_from_schema(ctx, &val, &s, "p")
            .map_err(|e| format!("{}|{}", e.get_error_code(), e.get_error_message()))
    }

    #[test]
    fn validate_types_and_messages() {
        let c = ctx();
        assert!(v(&c, json!("a"), json!({"type":"string"})).is_ok());
        assert_eq!(
            v(&c, json!(1), json!({"type":"string"})).unwrap_err(),
            "rest_invalid_type|p is not of type string."
        );
        assert!(v(&c, json!("12"), json!({"type":"integer"})).is_ok());
        assert_eq!(
            v(&c, json!("1.5"), json!({"type":"integer"})).unwrap_err(),
            "rest_invalid_type|p is not of type integer."
        );
        assert_eq!(
            v(&c, json!(0), json!({"type":"integer","minimum":1})).unwrap_err(),
            "rest_out_of_bounds|p must be greater than or equal to 1"
        );
        assert_eq!(
            v(
                &c,
                json!(200),
                json!({"type":"integer","minimum":1,"maximum":100})
            )
            .unwrap_err(),
            "rest_out_of_bounds|p must be between 1 (inclusive) and 100 (inclusive)"
        );
        assert_eq!(
            v(&c, json!("x"), json!({"type":"string","enum":["a","b"]})).unwrap_err(),
            "rest_not_in_enum|p is not one of a and b."
        );
        assert_eq!(
            v(
                &c,
                json!("x"),
                json!({"type":"string","enum":["a","b","c"]})
            )
            .unwrap_err(),
            "rest_not_in_enum|p is not one of a, b, and c."
        );
        assert_eq!(
            v(&c, json!("x"), json!({"type":"string","enum":["a"]})).unwrap_err(),
            "rest_not_in_enum|p is not a."
        );
        assert_eq!(
            v(&c, json!("ab"), json!({"type":"string","minLength":3})).unwrap_err(),
            "rest_too_short|p must be at least 3 characters long."
        );
        assert_eq!(
            v(&c, json!("ab"), json!({"type":"string","maxLength":1})).unwrap_err(),
            "rest_too_long|p must be at most 1 character long."
        );
        assert_eq!(
            v(
                &c,
                json!([1, 1]),
                json!({"type":"array","uniqueItems":true})
            )
            .unwrap_err(),
            "rest_duplicate_items|p has duplicate items."
        );
        assert_eq!(
            v(
                &c,
                json!("1,a"),
                json!({"type":"array","items":{"type":"integer"}})
            )
            .unwrap_err(),
            "rest_invalid_type|p[1] is not of type integer."
        );
        assert_eq!(
            v(
                &c,
                json!("nope"),
                json!({"type":"string","format":"date-time"})
            )
            .unwrap_err(),
            "rest_invalid_date|Invalid date."
        );
        assert!(
            v(
                &c,
                json!("2024-01-02T03:04:05"),
                json!({"type":"string","format":"date-time"})
            )
            .is_ok()
        );
        assert_eq!(
            v(&c, json!("bad"), json!({"type":"string","format":"email"})).unwrap_err(),
            "rest_invalid_email|Invalid email address."
        );
        assert_eq!(
            v(
                &c,
                json!({"a":1}),
                json!({"type":"object","additionalProperties":false})
            )
            .unwrap_err(),
            "rest_additional_properties_forbidden|a is not a valid property of Object."
        );
        assert_eq!(
            v(
                &c,
                json!({}),
                json!({"type":"object","properties":{"x":{"type":"string","required":true}}})
            )
            .unwrap_err(),
            "rest_property_required|x is a required property of p."
        );
        assert_eq!(
            v(&c, json!(true), json!({"type":["integer","string"]})).unwrap_err(),
            "rest_invalid_type|p is not of type integer,string."
        );
        assert_eq!(
            v(&c, json!(3), json!({"type":"number","multipleOf":2})).unwrap_err(),
            "rest_invalid_multiple|p must be a multiple of 2."
        );
    }

    #[test]
    fn one_of_any_of() {
        let c = ctx();
        let s = json!({"oneOf":[{"title":"A","type":"integer"},{"title":"B","type":"string","format":"email"}]});
        assert_eq!(
            v(&c, json!(true), s.clone()).unwrap_err(),
            "rest_no_matching_schema|p is not a valid A and B."
        );
        let s2 = json!({"anyOf":[{"type":"integer"},{"type":"string","minLength":5}]});
        assert_eq!(
            v(&c, json!("ab"), s2).unwrap_err(),
            "rest_no_matching_schema|p does not match the expected format. Reason: p must be at least 5 characters long."
        );
        let s3 = json!({"oneOf":[{"type":"integer"},{"type":"number"}]});
        assert_eq!(
            v(&c, json!(1), s3).unwrap_err(),
            "rest_one_of_multiple_matches|p matches more than one of the expected formats."
        );
    }

    #[test]
    fn sanitize() {
        let c = ctx();
        let s = |val: Value, schema: Value| {
            rest_sanitize_value_from_schema(&c, &val, &schema, "p").unwrap()
        };
        assert_eq!(s(json!("12"), json!({"type":"integer"})), json!(12));
        assert_eq!(s(json!("false"), json!({"type":"boolean"})), json!(false));
        assert_eq!(
            s(
                json!("1,2"),
                json!({"type":"array","items":{"type":"integer"}})
            ),
            json!([1, 2])
        );
        assert_eq!(
            s(
                json!({"a":"1","b":2}),
                json!({"type":"object","properties":{"a":{"type":"integer"}},"additionalProperties":false})
            ),
            json!({"a":1})
        );
        assert_eq!(s(json!(5), json!({"type":"string"})), json!("5"));
        assert_eq!(
            s(json!("#FFF"), json!({"type":"string","format":"hex-color"})),
            json!("#FFF")
        );
        assert_eq!(
            s(json!(true), json!({"type":["integer","string"]})),
            Value::Null
        );
    }

    #[test]
    fn filter_by_context() {
        let c = ctx();
        let schema = json!({"type":"object","properties":{
            "id":{"type":"integer","context":["view","edit","embed"]},
            "password":{"type":"string","context":["edit"]},
            "title":{"type":"object","context":["view","edit"],"properties":{"raw":{"context":["edit"]},"rendered":{"context":["view","edit"]}}}
        }});
        let data = json!({"id":1,"password":"x","title":{"raw":"r","rendered":"R"},"extra":1});
        assert_eq!(
            rest_filter_response_by_context(&c, data.clone(), &schema, "view"),
            json!({"id":1,"title":{"rendered":"R"},"extra":1})
        );
        assert_eq!(
            rest_filter_response_by_context(&c, data, &schema, "embed"),
            json!({"id":1,"extra":1})
        );
    }

    #[test]
    fn endpoint_args() {
        let schema = json!({"properties":{
            "id":{"type":"integer","readonly":true},
            "slug":{"type":"string","default":"x","required":true,"arg_options":{"sanitize_callback":"sanitize_slug"}}
        }});
        let a = rest_get_endpoint_args_for_schema(&schema, "POST");
        assert_eq!(
            a["slug"],
            json!({"validate_callback":"rest_validate_request_arg","sanitize_callback":"sanitize_slug","default":"x","required":true,"type":"string"})
        );
        let b = rest_get_endpoint_args_for_schema(&schema, "POST, PUT, PATCH");
        assert!(b["slug"].get("default").is_none());
        assert!(!a.contains_key("id"));
    }
}
