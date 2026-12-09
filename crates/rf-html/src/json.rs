//! PHP-exact `json_encode()` / `json_decode( $json, true )` used by the Interactivity API.
//!
//! `rf_core::util::wp_json_encode` formats whole floats as `1.0` (PHP prints `1` unless
//! `JSON_PRESERVE_ZERO_FRACTION` is given) and never uses exponent notation; the
//! Interactivity API output must match PHP byte-for-byte, so this module carries its own
//! encoder with PHP's `serialize_precision = -1` float formatting.

use rf_core::Value;

/// PHP `json_encode()` flags relevant to WordPress.
#[derive(Clone, Copy, Debug, Default)]
pub struct JsonFlags {
    /// `JSON_HEX_TAG`
    pub hex_tag: bool,
    /// `JSON_HEX_AMP`
    pub hex_amp: bool,
    /// `JSON_HEX_APOS`
    pub hex_apos: bool,
    /// `JSON_HEX_QUOT`
    pub hex_quot: bool,
    /// `JSON_UNESCAPED_SLASHES`
    pub unescaped_slashes: bool,
    /// `JSON_UNESCAPED_UNICODE`
    pub unescaped_unicode: bool,
    /// `JSON_UNESCAPED_LINE_TERMINATORS`
    pub unescaped_line_terminators: bool,
}

impl JsonFlags {
    /// `JSON_HEX_TAG | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_AMP`
    pub const HEX_ALL: JsonFlags = JsonFlags {
        hex_tag: true,
        hex_amp: true,
        hex_apos: true,
        hex_quot: true,
        unescaped_slashes: false,
        unescaped_unicode: false,
        unescaped_line_terminators: false,
    };
    /// `JSON_HEX_TAG | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_LINE_TERMINATORS`
    /// (script module data printed in UTF-8 pages).
    pub const SCRIPT_MODULE_DATA: JsonFlags = JsonFlags {
        hex_tag: true,
        hex_amp: false,
        hex_apos: false,
        hex_quot: false,
        unescaped_slashes: true,
        unescaped_unicode: true,
        unescaped_line_terminators: true,
    };
}

/// PHP's `zend_gcvt()`-based double formatting.
///
/// `precision = None` is `serialize_precision = -1` (shortest round-trip, used by
/// `json_encode` and `var_export`); `Some(14)` is `precision = 14` (string casts / `echo`).
pub fn php_float_format(value: f64, precision: Option<usize>, exp_char: char) -> String {
    if value.is_nan() {
        return "NAN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "INF".into()
        } else {
            "-INF".into()
        };
    }
    let neg = value.is_sign_negative();
    let a = value.abs();
    if a == 0.0 {
        return if neg { "-0".into() } else { "0".into() };
    }
    let sci = match precision {
        None => format!("{:e}", a),
        Some(p) => format!("{:.*e}", p.saturating_sub(1), a),
    };
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp10: i32 = exp.parse().unwrap_or(0);
    let mut digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let ndigit: i32 = precision.map(|p| p as i32).unwrap_or(17);
    let decpt = exp10 + 1;
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if decpt < -3 || decpt > ndigit {
        out.push_str(&digits[..1]);
        out.push('.');
        if digits.len() > 1 {
            out.push_str(&digits[1..]);
        } else {
            out.push('0');
        }
        out.push(exp_char);
        out.push(if exp10 < 0 { '-' } else { '+' });
        out.push_str(&exp10.abs().to_string());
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
            for _ in 0..(d - digits.len()) {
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

/// PHP `(string) $value` for scalars (floats use `precision = 14`).
pub fn php_to_string(v: &Value) -> String {
    match v {
        Value::Number(n) if n.is_f64() => {
            php_float_format(n.as_f64().unwrap_or(0.0), Some(14), 'E')
        }
        other => rf_core::php::to_php_string(other),
    }
}

fn enc_str(s: &str, f: JsonFlags, out: &mut String) {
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
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c == '\u{2028}' || c == '\u{2029}')
                && f.unescaped_unicode
                && !f.unescaped_line_terminators =>
            {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c if (c as u32) > 0x7f && !f.unescaped_unicode => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn enc(v: &Value, f: JsonFlags, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else {
                out.push_str(&php_float_format(n.as_f64().unwrap_or(0.0), None, 'e'));
            }
        }
        Value::String(s) => enc_str(s, f, out),
        Value::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                enc(item, f, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            if is_php_list_object(m) {
                // A PHP array with keys 0..n-1 encodes as a JSON list.
                out.push('[');
                for (i, item) in m.values().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    enc(item, f, out);
                }
                out.push(']');
                return;
            }
            out.push('{');
            for (i, (k, item)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                enc_str(k, f, out);
                out.push(':');
                enc(item, f, out);
            }
            out.push('}');
        }
    }
}

