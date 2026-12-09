//! PHP value semantics used by the XML-RPC server: `isset()`, `empty()`, `(string)`,
//! `(int)`, array access on mixed values, `wp_slash()`, `htmlspecialchars()` (PHP 8.1+
//! defaults) and the marker objects used for `IXR_Date` / `IXR_Base64` / binary strings.
//!
//! The server keeps request parameters and results as [`Value`]s (PHP `mixed`):
//! * `<array>` → `Value::Array`, `<struct>` → `Value::Object` (member order kept);
//! * `IXR_Date` → `{"__class":"IXR_Date","year":..,"month":..,"day":..,"hour":..,
//!   "minute":..,"second":..,"timezone":..}` (the object's public properties);
//! * `IXR_Base64` → `{"__class":"IXR_Base64","data":<string>}`;
//! * a decoded `<base64>` that is not valid UTF-8 → `{"__class":"__binary","base64":..}`
//!   (a PHP binary string; [`php_bytes`] returns its bytes).

use base64::Engine;
use rf_core::Value;
use rf_core::php::{float_to_string, is_numeric};
use serde_json::Map;

/// PHP `isset( $v[$key] )`.
pub fn isset(v: &Value, key: &str) -> bool {
    !matches!(index(v, key), Value::Null)
}

/// PHP `$v[$key]` on a mixed value (`null` for missing keys / non-arrays; string offsets
/// for strings).
pub fn index(v: &Value, key: &str) -> Value {
    match v {
        Value::Object(m) => {
            if is_marker(v) {
                return Value::Null;
            }
            m.get(key).cloned().unwrap_or(Value::Null)
        }
        Value::Array(a) => match key.parse::<usize>() {
            Ok(i) if i.to_string() == key => a.get(i).cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        },
        Value::String(s) => match key.parse::<i64>() {
            Ok(i) if i.to_string() == key => {
                let b = s.as_bytes();
                let idx = if i < 0 { b.len() as i64 + i } else { i };
                if idx >= 0 && (idx as usize) < b.len() {
                    Value::String(
                        String::from_utf8_lossy(&b[idx as usize..idx as usize + 1]).into_owned(),
                    )
                } else {
                    Value::Null
                }
            }
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

/// PHP `$v[$i]`.
pub fn at(v: &Value, i: usize) -> Value {
    index(v, &i.to_string())
}

/// PHP `empty( $v )`.
pub fn empty(v: &Value) -> bool {
    if is_marker(v) {
        return false;
    }
    !rf_core::php::truthy(v)
}

/// PHP truthiness (`(bool) $v`), objects (markers) are always true.
pub fn truthy(v: &Value) -> bool {
    !empty(v)
}

/// Is this one of the marker objects (`IXR_Date`, `IXR_Base64`, binary string, `IXR_Error`,
/// `WP_Error`)?
pub fn is_marker(v: &Value) -> bool {
    class_of(v).is_some()
}

/// The `__class` of a marker object.
pub fn class_of(v: &Value) -> Option<&str> {
    v.get("__class").and_then(Value::as_str)
}

/// PHP `get_debug_type()` (as used in `TypeError` messages).
pub fn type_name(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Number(n) if n.is_f64() => "float".into(),
        Value::Number(_) => "int".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(_) => match class_of(v) {
            Some("__binary") => "string".into(),
            Some(c) => c.to_string(),
            None => "array".into(),
        },
    }
}

/// PHP `is_array()`.
pub fn is_array(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(_) => !is_marker(v),
        _ => false,
    }
}

/// PHP `is_string()` (binary strings included).
pub fn is_string(v: &Value) -> bool {
    matches!(v, Value::String(_)) || class_of(v) == Some("__binary")
}

/// PHP `is_int()`.
pub fn is_int(v: &Value) -> bool {
    matches!(v, Value::Number(n) if n.is_i64() || n.is_u64())
}

/// PHP `count()` of an array (0 for scalars... PHP 8 throws; callers check `is_array`).
pub fn count(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.len(),
        Value::Object(m) if !is_marker(v) => m.len(),
        _ => 0,
    }
}

/// Iterate a PHP array as `(key, value)` pairs.
pub fn entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        Value::Object(m) if !is_marker(v) => {
            m.iter().map(|(k, x)| (k.clone(), x.clone())).collect()
        }
        _ => Vec::new(),
    }
}

/// The values of a PHP array (`array_values()`), or `[v]` for `(array) $scalar`.
pub fn values(v: &Value) -> Vec<Value> {
    entries(v).into_iter().map(|(_, x)| x).collect()
}

/// PHP `(array) $v`.
pub fn to_array(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Null => Vec::new(),
        _ if is_array(v) => entries(v),
        _ => vec![("0".into(), v.clone())],
    }
}

