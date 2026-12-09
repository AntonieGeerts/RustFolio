//! PHP-exact JSON helpers used by the block API.
//!
//! WordPress block code encodes PHP arrays with `json_encode()`/`wp_json_encode()` and decodes
//! block attributes with `json_decode( $json, true )`. Two PHP peculiarities matter for
//! byte-for-byte fidelity and are reproduced here:
//!
//! * PHP arrays have no object/list distinction: an empty array encodes as `[]` and an
//!   array whose keys are exactly `0..n-1` (in order) encodes as a JSON list. Decoded JSON
//!   objects therefore round-trip as `[]` when empty. [`php_shape`] applies that
//!   normalization to a [`Value`].
//! * Floats are printed with `serialize_precision = -1` (shortest round-trip digits, no
//!   `.0` suffix for integral values, exponent notation outside `1e-4 ..= 1e17`), see
//!   [`php_float_repr`].
//!
//! [`php_json_encode`] implements `json_encode()` with the flags the block API uses.

use rf_core::Value;
use serde_json::Map;

/// `json_encode()` option flags (subset used by WordPress).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhpJsonFlags {
    /// `JSON_UNESCAPED_SLASHES`
    pub unescaped_slashes: bool,
    /// `JSON_UNESCAPED_UNICODE`
    pub unescaped_unicode: bool,
    /// `JSON_UNESCAPED_LINE_TERMINATORS`
    pub unescaped_line_terminators: bool,
    /// `JSON_PRETTY_PRINT`
    pub pretty_print: bool,
    /// `JSON_HEX_TAG`
    pub hex_tag: bool,
    /// `JSON_HEX_AMP`
    pub hex_amp: bool,
    /// `JSON_HEX_APOS`
    pub hex_apos: bool,
    /// `JSON_HEX_QUOT`
    pub hex_quot: bool,
    /// `JSON_PRESERVE_ZERO_FRACTION`
    pub preserve_zero_fraction: bool,
}

impl PhpJsonFlags {
    /// `JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE` (used by `serialize_block_attributes()`).
    pub const UNESCAPED_SLASHES_UNICODE: PhpJsonFlags = PhpJsonFlags {
        unescaped_slashes: true,
        unescaped_unicode: true,
        unescaped_line_terminators: false,
        pretty_print: false,
        hex_tag: false,
        hex_amp: false,
        hex_apos: false,
        hex_quot: false,
        preserve_zero_fraction: false,
    };
}

/// PHP `json_encode( $value )` (default flags) of a value treated as PHP arrays
/// (see [`php_shape`]).
pub fn php_json_encode_default(v: &Value) -> String {
    php_json_encode(v, PhpJsonFlags::default())
}

/// PHP `json_encode( $value, $flags )`. Objects are first normalized with [`php_shape`]
/// because every map in RustFolio stands for a PHP array.
pub fn php_json_encode(v: &Value, flags: PhpJsonFlags) -> String {
    let mut out = String::new();
    enc(v, flags, 0, &mut out);
    out
}

/// Whether a map's keys are exactly `"0".."n-1"` in order (a PHP "list").
pub fn is_php_list(m: &Map<String, Value>) -> bool {
    m.keys().enumerate().all(|(i, k)| *k == i.to_string())
}

/// Normalize a value to the shape PHP would produce when encoding the equivalent PHP
/// array: empty maps become `[]`, maps keyed `0..n-1` become lists (recursively).
pub fn php_shape(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            if m.is_empty() || is_php_list(m) {
                Value::Array(m.values().map(php_shape).collect())
            } else {
                Value::Object(m.iter().map(|(k, v)| (k.clone(), php_shape(v))).collect())
            }
        }
        Value::Array(a) => Value::Array(a.iter().map(php_shape).collect()),
        other => other.clone(),
    }
}

/// `json_decode( $json, true )`: `None` (PHP `null`) on any decoding error.
/// Integers beyond the PHP integer range decode as floats, like PHP.
pub fn php_json_decode_assoc(s: &str) -> Option<Value> {
    serde_json::from_str::<Value>(s).ok().map(php_int_overflow_to_float)
}

fn php_int_overflow_to_float(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_u64() && n.as_i64().is_none() => {
            n.as_f64().and_then(serde_json::Number::from_f64).map(Value::Number).unwrap_or(Value::Null)
        }
        Value::Array(a) => Value::Array(a.into_iter().map(php_int_overflow_to_float).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, php_int_overflow_to_float(v))).collect()),
        other => other,
    }
}

