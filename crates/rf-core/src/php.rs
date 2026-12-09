//! PHP compatibility: `serialize()` / `unserialize()` (WordPress stores options and meta
//! serialized), `maybe_serialize()`, `is_serialized()`, and PHP-style scalar conversions.
//!
//! Mapping: PHP arrays with keys 0..n-1 in order → JSON arrays; other arrays → JSON objects
//! (integer keys become strings). Objects (`O:`) → JSON objects with an extra
//! `"__class"` key holding the class name unless it is `stdClass`.

use crate::Value;
use serde_json::{Map, Number};

/// PHP-compatible float to string (PHP 8 `serialize_precision = -1` / echo semantics).
pub fn float_to_string(f: f64) -> String {
    php_float_format(f, Some(14), 'E')
}

/// PHP's float formatting with `serialize_precision = -1` (shortest round-trip), as used by
/// `serialize()` and `var_export()` (exponent char `E`) and `json_encode()` (exponent `e`).
pub fn float_repr(f: f64, exp_char: char) -> String {
    php_float_format(f, None, exp_char)
}

/// PHP's `zend_gcvt()`-based double formatting.
///
/// `precision = None` is `serialize_precision = -1` (shortest round-trip; switches to
/// exponent form when the decimal exponent is < -4 or > 17); `Some(14)` is `precision = 14`
/// (string casts / `echo`), e.g. `1/3` → `0.33333333333333`, `1e20` → `1.0E+20`.
pub fn php_float_format(value: f64, precision: Option<usize>, exp_char: char) -> String {
    if value.is_nan() {
        return "NAN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "INF".into() } else { "-INF".into() };
    }
    let neg = value.is_sign_negative();
    let a = value.abs();
    if a == 0.0 {
        return if neg { "-0".into() } else { "0".into() };
    }
    let sci = match precision {
        None => format!("{a:e}"),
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

/// Serialize a value the way PHP `serialize()` does.
pub fn serialize(v: &Value) -> String {
    let mut out = String::new();
    ser(v, &mut out);
    out
}

fn ser_key(k: &str, out: &mut String) {
    // PHP converts canonical decimal integer string keys to int keys.
    if is_canonical_int(k) {
        out.push_str(&format!("i:{k};"));
    } else {
        out.push_str(&format!("s:{}:\"{}\";", k.len(), k));
    }
}

fn is_canonical_int(k: &str) -> bool {
    if k.is_empty() || k.len() > 19 {
        return false;
    }
    let digits = k.strip_prefix('-').unwrap_or(k);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return false;
    }
    if k == "-0" {
        return false;
    }
    k.parse::<i64>().is_ok()
}

fn ser(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("N;"),
        Value::Bool(b) => out.push_str(if *b { "b:1;" } else { "b:0;" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&format!("i:{i};"));
            } else if let Some(u) = n.as_u64() {
                out.push_str(&format!("i:{u};"));
            } else {
                out.push_str(&format!("d:{};", float_repr(n.as_f64().unwrap_or(0.0), 'E')));
            }
        }
        Value::String(s) => out.push_str(&format!("s:{}:\"{}\";", s.len(), s)),
        Value::Array(a) => {
            out.push_str(&format!("a:{}:{{", a.len()));
            for (i, item) in a.iter().enumerate() {
                out.push_str(&format!("i:{i};"));
                ser(item, out);
            }
            out.push('}');
        }
        Value::Object(m) => {
            if let Some(Value::String(class)) = m.get("__class") {
                let n = m.len() - 1;
                out.push_str(&format!("O:{}:\"{}\":{}:{{", class.len(), class, n));
                for (k, item) in m.iter().filter(|(k, _)| k.as_str() != "__class") {
                    out.push_str(&format!("s:{}:\"{}\";", k.len(), k));
                    ser(item, out);
                }
                out.push('}');
                return;
            }
            out.push_str(&format!("a:{}:{{", m.len()));
            for (k, item) in m {
                ser_key(k, out);
                ser(item, out);
            }
            out.push('}');
        }
    }
}

