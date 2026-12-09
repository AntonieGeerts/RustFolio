//! Small PHP-semantics helpers used throughout the REST API port (array/list detection,
//! `wp_parse_list()`, `wp_parse_id_list()`, `empty()`/`isset()` emulation, number casts).

use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value};

/// PHP `is_scalar()`.
pub fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::Bool(_) | Value::Number(_) | Value::String(_))
}

/// PHP `empty()` for a value (`None` = unset).
pub fn php_empty(v: Option<&Value>) -> bool {
    v.is_none_or(|v| !truthy(v))
}

/// PHP `isset()` for a value (`None` = unset; `null` is not set).
pub fn isset(v: Option<&Value>) -> bool {
    v.is_some_and(|v| !v.is_null())
}

/// Whether `k` is a PHP integer array key (`"0"`, `"12"`, `"-3"`, not `"01"`).
pub fn is_php_int_key(k: &str) -> bool {
    if k == "0" {
        return true;
    }
    let d = k.strip_prefix('-').unwrap_or(k);
    !d.is_empty()
        && !d.starts_with('0')
        && d.bytes().all(|c| c.is_ascii_digit())
        && k.parse::<i64>().is_ok()
}

/// `wp_is_numeric_array()`: an array whose keys are all integers (an empty array counts).
pub fn wp_is_numeric_array(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(m) => m.keys().all(|k| is_php_int_key(k)),
        _ => false,
    }
}

/// PHP `is_array()`.
pub fn is_array(v: &Value) -> bool {
    matches!(v, Value::Array(_) | Value::Object(_))
}

/// The values of a PHP array (`array_values()`); scalars give an empty list.
pub fn array_values(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `(array) $value` as a list of values (scalars become a one-element list, null an empty one).
pub fn to_array_values(v: &Value) -> Vec<Value> {
    match v {
        Value::Null => Vec::new(),
        Value::Array(_) | Value::Object(_) => array_values(v),
        other => vec![other.clone()],
    }
}

/// A PHP array as an ordered map (lists get `0..n-1` keys).
pub fn to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        _ => Map::new(),
    }
}

/// `wp_parse_list( $input_list )`: arrays are returned as-is (values), strings are split on
/// whitespace and commas.
pub fn wp_parse_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(_) | Value::Object(_) => array_values(v),
        Value::Null => Vec::new(),
        other => {
            let s = to_php_string(other);
            s.split([',', ' ', '\t', '\n', '\r', '\x0b', '\x0c'])
                .filter(|p| !p.is_empty())
                .map(|p| Value::String(p.to_string()))
                .collect()
        }
    }
}

/// `wp_parse_list()` as strings.
pub fn wp_parse_list_str(v: &Value) -> Vec<String> {
    wp_parse_list(v).iter().map(to_php_string).collect()
}

/// `wp_parse_id_list( $input_list )`: absint + unique, in first-seen order.
pub fn wp_parse_id_list(v: &Value) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for x in wp_parse_list(v) {
        let id = value_intval(&x).unsigned_abs();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// `wp_parse_slug_list( $input_list )`: sanitize_title + unique.
pub fn wp_parse_slug_list(ctx: &Ctx, v: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in wp_parse_list(v) {
        let s = rf_formatting::sanitize::sanitize_title(ctx, &to_php_string(&x), "", "save");
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// PHP `(int)` cast.
pub fn int(v: &Value) -> i64 {
    value_intval(v)
}

/// PHP `(float)` cast.
pub fn float(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        Value::Bool(b) => *b as i64 as f64,
        Value::Null => 0.0,
        Value::Array(a) => (!a.is_empty()) as i64 as f64,
        Value::Object(m) => (!m.is_empty()) as i64 as f64,
    }
}

/// PHP `(string)` cast.
pub fn string(v: &Value) -> String {
    to_php_string(v)
}

/// PHP `is_numeric()` for a value.
pub fn is_numeric(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => rf_core::php::is_numeric(s),
        _ => false,
    }
}

/// A JSON number from an `f64` (PHP float), falling back to `0` for non-finite values.
pub fn float_value(f: f64) -> Value {
    serde_json::Number::from_f64(f)
        .map(Value::Number)
        .unwrap_or_else(|| Value::from(0))
}

/// PHP numeric `sprintf('%s', $n)` / string interpolation of a number value.
pub fn num_to_string(v: &Value) -> String {
    to_php_string(v)
}

/// `hash_equals()`.
pub fn hash_equals(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// `urlencode_deep()`.
pub fn urlencode_deep(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(rf_core::util::urlencode(s)),
        Value::Array(a) => Value::Array(a.iter().map(urlencode_deep).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), urlencode_deep(v)))
                .collect(),
        ),
        Value::Number(_) | Value::Bool(_) => {
            Value::String(rf_core::util::urlencode(&to_php_string(v)))
        }
        Value::Null => Value::Null,
    }
}