/// PHP `(string) $v`.
pub fn to_str(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(true) => "1".into(),
        Value::Bool(false) => String::new(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                float_to_string(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => s.clone(),
        Value::Array(_) => "Array".into(),
        Value::Object(_) => match class_of(v) {
            Some("__binary") => {
                String::from_utf8_lossy(&php_bytes(v).unwrap_or_default()).into_owned()
            }
            _ => "Array".into(),
        },
    }
}

/// The bytes of a PHP string value (binary marker or UTF-8 string).
pub fn php_bytes(v: &Value) -> Option<Vec<u8>> {
    match v {
        Value::String(s) => Some(s.as_bytes().to_vec()),
        _ if class_of(v) == Some("__binary") => {
            let b = v.get("base64").and_then(Value::as_str).unwrap_or("");
            base64::engine::general_purpose::STANDARD.decode(b).ok()
        }
        _ => None,
    }
}

/// A PHP string from raw bytes: a `Value::String` when valid UTF-8, else a binary marker.
pub fn bytes_value(b: Vec<u8>) -> Value {
    match String::from_utf8(b) {
        Ok(s) => Value::String(s),
        Err(e) => {
            let mut m = Map::new();
            m.insert("__class".into(), Value::from("__binary"));
            m.insert(
                "base64".into(),
                Value::from(base64::engine::general_purpose::STANDARD.encode(e.into_bytes())),
            );
            Value::Object(m)
        }
    }
}

/// PHP `(int) $string`: leading numeric prefix (`"12abc"` → 12, `"1e3"` → 1000).
pub fn int_cast_str(s: &str) -> i64 {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let b = t.as_bytes();
    let mut end = 0;
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    let ds = end;
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    let int_digits = end - ds;
    let mut is_float = false;
    if end < b.len() && b[end] == b'.' {
        let mut e2 = end + 1;
        while e2 < b.len() && b[e2].is_ascii_digit() {
            e2 += 1;
        }
        if int_digits > 0 || e2 > end + 1 {
            is_float = true;
            end = e2;
        }
    }
    if int_digits == 0 && !is_float {
        return 0;
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e2 = end + 1;
        if e2 < b.len() && (b[e2] == b'+' || b[e2] == b'-') {
            e2 += 1;
        }
        let es = e2;
        while e2 < b.len() && b[e2].is_ascii_digit() {
            e2 += 1;
        }
        if e2 > es {
            is_float = true;
            end = e2;
        }
    }
    let num = &t[..end];
    if is_float {
        let f: f64 = num.parse().unwrap_or(0.0);
        return float_to_int(f);
    }
    match num.parse::<i64>() {
        Ok(i) => i,
        Err(_) => {
            if num.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        }
    }
}

/// PHP float → int conversion (truncation; out of range → saturate).
pub fn float_to_int(f: f64) -> i64 {
    if f.is_nan() || f.is_infinite() {
        return 0;
    }
    if f >= 9.223_372_036_854_776e18 {
        return i64::MAX;
    }
    if f <= -9.223_372_036_854_776e18 {
        return i64::MIN;
    }
    f as i64
}

/// PHP `(int) $v`.
pub fn int_cast(v: &Value) -> i64 {
    match v {
        Value::Null => 0,
        Value::Bool(b) => *b as i64,
        Value::Number(n) => n.as_i64().unwrap_or_else(|| {
            n.as_u64()
                .map(|u| u as i64)
                .unwrap_or_else(|| float_to_int(n.as_f64().unwrap_or(0.0)))
        }),
        Value::String(s) => int_cast_str(s),
        Value::Array(a) => !a.is_empty() as i64,
        Value::Object(_) => match class_of(v) {
            Some("__binary") => int_cast_str(&to_str(v)),
            Some(_) => 1,
            None => (count(v) > 0) as i64,
        },
    }
}

/// `absint()`.
pub fn absint(v: &Value) -> u64 {
    int_cast(v).unsigned_abs()
}

/// PHP `(float) $v`.
pub fn float_cast(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        _ => int_cast(v) as f64,
    }
}

/// PHP `is_numeric( $v )`.
pub fn is_numeric_value(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => php_is_numeric(s),
        _ => false,
    }
}

/// PHP 8 `is_numeric()` on a string (leading whitespace allowed, trailing whitespace allowed).
pub fn php_is_numeric(s: &str) -> bool {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let t = t.trim_end_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    if t.is_empty() {
        return false;
    }
    let b = t.as_bytes();
    let mut i = 0;
    if b[0] == b'+' || b[0] == b'-' {
        i = 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - ds;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        digits += i - fs;
    }
    if digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let es = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == es {
            return false;
        }
    }
    i == b.len() && is_numeric(t)
}

/// PHP `wp_slash()` on a string (`addslashes`): `'`, `"`, `\` and NUL are escaped.
pub fn wp_slash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\'' | '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\0"),
            _ => out.push(c),
        }
    }
    out
}

/// PHP `wp_slash()` on a mixed value (strings only, like `wp_slash()` for scalars).
pub fn wp_slash_value(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(wp_slash(s)),
        _ => v.clone(),
    }
}

/// PHP `stripslashes()` / `wp_unslash()` on a string.
pub fn wp_unslash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('0') => out.push('\0'),
                Some(n) => out.push(n),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// PHP 8.1+ `htmlspecialchars( $s )` (`ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`,
