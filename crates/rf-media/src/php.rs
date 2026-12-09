//! Small PHP built-ins used by the media code (`pathinfo()`, `dirname()`, `preg_quote()`,
//! `round()`, `str_replace()` with arrays, `(string)` of numbers ...).

use rf_core::Value;
use rf_core::php::{to_php_string, value_intval};

/// PHP `basename( $path )` (no suffix), `/`-separated.
pub fn basename(path: &str) -> String {
    rf_formatting::phpfn::basename(path, "")
}

/// PHP `dirname( $path )`.
pub fn dirname(path: &str) -> String {
    rf_models::attachments::php_dirname(path)
}

/// PHP `pathinfo( $path, PATHINFO_EXTENSION )`: the part of the basename after the last
/// dot ("" when there is no dot).
pub fn pathinfo_extension(path: &str) -> String {
    let base = basename(path);
    match base.rfind('.') {
        Some(i) => base[i + 1..].to_string(),
        None => String::new(),
    }
}

/// PHP `pathinfo( $path, PATHINFO_FILENAME )`: the basename without the last extension.
pub fn pathinfo_filename(path: &str) -> String {
    let base = basename(path);
    match base.rfind('.') {
        Some(i) => base[..i].to_string(),
        None => base,
    }
}

/// PHP `pathinfo( $path, PATHINFO_DIRNAME )` ("." for a bare file name).
pub fn pathinfo_dirname(path: &str) -> String {
    if !path.contains('/') {
        return ".".into();
    }
    dirname(path)
}

/// `wp_basename( $path, $suffix )`.
pub fn wp_basename(path: &str, suffix: &str) -> String {
    rf_formatting::url::wp_basename(path, suffix)
}

/// PHP `preg_quote( $s )` (default delimiter: none).
pub fn preg_quote(s: &str) -> String {
    rf_formatting::shortcodes::preg_quote(s, None)
}

/// PHP `round( $x )` (half away from zero, with PHP's pre-rounding).
pub fn round(x: f64) -> f64 {
    rf_l10n::php_round(x, 0)
}

/// PHP `round( $x, $precision )`.
pub fn round_prec(x: f64, precision: i32) -> f64 {
    rf_l10n::php_round(x, precision)
}

/// PHP `str_replace( array( $a, $b ), $to, $subject )`: sequential replacement.
pub fn str_replace2(subject: &str, from: &[&str], to: &str) -> String {
    let mut s = subject.to_string();
    for f in from {
        if !f.is_empty() {
            s = s.replace(f, to);
        }
    }
    s
}

/// PHP `(int)` of a value.
pub fn int(v: &Value) -> i64 {
    value_intval(v)
}

/// PHP `(string)` of a value.
pub fn string(v: &Value) -> String {
    to_php_string(v)
}

/// PHP `empty()`.
pub fn empty(v: Option<&Value>) -> bool {
    match v {
        None => true,
        Some(v) => !rf_core::php::truthy(v),
    }
}

/// PHP numeric value of a (possibly numeric-string) value as f64.
pub fn floatval(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        Value::Bool(b) => *b as i64 as f64,
        _ => 0.0,
    }
}

/// A PHP number: an int when the float is integral and in range (PHP int/float division
/// results), else a float.
pub fn num_value(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        Value::from(f as i64)
    } else {
        serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::from(0))
    }
}

/// PHP `$a / $b` on two numbers: an int when exact, else a float.
pub fn div(a: f64, b: f64) -> Value {
    let r = a / b;
    if a.fract() == 0.0 && b.fract() == 0.0 && (a as i64) % (b as i64).max(1) == 0 && b != 0.0 {
        Value::from((a as i64) / (b as i64))
    } else {
        serde_json::Number::from_f64(r).map(Value::Number).unwrap_or(Value::from(0))
    }
}

/// PHP `is_numeric()` for values.
pub fn is_numeric(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => rf_core::php::is_numeric(s),
        _ => false,
    }
}