/// `add_query_arg( $args_array, $url )` with array values (nested arrays become `k[i]=v`).
pub fn add_query_args(args: &Map<String, Value>, url: &str) -> String {
    let list: Vec<(&str, Option<Value>)> = args
        .iter()
        .map(|(k, v)| {
            (
                k.as_str(),
                if matches!(v, Value::Bool(false)) {
                    None
                } else {
                    Some(v.clone())
                },
            )
        })
        .collect();
    rf_core::util::add_query_arg_values(&list, url)
}

/// `add_query_arg( $key, $value, $url )`.
pub fn add_query_arg(key: &str, value: &str, url: &str) -> String {
    rf_core::util::add_query_arg(&[(key, Some(value))], url)
}

/// PHP `in_array( $needle, $haystack, true )` for strings.
pub fn in_list(needle: &str, list: &[Value]) -> bool {
    list.iter().any(|v| v.as_str() == Some(needle))
}

/// PHP `array_unique()` (string comparison) preserving first occurrences.
pub fn array_unique(list: Vec<Value>) -> Vec<Value> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for v in list {
        let s = to_php_string(&v);
        if !seen.contains(&s) {
            seen.push(s);
            out.push(v);
        }
    }
    out
}

/// `mysql_to_rfc3339()` returning a JSON value (`null` for an unparsable date).
pub fn mysql_to_rfc3339(ctx: &Ctx, date: &str) -> Value {
    match rf_l10n::mysql_to_rfc3339(ctx, date) {
        Some(s) => Value::String(s),
        None => Value::Bool(false),
    }
}

/// `get_object_vars()`-style lookup in a value (`$obj->$key` / `$arr[$key]`).
pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    }
}

/// `__( $text )` in the default text domain.
pub fn tr(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}

/// `_n( $single, $plural, $number )` in the default text domain.
pub fn tr_n(ctx: &Ctx, single: &str, plural: &str, n: i64) -> String {
    rf_l10n::_n(ctx, single, plural, n, "default")
}

/// `_x( $text, $context )` in the default text domain.
pub fn tr_x(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::_x(ctx, text, context, "default")
}