/// PHP's `unserialize_max_depth` default: arrays/objects nested deeper fail.
pub const UNSERIALIZE_MAX_DEPTH: usize = 4096;

/// Unserialize PHP data. Returns `None` on malformed input (PHP returns false), including
/// data nested deeper than [`UNSERIALIZE_MAX_DEPTH`] (PHP's `unserialize_max_depth`).
pub fn unserialize(s: &str) -> Option<Value> {
    let bytes = s.as_bytes();
    let mut p = Parser { b: bytes, i: 0, depth: 0 };
    let v = p.value()?;
    Some(v)
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    /// Current array/object nesting.
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn expect(&mut self, c: u8) -> Option<()> {
        if self.peek()? == c {
            self.i += 1;
            Some(())
        } else {
            None
        }
    }
    fn until(&mut self, c: u8) -> Option<&'a str> {
        let start = self.i;
        while self.peek()? != c {
            self.i += 1;
        }
        let s = std::str::from_utf8(&self.b[start..self.i]).ok()?;
        self.i += 1;
        Some(s)
    }
    fn string_body(&mut self) -> Option<String> {
        let len: usize = self.until(b':')?.parse().ok()?;
        self.expect(b'"')?;
        let end = self.i.checked_add(len)?;
        if end > self.b.len() {
            return None;
        }
        let s = String::from_utf8_lossy(&self.b[self.i..end]).into_owned();
        self.i = end;
        self.expect(b'"')?;
        Some(s)
    }
    fn key(&mut self) -> Option<String> {
        let t = self.peek()?;
        self.i += 1;
        self.expect(b':')?;
        match t {
            b'i' => Some(self.until(b';')?.to_string()),
            b's' => {
                let s = self.string_body()?;
                self.expect(b';')?;
                Some(s)
            }
            _ => None,
        }
    }
    fn entries(&mut self, n: usize) -> Option<Vec<(String, Value)>> {
        self.expect(b'{')?;
        self.depth += 1;
        if self.depth > UNSERIALIZE_MAX_DEPTH {
            return None;
        }
        let mut v = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            let k = self.key()?;
            let val = self.value()?;
            v.push((k, val));
        }
        self.depth -= 1;
        self.expect(b'}')?;
        Some(v)
    }
    fn value(&mut self) -> Option<Value> {
        let t = self.peek()?;
        self.i += 1;
        match t {
            b'N' => {
                self.expect(b';')?;
                Some(Value::Null)
            }
            b'b' => {
                self.expect(b':')?;
                let v = self.until(b';')?;
                Some(Value::Bool(v == "1"))
            }
            b'i' => {
                self.expect(b':')?;
                let v = self.until(b';')?;
                Some(Value::Number(v.parse::<i64>().ok()?.into()))
            }
            b'd' => {
                self.expect(b':')?;
                let v = self.until(b';')?;
                let f: f64 = match v {
                    "INF" => f64::INFINITY,
                    "-INF" => f64::NEG_INFINITY,
                    "NAN" => f64::NAN,
                    _ => v.parse().ok()?,
                };
                Some(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null))
            }
            b's' => {
                self.expect(b':')?;
                let s = self.string_body()?;
                self.expect(b';')?;
                Some(Value::String(s))
            }
            b'a' => {
                self.expect(b':')?;
                let n: usize = self.until(b':')?.parse().ok()?;
                let entries = self.entries(n)?;
                let is_list = entries.iter().enumerate().all(|(i, (k, _))| k == &i.to_string());
                if is_list {
                    Some(Value::Array(entries.into_iter().map(|(_, v)| v).collect()))
                } else {
                    let mut m = Map::new();
                    for (k, v) in entries {
                        m.insert(k, v);
                    }
                    Some(Value::Object(m))
                }
            }
            b'O' => {
                self.expect(b':')?;
                let class = self.string_body()?;
                self.expect(b':')?;
                let n: usize = self.until(b':')?.parse().ok()?;
                let entries = self.entries(n)?;
                let mut m = Map::new();
                if class != "stdClass" {
                    m.insert("__class".into(), Value::String(class));
                }
                for (k, v) in entries {
                    // protected/private props are "\0*\0name" / "\0Class\0name"
                    let k = k.rsplit('\0').next().unwrap_or(&k).to_string();
                    m.insert(k, v);
                }
                Some(Value::Object(m))
            }
            _ => None,
        }
    }
}