fn is_php_list_object(m: &rf_core::Map<String, Value>) -> bool {
    !m.is_empty() && m.keys().enumerate().all(|(i, k)| *k == i.to_string())
}

/// PHP `json_encode( $value, $flags )` (compact output).
pub fn php_json_encode(v: &Value, flags: JsonFlags) -> String {
    let mut out = String::new();
    enc(v, flags, &mut out);
    out
}

/// `wp_json_encode( $value )` with default flags.
pub fn wp_json_encode(v: &Value) -> String {
    php_json_encode(v, JsonFlags::default())
}

/// PHP `json_decode( $json, true )`: `None` on invalid JSON (PHP `null`). Objects whose keys
/// are `0..n-1` become lists and empty objects become empty lists, like PHP arrays.
pub fn php_json_decode(s: &str) -> Option<Value> {
    let t = s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
    if t.is_empty() {
        return None;
    }
    let v: Value = serde_json::from_str(t).ok()?;
    Some(normalize_php_arrays(v))
}

/// Converts objects with sequential integer keys (and empty objects) into lists, the way a
/// PHP associative array decoded from JSON behaves.
pub fn normalize_php_arrays(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            if m.is_empty() {
                return Value::Array(vec![]);
            }
            if is_php_list_object(&m) {
                return Value::Array(
                    m.into_iter()
                        .map(|(_, v)| normalize_php_arrays(v))
                        .collect(),
                );
            }
            Value::Object(
                m.into_iter()
                    .map(|(k, v)| (k, normalize_php_arrays(v)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.into_iter().map(normalize_php_arrays).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_like_php() {
        let cases: &[(f64, &str, &str)] = &[
            (1.0, "1", "1"),
            (1.5, "1.5", "1.5"),
            (1e14, "100000000000000", "1.0E+14"),
            (1e15, "1000000000000000", "1.0E+15"),
            (
                123456789012345678.0,
                "1.2345678901234568e+17",
                "1.2345678901235E+17",
            ),
            (0.1, "0.1", "0.1"),
            (1e-5, "1.0e-5", "1.0E-5"),
            (0.0001, "0.0001", "0.0001"),
            (-0.0, "-0", "-0"),
            (1e100, "1.0e+100", "1.0E+100"),
            (2.5e-7, "2.5e-7", "2.5E-7"),
            (3.0e20, "3.0e+20", "3.0E+20"),
            (99999999999999.9, "99999999999999.9", "1.0E+14"),
        ];
        for (f, json, s) in cases {
            assert_eq!(php_float_format(*f, None, 'e'), *json, "json {f}");
            assert_eq!(php_float_format(*f, Some(14), 'E'), *s, "string {f}");
        }
    }

    #[test]
    fn hex_flags() {
        let v = json!({"a": "<'\"&>/é"});
        // Oracle: json_encode( array( 'a' => "<'\"&>/é" ), JSON_HEX_TAG | JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT ).
        assert_eq!(
            php_json_encode(&v, JsonFlags::HEX_ALL),
            r#"{"a":"\u003C\u0027\u0022\u0026\u003E\/\u00e9"}"#
        );
        // Oracle: json_encode( array( 'a' => "<'\"&>/é" ) ).
        assert_eq!(
            php_json_encode(&v, JsonFlags::default()),
            r#"{"a":"<'\"&>\/\u00e9"}"#
        );
        assert_eq!(
            php_json_encode(&json!({"0":1,"1":2}), JsonFlags::default()),
            "[1,2]"
        );
    }
}