/// PHP float formatting as done by `json_encode()`/`var_export()` with
/// `serialize_precision = -1`.
pub fn php_float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NAN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF".into() } else { "-INF".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let neg = f < 0.0;
    // Rust's `{:e}` prints the shortest round-trip digits, e.g. "1.5e-7", "1e20".
    let s = format!("{:e}", f.abs());
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let decpt = exp + 1;
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if !(-3..=17).contains(&decpt) {
        // Exponential form: d.ddde[+-]x (PHP always prints at least one fractional digit).
        out.push_str(&digits[..1]);
        out.push('.');
        if digits.len() > 1 {
            out.push_str(&digits[1..]);
        } else {
            out.push('0');
        }
        out.push('e');
        let e = decpt - 1;
        out.push(if e < 0 { '-' } else { '+' });
        out.push_str(&e.abs().to_string());
    } else if decpt <= 0 {
        out.push_str("0.");
        for _ in 0..(-decpt) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let d = decpt as usize;
        if digits.len() <= d {
            out.push_str(&digits);
            for _ in digits.len()..d {
                out.push('0');
            }
        } else {
            out.push_str(&digits[..d]);
            out.push('.');
            out.push_str(&digits[d..]);
        }
    }
    out
}

fn enc_str(s: &str, f: PhpJsonFlags, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' if f.hex_quot => out.push_str("\\u0022"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if !f.unescaped_slashes => out.push_str("\\/"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' if f.hex_tag => out.push_str("\\u003C"),
            '>' if f.hex_tag => out.push_str("\\u003E"),
            '&' if f.hex_amp => out.push_str("\\u0026"),
            '\'' if f.hex_apos => out.push_str("\\u0027"),
            c if (c as u32) < 0x20 => {
                let n = c as u32;
                out.push_str("\\u00");
                out.push(HEX[(n >> 4) as usize] as char);
                out.push(HEX[(n & 0xf) as usize] as char);
            }
            c if (c as u32) > 0x7f
                && (!f.unescaped_unicode || (!f.unescaped_line_terminators && (c == '\u{2028}' || c == '\u{2029}'))) =>
            {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str("\\u");
                    for shift in [12, 8, 4, 0] {
                        out.push(HEX[((*u >> shift) & 0xf) as usize] as char);
                    }
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn indent(n: usize, out: &mut String) {
    for _ in 0..n {
        out.push_str("    ");
    }
}

fn enc_number(n: &serde_json::Number, f: PhpJsonFlags, out: &mut String) {
    if let Some(i) = n.as_i64() {
        out.push_str(&i.to_string());
    } else if let Some(u) = n.as_u64() {
        out.push_str(&u.to_string());
    } else {
        let x = n.as_f64().unwrap_or(0.0);
        let s = php_float_repr(x);
        out.push_str(&s);
        if f.preserve_zero_fraction && !s.contains(['.', 'e']) && x.is_finite() {
            out.push_str(".0");
        }
    }
}

fn enc_list<'a>(items: impl ExactSizeIterator<Item = &'a Value>, f: PhpJsonFlags, depth: usize, out: &mut String) {
    if items.len() == 0 {
        out.push_str("[]");
        return;
    }
    out.push('[');
    for (i, item) in items.enumerate() {
        if i > 0 {
            out.push(',');
        }
        if f.pretty_print {
            out.push('\n');
            indent(depth + 1, out);
        }
        enc(item, f, depth + 1, out);
    }
    if f.pretty_print {
        out.push('\n');
        indent(depth, out);
    }
    out.push(']');
}

fn enc(v: &Value, f: PhpJsonFlags, depth: usize, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => enc_number(n, f, out),
        Value::String(s) => enc_str(s, f, out),
        Value::Array(a) => enc_list(a.iter(), f, depth, out),
        Value::Object(m) => {
            if m.is_empty() || is_php_list(m) {
                enc_list(m.values(), f, depth, out);
                return;
            }
            out.push('{');
            for (i, (k, item)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if f.pretty_print {
                    out.push('\n');
                    indent(depth + 1, out);
                }
                enc_str(k, f, out);
                out.push(':');
                if f.pretty_print {
                    out.push(' ');
                }
                enc(item, f, depth + 1, out);
            }
            if f.pretty_print {
                out.push('\n');
                indent(depth, out);
            }
            out.push('}');
        }
    }
}

/// PHP `empty()` semantics for a value.
pub fn php_empty(v: &Value) -> bool {
    !rf_core::php::truthy(v)
}

/// PHP `empty()` for a string (`""` and `"0"` are empty).
pub fn php_empty_str(s: &str) -> bool {
    s.is_empty() || s == "0"
}