/// `is_serialized()` (strict mode, as WordPress uses by default).
pub fn is_serialized(data: &str) -> bool {
    let data = data.trim();
    if data == "N;" {
        return true;
    }
    if data.len() < 4 {
        return false;
    }
    let b = data.as_bytes();
    if b[1] != b':' {
        return false;
    }
    let last = *b.last().unwrap();
    if last != b';' && last != b'}' {
        return false;
    }
    match b[0] {
        b's' => data.ends_with("\";") || data.ends_with('"'),
        b'a' | b'O' | b'E' => regex_like_prefix(data, b"aOE") && last == b'}',
        b'b' | b'i' | b'd' => {
            let body = &data[2..data.len() - 1];
            last == b';'
                && match b[0] {
                    b'b' => body == "0" || body == "1",
                    b'i' => body.trim_start_matches('-').bytes().all(|c| c.is_ascii_digit()) && !body.is_empty(),
                    _ => !body.is_empty(),
                }
        }
        _ => false,
    }
}

fn regex_like_prefix(data: &str, _types: &[u8]) -> bool {
    // ^[aOE]:[0-9]+:
    let rest = &data[2..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    !digits.is_empty() && rest[digits.len()..].starts_with(':')
}

/// `maybe_unserialize()`: unserialize if serialized, else the string itself.
pub fn maybe_unserialize(s: &str) -> Value {
    if is_serialized(s) {
        if let Some(v) = unserialize(s.trim()) {
            return v;
        }
        // PHP returns false for a failed unserialize of serialized-looking data.
        return Value::Bool(false);
    }
    Value::String(s.to_string())
}

/// `maybe_serialize()`: arrays/objects are serialized; serialized strings are
/// double-serialized; scalars are stringified like PHP's DB layer would.
pub fn maybe_serialize(v: &Value) -> String {
    match v {
        Value::Array(_) | Value::Object(_) => serialize(v),
        Value::String(s) => {
            if is_serialized(s) {
                serialize(v)
            } else {
                s.clone()
            }
        }
        other => to_php_string(other),
    }
}

/// PHP `(string)` cast semantics.
pub fn to_php_string(v: &Value) -> String {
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
        Value::Array(_) | Value::Object(_) => "Array".into(),
    }
}

/// PHP truthiness (`if ($v)`).
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !(s.is_empty() || s == "0"),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// PHP `intval()` for strings: leading whitespace, optional sign, digits; else 0.
pub fn intval(s: &str) -> i64 {
    let t = s.trim_start();
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: i64 = digits.parse().unwrap_or(if digits.is_empty() { 0 } else { i64::MAX });
    if neg { -n } else { n }
}

/// `intval()` for any value.
pub fn value_intval(v: &Value) -> i64 {
    match v {
        Value::Null => 0,
        Value::Bool(b) => *b as i64,
        Value::Number(n) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
        Value::String(s) => intval(s),
        Value::Array(a) => !a.is_empty() as i64,
        Value::Object(m) => !m.is_empty() as i64,
    }
}

/// `absint()`.
pub fn absint(v: &Value) -> u64 {
    value_intval(v).unsigned_abs()
}

/// PHP `floatval()` on a string.
pub fn floatval(s: &str) -> f64 {
    let t = s.trim_start();
    let mut end = 0;
    let b = t.as_bytes();
    let mut seen_digit = false;
    let mut seen_dot = false;
    let mut seen_e = false;
    while end < b.len() {
        let c = b[end];
        if c.is_ascii_digit() {
            seen_digit = true;
        } else if (c == b'-' || c == b'+') && (end == 0 || matches!(b[end - 1], b'e' | b'E')) {
        } else if c == b'.' && !seen_dot && !seen_e {
            seen_dot = true;
        } else if (c == b'e' || c == b'E') && seen_digit && !seen_e {
            seen_e = true;
        } else {
            break;
        }
        end += 1;
    }
    t[..end].parse().unwrap_or(0.0)
}

