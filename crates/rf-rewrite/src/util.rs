//! Small PHP helpers shared by the modules of this crate.

use indexmap::IndexMap;
use rf_core::php::to_php_string;
use rf_core::{Map, Value};

/// PHP `stripslashes()`.
pub fn stripslashes(s: &str) -> String {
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

/// Ordered string map used for rewrite rule arrays (`regex => query`).
pub type Rules = IndexMap<String, String>;

/// PHP `str_replace( $search_array, $replace_array, $subject )`: every pair is applied in
/// order to the result of the previous replacement; empty search strings are skipped.
pub fn str_replace_arr(subject: &str, search: &[String], replace: &[String]) -> String {
    let mut s = subject.to_string();
    for (i, needle) in search.iter().enumerate() {
        if needle.is_empty() {
            continue;
        }
        let rep = replace.get(i).map(String::as_str).unwrap_or("");
        if s.contains(needle.as_str()) {
            s = s.replace(needle.as_str(), rep);
        }
    }
    s
}

/// PHP `array_merge( $a, $b )` for string-keyed arrays.
pub fn merge(a: &Rules, b: &Rules) -> Rules {
    let mut out = a.clone();
    for (k, v) in b {
        out.insert(k.clone(), v.clone());
    }
    out
}

/// A one-entry rules array.
pub fn one(k: impl Into<String>, v: impl Into<String>) -> Rules {
    let mut m = Rules::new();
    m.insert(k.into(), v.into());
    m
}

/// Rules as a PHP-like array value (for filters).
pub fn rules_to_value(r: &Rules) -> Value {
    Value::Object(r.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect())
}

/// A filtered array value back into rules (non-array → empty, like a broken filter).
pub fn rules_from_value(v: &Value) -> Rules {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), to_php_string(v))).collect(),
        _ => Rules::new(),
    }
}

/// PHP `empty()` on a value.
pub fn empty(v: &Value) -> bool {
    !rf_core::php::truthy(v)
}

/// `trim( $s, $chars )` for ASCII char sets.
pub fn trim_chars<'a>(s: &'a str, chars: &str) -> &'a str {
    s.trim_matches(|c: char| chars.contains(c))
}

/// PHP `parse_str()` (PHP-accurate implementation from rf-formatting).
pub fn parse_str(qs: &str) -> Map<String, Value> {
    match rf_formatting::phpfn::parse_str(qs) {
        Value::Object(m) => m,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Map::new(),
    }
}

/// `addslashes()`.
pub fn addslashes(s: &str) -> String {
    rf_formatting::phpfn::addslashes(s)
}

/// PHP `is_scalar()` on a value (null is not scalar).
pub fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

/// `(string) $v` for scalars.
pub fn s(v: &Value) -> String {
    to_php_string(v)
}

/// PHP `(int) $v`.
pub fn intval(v: &Value) -> i64 {
    rf_core::php::value_intval(v)
}

/// `zeroise( $number, $threshold )`.
pub fn zeroise(n: &str, threshold: usize) -> String {
    rf_formatting::text::zeroise(n, threshold)
}

/// PHP `parse_url()` components, `None` when parsing fails.
pub fn parse_url(url: &str) -> Option<rf_formatting::url::ParsedUrl> {
    rf_formatting::url::parse_url(url)
}

/// `$wpdb->prepare( '%s' )` quoting (`esc_sql` + quotes).
pub fn sql_str(s: &str) -> String {
    format!("'{}'", rf_models::posts::query::esc_sql(s))
}

/// PHP `preg_replace( '/&([^#])(?![a-z]{1,8};)/i', '&#038;$1', $label )`.
pub fn amp_encode_label(label: &str) -> String {
    crate::preg::preg_replace(r"(?i)&([^#])(?![a-z]{1,8};)", "&#038;$1", label)
}

/// PHP `sprintf( '%d', $v )` on a value (`(int)` cast).
pub fn d(v: &Value) -> String {
    intval(v).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn str_replace_sequential() {
        let s = str_replace_arr("%a%/%b%", &["%a%".into(), "".into(), "%b%".into()], &["x".into(), "y".into(), "%a%".into()]);
        assert_eq!(s, "x/%a%");
    }

    #[test]
    fn amp_label() {
        assert_eq!(amp_encode_label("Next Page &raquo;"), "Next Page &raquo;");
        assert_eq!(amp_encode_label("A & B"), "A &#038; B");
        assert_eq!(amp_encode_label("A&#038;B"), "A&#038;B");
    }
}
