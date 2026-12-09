//! Small PHP-semantics helpers shared by the modules of this crate.

use rf_core::php::{is_numeric, to_php_string, truthy, value_intval};
use rf_core::{Map, Value};
use std::cmp::Ordering;

/// PHP `(string) $v`.
pub fn vs(v: &Value) -> String {
    to_php_string(v)
}

/// PHP `empty( $v )`.
pub fn empty(v: &Value) -> bool {
    !truthy(v)
}

/// `empty( $m[ $k ] )`.
pub fn empty_key(m: &Map<String, Value>, k: &str) -> bool {
    m.get(k).is_none_or(|v| !truthy(v))
}

/// `isset( $m[ $k ] )`.
pub fn isset(m: &Map<String, Value>, k: &str) -> bool {
    m.get(k).is_some_and(|v| !v.is_null())
}

/// `$m[ $k ] ?? null` as a cloned value.
pub fn get(m: &Map<String, Value>, k: &str) -> Value {
    m.get(k).cloned().unwrap_or(Value::Null)
}

/// `(string) ( $m[ $k ] ?? '' )`.
pub fn get_s(m: &Map<String, Value>, k: &str) -> String {
    m.get(k).map(vs).unwrap_or_default()
}

/// `(int) ( $m[ $k ] ?? 0 )`.
pub fn get_i(m: &Map<String, Value>, k: &str) -> i64 {
    m.get(k).map(value_intval).unwrap_or(0)
}

/// PHP `is_scalar()`.
pub fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

/// PHP `is_array()`.
pub fn is_array(v: &Value) -> bool {
    matches!(v, Value::Array(_) | Value::Object(_))
}

/// `(array) $v` → the values of the array (scalars become one-element arrays, null empty).
pub fn arr(v: &Value) -> Vec<Value> {
    match v {
        Value::Null => vec![],
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.values().cloned().collect(),
        other => vec![other.clone()],
    }
}

/// PHP array → ordered `(key, value)` entries.
pub fn entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => Vec::new(),
    }
}

/// PHP array → map (lists get `0..n` keys).
pub fn to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        _ => Map::new(),
    }
}

/// PHP 8 `==` style comparison used by `sort()` with `SORT_REGULAR`.
pub fn php_cmp(a: &Value, b: &Value) -> Ordering {
    let num = |v: &Value| -> Option<f64> {
        match v {
            Value::Number(n) => n.as_f64(),
            Value::Bool(b) => Some(*b as i64 as f64),
            Value::Null => Some(0.0),
            Value::String(s) if is_numeric(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        }
    };
    match (a, b) {
        (Value::String(x), Value::String(y)) => {
            if is_numeric(x) && is_numeric(y) {
                num(a).partial_cmp(&num(b)).unwrap_or(Ordering::Equal)
            } else {
                x.as_bytes().cmp(y.as_bytes())
            }
        }
        _ => match (num(a), num(b)) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
            _ => vs(a).as_bytes().cmp(vs(b).as_bytes()),
        },
    }
}

/// PHP `sort()` (re-indexes).
pub fn php_sort(v: &mut [Value]) {
    v.sort_by(php_cmp);
}

/// PHP `array_unique()` (keeps first occurrences, string comparison).
pub fn array_unique(v: Vec<Value>) -> Vec<Value> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for x in v {
        let k = vs(&x);
        if !seen.contains(&k) {
            seen.push(k);
            out.push(x);
        }
    }
    out
}

/// Keep only the characters accepted by `keep` (PHP `preg_replace( '|[^...]|', '', $s )`).
pub fn keep_chars(s: &str, keep: impl Fn(char) -> bool) -> String {
    s.chars().filter(|c| keep(*c)).collect()
}

/// PHP `sanitize_key()` without the filter.
pub fn sanitize_key_raw(key: &str) -> String {
    key.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
        .collect()
}