/// PHP `strtolower()` (ASCII only, like PHP 8).
pub fn strtolower(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// PHP `trim()` default character set.
pub fn trim(s: &str) -> &str {
    rf_formatting::phpfn::trim(s)
}

/// PHP `utf8_encode()` (ISO-8859-1 → UTF-8) of raw bytes.
pub fn utf8_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Bytes → String: valid UTF-8 is kept; otherwise each byte is mapped as ISO-8859-1
/// (the PHP code paths `utf8_encode()` such strings).
pub fn bytes_to_string(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => utf8_encode(bytes),
    }
}

/// `wp_validate_boolean( $value )`.
pub fn wp_validate_boolean(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) if s.eq_ignore_ascii_case("false") => false,
        other => rf_core::php::truthy(other),
    }
}

/// PHP `uniqid( $prefix )`: prefix + 13 hex digits from the current time.
pub fn uniqid(prefix: &str) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{prefix}{:08x}{:05x}", now.as_secs(), now.subsec_micros())
}


/// PHP `sprintf()` for the `%s`, `%d`, `%n$s`, `%n$d` and `%%` conversions used by
/// translated media strings.
pub fn sprintf(format: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(format.len() + 16);
    let b = format.as_bytes();
    let mut i = 0;
    let mut next = 0usize;
    while i < b.len() {
        if b[i] != b'%' {
            let ch = format[i..].chars().next().unwrap_or('%');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if i + 1 < b.len() && b[i + 1] == b'%' {
            out.push('%');
            i += 2;
            continue;
        }
        let mut j = i + 1;
        let mut pos: Option<usize> = None;
        let start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j < b.len() && b[j] == b'$' && j > start {
            pos = format[start..j].parse::<usize>().ok().map(|n| n.saturating_sub(1));
            j += 1;
        } else {
            j = start;
        }
        if j >= b.len() {
            out.push_str(&format[i..]);
            break;
        }
        let conv = b[j];
        let idx = pos.unwrap_or_else(|| {
            let n = next;
            next += 1;
            n
        });
        let arg = args.get(idx).copied().unwrap_or("");
        match conv {
            b's' => out.push_str(arg),
            b'd' => out.push_str(&rf_core::php::intval(arg).to_string()),
            _ => {
                out.push_str(&format[i..=j]);
            }
        }
        i = j + 1;
    }
    out
}

/// PHP `htmlspecialchars_decode( $s )` (default `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`).
pub fn htmlspecialchars_decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?i)&(?:amp|quot|lt|gt|#0*(?:34|39|60|62|38)|#x0*(?:22|27|3c|3e|26));").unwrap()
    });
    RE.replace_all(s, |c: &regex::Captures| {
        let e = c[0].to_ascii_lowercase();
        let named = matches!(e.as_str(), "&amp;" | "&quot;" | "&lt;" | "&gt;");
        if named && &c[0] != e.as_str() {
            return c[0].to_string();
        }
        let ch = match e.trim_start_matches('&').trim_end_matches(';') {
            "amp" => '&',
            "quot" => '"',
            "lt" => '<',
            "gt" => '>',
            n if n.starts_with("#x") => char::from_u32(u32::from_str_radix(&n[2..], 16).unwrap_or(0)).unwrap_or('?'),
            n => char::from_u32(n[1..].parse().unwrap_or(0)).unwrap_or('?'),
        };
        ch.to_string()
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pathinfo() {
        assert_eq!(pathinfo_extension("/a/b.c/file.JPG"), "JPG");
        assert_eq!(pathinfo_extension("noext"), "");
        assert_eq!(pathinfo_extension(".htaccess"), "htaccess");
        assert_eq!(pathinfo_filename(".htaccess"), "");
        assert_eq!(pathinfo_filename("a.tar.gz"), "a.tar");
        assert_eq!(pathinfo_dirname("file.jpg"), ".");
        assert_eq!(pathinfo_dirname("/x/y/file.jpg"), "/x/y");
        assert_eq!(div(50.0, 1.0), Value::from(50));
        assert_eq!(div(28.0, 10.0), serde_json::json!(2.8));
        assert_eq!(sprintf("%1$s by %2$s. %d%%", &["a", "b"]), "a by b. 0%");
        assert_eq!(sprintf("%s-%d", &["x", "12abc"]), "x-12");
    }
}