/// double encoding on).
pub fn htmlspecialchars(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            _ => out.push(c),
        }
    }
    out
}

/// PHP `trim()` default character set.
pub fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
}

/// PHP `in_array( $needle, $haystack, true )` for strings.
pub fn in_array_str(needle: &str, haystack: &Value) -> bool {
    values(haystack).iter().any(|v| v.as_str() == Some(needle))
}

/// PHP `array_key_exists()` for a struct/array value.
pub fn key_exists(v: &Value, key: &str) -> bool {
    match v {
        Value::Object(m) if !is_marker(v) => m.contains_key(key),
        Value::Array(a) => key
            .parse::<usize>()
            .is_ok_and(|i| i < a.len() && i.to_string() == key),
        _ => false,
    }
}

/// Set `$v[$key] = $x` (turning a list into a map when needed, like PHP arrays).
pub fn set(v: &mut Value, key: &str, x: Value) {
    match v {
        Value::Object(m) => {
            m.insert(key.to_string(), x);
        }
        Value::Array(a) => {
            if let Ok(i) = key.parse::<usize>() {
                if i < a.len() && i.to_string() == key {
                    a[i] = x;
                    return;
                }
                if i == a.len() && i.to_string() == key {
                    a.push(x);
                    return;
                }
            }
            let mut m = Map::new();
            for (i, e) in a.drain(..).enumerate() {
                m.insert(i.to_string(), e);
            }
            m.insert(key.to_string(), x);
            *v = Value::Object(m);
        }
        _ => {
            let mut m = Map::new();
            m.insert(key.to_string(), x);
            *v = Value::Object(m);
        }
    }
}

/// `unset( $v[$key] )`.
pub fn unset(v: &mut Value, key: &str) {
    match v {
        Value::Object(m) => {
            m.shift_remove(key);
        }
        Value::Array(a) => {
            if let Ok(i) = key.parse::<usize>()
                && i < a.len()
            {
                let mut m = Map::new();
                for (j, e) in a.drain(..).enumerate() {
                    if j != i {
                        m.insert(j.to_string(), e);
                    }
                }
                *v = Value::Object(m);
            }
        }
        _ => {}
    }
}

/// `wp_validate_boolean( $value )`.
pub fn wp_validate_boolean(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) if s.eq_ignore_ascii_case("false") => false,
        _ => truthy(v),
    }
}

/// A PHP list from values.
pub fn list(v: Vec<Value>) -> Value {
    Value::Array(v)
}

/// The `WP_Error` object as PHP's `get_object_vars()` sees it from outside the class
/// (public `errors` and `error_data`), e.g. when a method returns a `WP_Error`.
pub fn wp_error_object(e: &rf_core::WpError) -> Value {
    let mut errors = Map::new();
    for (code, msgs) in &e.errors {
        errors.insert(
            code.clone(),
            Value::Array(msgs.iter().map(|m| Value::from(m.as_str())).collect()),
        );
    }
    let mut data = Map::new();
    for (code, d) in &e.error_data {
        data.insert(code.clone(), d.clone());
    }
    let mut m = Map::new();
    m.insert("errors".into(), Value::Object(errors));
    m.insert("error_data".into(), Value::Object(data));
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn casts() {
        assert_eq!(int_cast_str("12abc"), 12);
        assert_eq!(int_cast_str("1e3"), 1000);
        assert_eq!(int_cast_str(" 1.9"), 1);
        assert_eq!(int_cast_str("abc"), 0);
        assert_eq!(int_cast_str("-5"), -5);
        assert_eq!(int_cast_str("99999999999999999999"), i64::MAX);
        assert!(php_is_numeric(" 12"));
        assert!(php_is_numeric("12 "));
        assert!(php_is_numeric("1e3"));
        assert!(!php_is_numeric("12a"));
        assert!(!php_is_numeric("."));
        assert_eq!(to_str(&json!(1.5)), "1.5");
        assert_eq!(to_str(&json!(true)), "1");
        assert_eq!(index(&json!("abc"), "1"), json!("b"));
        assert_eq!(index(&json!(["a", "b"]), "1"), json!("b"));
        assert_eq!(index(&json!(["a", "b"]), "x"), Value::Null);
        assert_eq!(wp_slash("a'b\"c\\"), "a\\'b\\\"c\\\\");
        assert_eq!(wp_unslash("a\\'b"), "a'b");
        assert_eq!(
            htmlspecialchars("<a href='x'>&amp;</a>"),
            "&lt;a href=&#039;x&#039;&gt;&amp;amp;&lt;/a&gt;"
        );
    }

    #[test]
    fn set_unset() {
        let mut v = json!(["a", "b"]);
        set(&mut v, "2", json!("c"));
        assert_eq!(v, json!(["a", "b", "c"]));
        set(&mut v, "x", json!(1));
        assert_eq!(v, json!({"0":"a","1":"b","2":"c","x":1}));
        unset(&mut v, "x");
        assert_eq!(v, json!({"0":"a","1":"b","2":"c"}));
    }
}