/// A minimal PHP `sprintf()` supporting `%s`, `%d`, `%n$s`, `%n$d` and `%%`.
pub fn sprintf(format: &str, args: &[&str]) -> String {
    let b = format.as_bytes();
    let mut out = String::with_capacity(format.len() + 16);
    let mut i = 0;
    let mut next = 0usize;
    let mut lit_start = 0;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&format[lit_start..i]);
        if i + 1 < b.len() && b[i + 1] == b'%' {
            out.push('%');
            i += 2;
            lit_start = i;
            continue;
        }
        // %[n$](s|d)
        let mut j = i + 1;
        let mut argnum: Option<usize> = None;
        let st = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j < b.len() && b[j] == b'$' && j > st {
            argnum = format[st..j]
                .parse::<usize>()
                .ok()
                .map(|n| n.saturating_sub(1));
            j += 1;
        } else {
            j = st;
        }
        if j < b.len() && (b[j] == b's' || b[j] == b'd') {
            let idx = match argnum {
                Some(n) => n,
                None => {
                    let n = next;
                    next += 1;
                    n
                }
            };
            let a = args.get(idx).copied().unwrap_or("");
            if b[j] == b'd' {
                out.push_str(&rf_core::php::intval(a).to_string());
            } else {
                out.push_str(a);
            }
            i = j + 1;
            lit_start = i;
        } else {
            out.push('%');
            i += 1;
            lit_start = i;
        }
    }
    out.push_str(&format[lit_start..]);
    out
}

/// `esc_sql()` / `$wpdb->_real_escape()` for a string literal.
pub fn esc_sql(s: &str) -> String {
    rf_models::posts::query::esc_sql(s)
}

/// `$wpdb->prepare( '%s', $s )` → `'escaped'`.
pub fn q(s: &str) -> String {
    format!("'{}'", esc_sql(s))
}

/// PHP `substr( $s, $start, $len )` on bytes (ASCII inputs).
pub fn substr(s: &str, start: usize, len: Option<usize>) -> String {
    let b = s.as_bytes();
    if start >= b.len() {
        return String::new();
    }
    let end = match len {
        Some(l) => (start + l).min(b.len()),
        None => b.len(),
    };
    String::from_utf8_lossy(&b[start..end]).into_owned()
}

/// `wp_parse_id_list()`.
pub fn wp_parse_id_list(v: &Value) -> Vec<u64> {
    let list: Vec<Value> = match v {
        Value::String(s) => s
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|x| !x.is_empty())
            .map(|x| Value::String(x.to_string()))
            .collect(),
        other => arr(other),
    };
    let mut out: Vec<u64> = Vec::new();
    for x in list {
        let n = rf_core::php::absint(&x);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// PHP `in_array( $needle, $haystack, true )` on strings.
pub fn in_str_list(needle: &str, list: &[String]) -> bool {
    list.iter().any(|s| s == needle)
}

/// `wp_validate_boolean()`.
pub fn wp_validate_boolean(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) if s.eq_ignore_ascii_case("false") => false,
        other => truthy(other),
    }
}

/// PHP `strnatcasecmp()` (natural order, case-insensitive).
pub fn strnatcasecmp(a: &str, b: &str) -> Ordering {
    let a = a.to_lowercase();
    let b = b.to_lowercase();
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    loop {
        // Skip leading whitespace.
        while i < ab.len() && ab[i].is_ascii_whitespace() {
            i += 1;
        }
        while j < bb.len() && bb[j].is_ascii_whitespace() {
            j += 1;
        }
        if i >= ab.len() || j >= bb.len() {
            return (ab.len() - i).cmp(&(bb.len() - j));
        }
        let (ca, cb) = (ab[i], bb[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let si = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = a[si..i].trim_start_matches('0');
            let nb = b[sj..j].trim_start_matches('0');
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if o != Ordering::Equal {
                return o;
            }
            continue;
        }
        if ca != cb {
            return ca.cmp(&cb);
        }
        i += 1;
        j += 1;
    }
}

/// `wp_list_pluck( $list, 'ID' )` style helper: comma-joined ints.
pub fn join_ids(ids: &[u64], sep: &str) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(sep)
}

/// PHP numeric value of `$v` (`(float) $v`).
pub fn to_f64(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => *b as i64 as f64,
        Value::String(s) => rf_core::php::floatval(s),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprintf_works() {
        assert_eq!(sprintf("%1$s %2$s", &["a", "b"]), "a b");
        assert_eq!(sprintf("Page %s", &["2"]), "Page 2");
        assert_eq!(sprintf("%s%%", &["5"]), "5%");
        assert_eq!(sprintf("#%d (no title)", &["7"]), "#7 (no title)");
    }

    #[test]
    fn natsort() {
        assert_eq!(strnatcasecmp("a2", "a10"), Ordering::Less);
        assert_eq!(strnatcasecmp("B", "a"), Ordering::Greater);
    }
}