/// PHP `sprintf()` subset used by WordPress' REST messages: `%s`, `%d`, `%1$s`, `%2$d`, `%%`.
pub fn sprintf(fmt: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(fmt.len() + 16);
    let bytes = fmt.as_bytes();
    let mut i = 0;
    let mut next = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'%' {
                out.push('%');
                i += 2;
                continue;
            }
            // %N$s / %s / %d
            let mut j = i + 1;
            let mut num = 0usize;
            let mut has_num = false;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                num = num * 10 + (bytes[j] - b'0') as usize;
                j += 1;
                has_num = true;
            }
            let idx;
            if has_num && j < bytes.len() && bytes[j] == b'$' {
                idx = num.saturating_sub(1);
                j += 1;
            } else {
                j = i + 1;
                idx = next;
                next += 1;
            }
            if j < bytes.len() && (bytes[j] == b's' || bytes[j] == b'd') {
                let a = args.get(idx).copied().unwrap_or("");
                if bytes[j] == b'd' {
                    let n = rf_core::php::floatval(a);
                    out.push_str(&(n as i64).to_string());
                } else {
                    out.push_str(a);
                }
                i = j + 1;
                continue;
            }
            out.push('%');
            i += 1;
            continue;
        }
        let ch_len = utf8_len(bytes[i]);
        out.push_str(&fmt[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn utf8_len(b: u8) -> usize {
    match b {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// `wp_sprintf( '%1$s ... %2$l', ... )` with a list as `%l`: English "a, b, and c" joined
/// through the translatable separators (via rf-formatting's `wp_sprintf_l`).
pub fn sprintf_list(ctx: &Ctx, fmt: &str, param: &str, list: &[String]) -> String {
    let joined = wp_sprintf_l_join(ctx, list);
    let fmt = fmt.replace("%2$l", "%2$s").replace("%l", "%s");
    sprintf(&fmt, &[param, &joined])
}

/// The `%l` expansion of `wp_sprintf_l()`.
pub fn wp_sprintf_l_join(ctx: &Ctx, list: &[String]) -> String {
    let arr = Value::Array(list.iter().map(|s| Value::String(s.clone())).collect());
    rf_formatting::text::wp_sprintf_l(ctx, "%l", &arr)
}

/// `absint()` of a value.
pub fn absint(v: &Value) -> u64 {
    value_intval(v).unsigned_abs()
}

/// PHP `strtolower()` (ASCII).
pub fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// A `WP_Post` as a hook argument (`{"__class":"WP_Post", ...properties}`).
pub fn post_hook_value(post: &rf_models::Post) -> Value {
    let mut v = post.to_value();
    if let Value::Object(m) = &mut v {
        m.insert("__class".into(), Value::String("WP_Post".into()));
    }
    v
}

/// A `WP_Term` as a hook argument (`{"__class":"WP_Term", ...properties}`).
pub fn term_hook_value(term: &rf_models::Term) -> Value {
    let mut v = rf_models::terms::term_to_value(term);
    if let Value::Object(m) = &mut v {
        m.insert("__class".into(), Value::String("WP_Term".into()));
    }
    v
}

/// `user_trailingslashit( $url, $type )` (link-template.php).
pub fn user_trailingslashit(ctx: &Ctx, url: &str) -> String {
    let structure = rf_core::options::get_option_str(ctx, "permalink_structure");
    let s = if structure.ends_with('/') {
        rf_core::util::trailingslashit(url)
    } else {
        rf_core::util::untrailingslashit(url)
    };
    rf_core::hooks::apply_filters_str(
        ctx,
        "user_trailingslashit",
        s,
        &[Value::String(String::new())],
    )
}

/// `md5( $s )` as lowercase hex.
pub fn md5_hex(s: &str) -> String {
    use md5::{Digest, Md5};
    hex::encode(Md5::digest(s.as_bytes()))
}

/// Formerly the reserved `error_data` key prefix that emulated `WP_Error::$additional_data`.
/// `rf_core::WpError` now has `additional_data`; this constant is unused and kept for API
/// compatibility.
#[deprecated(note = "rf_core::WpError::additional_data replaces the prefixed error_data keys")]
pub const ADDITIONAL_DATA_PREFIX: &str = "\u{0}additional:";

/// `WP_Error::add_data( $data, $code )` (= `rf_core::WpError::add_data`).
pub fn wp_error_add_data(e: &mut rf_core::WpError, data: Value, code: Option<&str>) {
    e.add_data(data, code);
}

/// `WP_Error::add( $code, $message, $data )` (= `rf_core::WpError::add`).
pub fn wp_error_add(e: &mut rf_core::WpError, code: &str, message: String, data: Option<Value>) {
    e.add(code.to_string(), message, data);
}

/// `WP_Error::get_all_error_data( $code )` (= `rf_core::WpError::get_all_error_data`).
pub fn wp_error_get_all_error_data(e: &rf_core::WpError, code: &str) -> Vec<Value> {
    e.get_all_error_data(Some(code))
}

/// `WP_Error::merge_from( $error )` (= `rf_core::WpError::merge_from`).
pub fn wp_error_merge_from(to: &mut rf_core::WpError, from: &rf_core::WpError) {
    to.merge_from(from);
}

/// `WP_Error::get_all_error_data( $code )` without the last (current) element.
pub fn wp_error_additional_data(e: &rf_core::WpError, code: &str) -> Vec<Value> {
    e.get_additional_data(code).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_lists() {
        assert_eq!(
            wp_parse_list(&json!("a, b ,c")),
            vec![json!("a"), json!("b"), json!("c")]
        );
        assert_eq!(wp_parse_id_list(&json!("1,2,-2,x")), vec![1, 2, 0]);
        assert!(wp_is_numeric_array(&json!({"0": 1, "5": 2})));
        assert!(!wp_is_numeric_array(&json!({"a": 1})));
    }

    #[test]
    fn wp_error_data_semantics() {
        // PHP: add_data() keeps earlier data as additional data; merge_from() copies all.
        let mut a = rf_core::WpError::with_data("c", "m1", json!({"param": "x"}));
        wp_error_add_data(&mut a, json!({"status": 400}), None);
        assert_eq!(wp_error_additional_data(&a, "c"), vec![json!({"param": "x"})]);
        let mut to = rf_core::WpError::default();
        wp_error_merge_from(&mut to, &a);
        wp_error_merge_from(&mut to, &a);
        assert_eq!(to.errors["c"], vec!["m1".to_string(), "m1".to_string()]);
        assert_eq!(to.get_error_data(Some("c")), Some(&json!({"status": 400})));
        assert_eq!(
            wp_error_get_all_error_data(&to, "c"),
            vec![
                json!({"param": "x"}),
                json!({"status": 400}),
                json!({"param": "x"}),
                json!({"status": 400})
            ]
        );
        let mut e = rf_core::WpError::default();
        wp_error_add(&mut e, "z", "Z".into(), Some(json!([])));
        assert!(e.get_error_data(Some("z")).is_none());
    }

    #[test]
    fn php_sprintf() {
        assert_eq!(
            sprintf("%1$s is not of type %2$s.", &["x", "integer"]),
            "x is not of type integer."
        );
        assert_eq!(
            sprintf("%s must be greater than %d", &["p", "2.7"]),
            "p must be greater than 2"
        );
        assert_eq!(sprintf("100%% %s", &["é"]), "100% é");
    }
}