/// PHP `isset()`-style nested lookup: `$v[k1][k2]...` (lists are indexed by position).
pub fn dig<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for k in path {
        cur = match cur {
            Value::Object(m) => m.get(*k)?,
            Value::Array(a) => a.get(k.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    if cur.is_null() { None } else { Some(cur) }
}

/// `_wp_array_get( $input_array, $path, $default_value )`.
pub fn wp_array_get(v: &Value, path: &[&str], default: Value) -> Value {
    if path.is_empty() {
        return default;
    }
    let mut cur = v;
    for k in path {
        let next = match cur {
            Value::Object(m) => m.get(*k),
            Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        };
        match next {
            // `isset()` fails on null values too.
            Some(n) if !n.is_null() => cur = n,
            _ => return default,
        }
    }
    cur.clone()
}

/// Borrowing `_wp_array_get()`: the value at `path` (every step `isset()`), or `None` where
/// PHP would return the default. Avoids cloning when only a test of the value is needed.
pub fn wp_array_get_ref<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    if path.is_empty() {
        return None;
    }
    let mut cur = v;
    for k in path {
        let next = match cur {
            Value::Object(m) => m.get(*k),
            Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        };
        match next {
            Some(n) if !n.is_null() => cur = n,
            _ => return None,
        }
    }
    Some(cur)
}

/// `_wp_array_set( $input_array, $path, $value )`: creates intermediate maps as needed.
pub fn wp_array_set(v: &mut Value, path: &[&str], value: Value) {
    if path.is_empty() {
        return;
    }
    let mut cur = v;
    for (i, k) in path.iter().enumerate() {
        let m = ensure_object(cur);
        if i == path.len() - 1 {
            m.insert((*k).to_string(), value);
            return;
        }
        let entry = m.entry((*k).to_string()).or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() && !entry.is_array() {
            *entry = Value::Object(Map::new());
        }
        cur = entry;
    }
}

/// Coerce a value into a map the way PHP auto-vivifies arrays: `null`/scalars become an
/// empty map; lists become maps keyed by their indexes.
pub fn ensure_object(v: &mut Value) -> &mut Map<String, Value> {
    if !v.is_object() {
        let m = match std::mem::take(v) {
            Value::Array(a) => a.into_iter().enumerate().map(|(i, x)| (i.to_string(), x)).collect(),
            _ => Map::new(),
        };
        *v = Value::Object(m);
    }
    match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

/// Iterate the values of a PHP array represented as either a list or a map.
pub fn php_values(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(m) => m.values().collect(),
        _ => Vec::new(),
    }
}

/// Order-sensitive equality, like PHP's `===` on arrays (maps compare keys *and* order).
pub fn php_identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|((ka, va), (kb, vb))| ka == kb && php_identical(va, vb))
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| php_identical(p, q)),
        (Value::Object(x), Value::Array(y)) | (Value::Array(y), Value::Object(x)) => {
            // Both are PHP arrays: identical when the map is a list with the same items.
            (x.is_empty() && y.is_empty()) || (is_php_list(x) && x.len() == y.len() && x.values().zip(y).all(|(p, q)| php_identical(p, q)))
        }
        (Value::Number(x), Value::Number(y)) => {
            // int vs float are different types in PHP.
            match (x.as_i64(), y.as_i64()) {
                (Some(i), Some(j)) => i == j,
                _ => x.is_f64() == y.is_f64() && x.as_f64() == y.as_f64(),
            }
        }
        _ => a == b,
    }
}

/// Order-sensitive identity of two maps (`===` on PHP arrays).
pub fn php_identical_maps(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|((ka, va), (kb, vb))| ka == kb && php_identical(va, vb))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_like_php() {
        // Captured from PHP: json_encode([1.0, 0.1, 1e20, 1.5e-7, -0.0, 1e15])
        let v = json!([1.0, 0.1, 1e20, 1.5e-7, -0.0, 1e15]);
        assert_eq!(php_json_encode_default(&v), "[1,0.1,1.0e+20,1.5e-7,-0,1000000000000000]");
        assert_eq!(php_float_repr(0.0001), "0.0001");
        assert_eq!(php_float_repr(0.00001), "1.0e-5");
        assert_eq!(php_float_repr(123.456), "123.456");
        assert_eq!(php_float_repr(1e17), "1.0e+17");
        assert_eq!(php_float_repr(1e16), "10000000000000000");
        assert_eq!(php_float_repr(123456789012345678.0), "1.2345678901234568e+17");
        assert_eq!(php_float_repr(1e18), "1.0e+18");
    }

    #[test]
    fn shapes_and_escapes() {
        let v = json!({"a": {}, "b": {"0": "x", "1": "y"}, "c": "é/<>\u{2028}"});
        assert_eq!(php_json_encode_default(&v), r#"{"a":[],"b":["x","y"],"c":"\u00e9\/<>\u2028"}"#);
        assert_eq!(
            php_json_encode(&v, PhpJsonFlags::UNESCAPED_SLASHES_UNICODE),
            "{\"a\":[],\"b\":[\"x\",\"y\"],\"c\":\"é/<>\\u2028\"}"
        );
    }

    #[test]
    fn array_helpers() {
        let mut v = json!(null);
        wp_array_set(&mut v, &["metadata", "name"], json!("x"));
        assert_eq!(v, json!({"metadata": {"name": "x"}}));
        assert_eq!(wp_array_get(&v, &["metadata", "name"], json!(null)), json!("x"));
        assert_eq!(wp_array_get(&v, &["metadata", "nope"], json!(3)), json!(3));
        assert!(php_identical(&json!({"a":1,"b":2}), &json!({"a":1,"b":2})));
        assert!(!php_identical(&json!({"a":1,"b":2}), &json!({"b":2,"a":1})));
        assert!(!php_identical(&json!(1), &json!(1.0)));
    }
}