/// PHP `is_numeric()`.
pub fn is_numeric(s: &str) -> bool {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']).trim_end_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    if t.is_empty() {
        return false;
    }
    t.parse::<f64>().is_ok() && !t.eq_ignore_ascii_case("nan") && !t.to_ascii_lowercase().contains("inf")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip() {
        let s = r#"a:3:{s:3:"foo";s:3:"bar";i:5;a:2:{i:0;b:1;i:1;N;}s:1:"d";d:0.5;}"#;
        let v = unserialize(s).unwrap();
        assert_eq!(v, json!({"foo":"bar","5":[true,null],"d":0.5}));
        assert_eq!(serialize(&v), s);
    }
    #[test]
    fn utf8_lengths() {
        let v = json!("héllo");
        assert_eq!(serialize(&v), "s:6:\"héllo\";");
        assert_eq!(unserialize("s:6:\"héllo\";").unwrap(), v);
    }
    #[test]
    fn wp_user_roles() {
        let s = r#"a:1:{s:13:"administrator";a:2:{s:4:"name";s:13:"Administrator";s:12:"capabilities";a:1:{s:13:"switch_themes";b:1;}}}"#;
        let v = unserialize(s).unwrap();
        assert_eq!(v["administrator"]["capabilities"]["switch_themes"], json!(true));
        assert_eq!(serialize(&v), s);
    }
    #[test]
    fn detection() {
        assert!(is_serialized("a:0:{}"));
        assert!(is_serialized("s:3:\"abc\";"));
        assert!(is_serialized("i:5;"));
        assert!(is_serialized("b:0;"));
        assert!(!is_serialized("hello"));
        assert!(!is_serialized("a:b"));
        assert_eq!(maybe_unserialize("plain"), json!("plain"));
        assert_eq!(maybe_serialize(&json!(5)), "5");
        assert_eq!(maybe_serialize(&json!(false)), "");
    }
    #[test]
    fn php_scalars() {
        assert_eq!(intval(" 12abc"), 12);
        assert_eq!(intval("-3"), -3);
        assert_eq!(intval("abc"), 0);
        assert_eq!(float_to_string(0.1), "0.1");
        assert_eq!(float_to_string(2.0), "2");
        assert_eq!(float_to_string(1.0 / 3.0), "0.33333333333333");
        assert_eq!(float_to_string(1e20), "1.0E+20");
        assert_eq!(float_to_string(99999999999999.9), "1.0E+14");
        assert_eq!(float_to_string(0.1 + 0.2), "0.3");
        assert_eq!(float_repr(0.1 + 0.2, 'E'), "0.30000000000000004");
        assert_eq!(float_repr(1e17, 'e'), "1.0e+17");
        assert_eq!(float_repr(1e-5, 'e'), "1.0e-5");
        assert_eq!(serialize(&serde_json::json!(1.5)), "d:1.5;");
        assert!(is_numeric("1e3"));
        assert!(!is_numeric("12a"));
    }

    /// `unserialize_max_depth = 4096` (expected results from PHP 8.3).
    #[test]
    fn unserialize_depth_limit() {
        // Deep values need more than the 2 MiB test-thread stack in debug builds.
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let nested = |n: usize, open: &str| format!("{}N;{}", open.repeat(n), "}".repeat(n));
                assert!(unserialize(&nested(4096, "a:1:{i:0;")).is_some());
                assert!(unserialize(&nested(4097, "a:1:{i:0;")).is_none());
                assert!(unserialize(&nested(4096, "O:8:\"stdClass\":1:{s:1:\"a\";")).is_some());
                assert!(unserialize(&nested(4097, "O:8:\"stdClass\":1:{s:1:\"a\";")).is_none());
                // Far deeper input fails fast instead of overflowing the stack.
                assert!(unserialize(&nested(1_000_000, "a:1:{i:0;")).is_none());
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
