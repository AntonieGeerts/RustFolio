//! PHP-array semantics on top of [`Value`].
//!
//! WordPress' theme.json code is written against PHP arrays, which are ordered maps whose
//! keys are integers or strings, and which make no distinction between "lists" and "maps".
//! RustFolio represents them as [`Value`] (`Array` for lists, `Object` for everything
//! else). The helpers here give both representations the same behaviour so the ported
//! code can stay close to the PHP source:
//!
//! * [`aget`] / [`aset`] / [`aunset`] — `$a[$k]` reads/writes on either representation,
//!   converting a list into a map when a non-sequential key is written.
//! * [`wp_array_get`] / [`wp_array_set`] — `_wp_array_get()` / `_wp_array_set()`.
//! * [`array_replace_recursive`] — PHP `array_replace_recursive()`.
//! * [`php_empty`] — PHP `empty()`; [`to_php_json`] — PHP `json_encode()` shaping.

use rf_core::Value;
use serde_json::Map;

/// Whether the value is a PHP array (list or map).
pub fn is_arr(v: &Value) -> bool {
    matches!(v, Value::Array(_) | Value::Object(_))
}

/// Whether a string is a canonical PHP integer key (`"0"`, `"12"`, `"-3"`, not `"01"`).
pub fn is_int_key(k: &str) -> bool {
    match k.parse::<i64>() {
        Ok(n) => n.to_string() == k,
        Err(_) => false,
    }
}

/// PHP `empty()`.
pub fn php_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !*b,
        Value::Number(n) => n.as_f64().map(|f| f == 0.0).unwrap_or(false),
        Value::String(s) => s.is_empty() || s == "0",
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// `empty()` for an optional lookup result (missing = empty).
pub fn opt_empty(v: Option<&Value>) -> bool {
    v.is_none_or(php_empty)
}

/// PHP `isset()` on an optional lookup result (missing or null = not set).
pub fn isset(v: Option<&Value>) -> bool {
    v.is_some_and(|v| !v.is_null())
}

/// `$a[$key]` (None when missing or when `$a` is not an array).
pub fn aget<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key),
        Value::Array(a) => {
            if is_int_key(key) {
                key.parse::<usize>().ok().and_then(|i| a.get(i))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Mutable `$a[$key]`.
pub fn aget_mut<'a>(v: &'a mut Value, key: &str) -> Option<&'a mut Value> {
    match v {
        Value::Object(m) => m.get_mut(key),
        Value::Array(a) => {
            if is_int_key(key) {
                key.parse::<usize>().ok().and_then(move |i| a.get_mut(i))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Nested lookup `$a[k1][k2]...` (None if any step is missing / not an array).
pub fn path_get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for k in path {
        cur = aget(cur, k)?;
    }
    Some(cur)
}

/// `isset( $a[k1][k2]... )`.
pub fn path_isset(v: &Value, path: &[&str]) -> bool {
    isset(path_get(v, path))
}

/// Convert a list into an equivalent map (keys "0".."n-1").
fn list_to_map(a: Vec<Value>) -> Map<String, Value> {
    let mut m = Map::new();
    for (i, x) in a.into_iter().enumerate() {
        m.insert(i.to_string(), x);
    }
    m
}

/// `$a[$key] = $value` (turns non-arrays into an empty array first, like PHP auto-vivification).
pub fn aset(v: &mut Value, key: &str, value: Value) {
    if !is_arr(v) {
        *v = Value::Array(vec![]);
    }
    match v {
        Value::Array(a) => {
            if is_int_key(key)
                && let Ok(i) = key.parse::<usize>()
            {
                if i < a.len() {
                    a[i] = value;
                    return;
                }
                if i == a.len() {
                    a.push(value);
                    return;
                }
            }
            let mut m = list_to_map(std::mem::take(a));
            m.insert(key.to_string(), value);
            *v = Value::Object(m);
        }
        Value::Object(m) => {
            m.insert(key.to_string(), value);
        }
        _ => unreachable!(),
    }
}

/// `$a[] = $value`.
pub fn apush(v: &mut Value, value: Value) {
    if !is_arr(v) {
        *v = Value::Array(vec![]);
    }
    match v {
        Value::Array(a) => a.push(value),
        Value::Object(m) => {
            let next = m
                .keys()
                .filter_map(|k| k.parse::<i64>().ok().filter(|n| n.to_string() == *k))
                .max()
                .map(|n| n + 1)
                .unwrap_or(0)
                .max(0);
            m.insert(next.to_string(), value);
        }
        _ => unreachable!(),
    }
}

/// `unset( $a[$key] )`. Removing anything but the last element of a list turns it into a map
/// (keys are preserved, exactly like PHP).
pub fn aunset(v: &mut Value, key: &str) {
    match v {
        Value::Object(m) => {
            m.shift_remove(key);
        }
        Value::Array(a) => {
            if !is_int_key(key) {
                return;
            }
            let Ok(i) = key.parse::<usize>() else { return };
            if i >= a.len() {
                return;
            }
            if i + 1 == a.len() {
                a.pop();
                return;
            }
            let mut m = list_to_map(std::mem::take(a));
            m.shift_remove(key);
            *v = Value::Object(m);
        }
        _ => {}
    }
}

/// `unset( $a[k1][k2]...[kn] )` (no-op if the parent path does not exist).
pub fn path_unset(v: &mut Value, path: &[&str]) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut cur = v;
    for k in parents {
        match aget_mut(cur, k) {
            Some(n) => cur = n,
            None => return,
        }
    }
    aunset(cur, last);
}

/// Keys of a PHP array, in order.
pub fn keys(v: &Value) -> Vec<String> {
    match v {
        Value::Object(m) => m.keys().cloned().collect(),
        Value::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
        _ => vec![],
    }
}

/// `foreach ( $a as $k => $v )`.
pub fn entries(v: &Value) -> Vec<(String, &Value)> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => vec![],
    }
}

/// `foreach ( $a as $v )` (values only).
pub fn values(v: &Value) -> Vec<&Value> {
    match v {
        Value::Object(m) => m.values().collect(),
        Value::Array(a) => a.iter().collect(),
        _ => vec![],
    }
}

/// `count()` of an array (0 for non-arrays).
pub fn count(v: &Value) -> usize {
    match v {
        Value::Object(m) => m.len(),
        Value::Array(a) => a.len(),
        _ => 0,
    }
}

/// `_wp_array_get()` returning a reference: `None` when the path does not exist. Like PHP,
/// a key holding `null` counts as existing.
pub fn wp_array_get_ref<'a, S: AsRef<str>>(v: &'a Value, path: &[S]) -> Option<&'a Value> {
    if path.is_empty() {
        return None;
    }
    let mut cur = v;
    for k in path {
        if !is_arr(cur) {
            return None;
        }
        cur = aget(cur, k.as_ref())?;
    }
    Some(cur)
}

/// `_wp_array_get( $input_array, $path, $default_value )`.
pub fn wp_array_get<S: AsRef<str>>(v: &Value, path: &[S], default: Value) -> Value {
    wp_array_get_ref(v, path).cloned().unwrap_or(default)
}

/// `_wp_array_set( $input_array, $path, $value )`.
pub fn wp_array_set<S: AsRef<str>>(v: &mut Value, path: &[S], value: Value) {
    if !is_arr(v) || path.is_empty() {
        return;
    }
    let mut cur = v;
    for k in &path[..path.len() - 1] {
        let k = k.as_ref();
        let ok = aget(cur, k).is_some_and(is_arr);
        if !ok {
            aset(cur, k, Value::Array(vec![]));
        }
        cur = aget_mut(cur, k).expect("just set");
    }
    aset(cur, path[path.len() - 1].as_ref(), value);
}

/// PHP `array_replace_recursive( $base, $replacements )`.
pub fn array_replace_recursive(base: &Value, replacements: &Value) -> Value {
    let mut out = base.clone();
    replace_recursive_into(&mut out, replacements);
    out
}

fn replace_recursive_into(base: &mut Value, repl: &Value) {
    if !is_arr(base) {
        *base = Value::Array(vec![]);
    }
    for (k, rv) in entries(repl) {
        let both_arrays = is_arr(rv) && aget(base, &k).is_some_and(is_arr);
        if both_arrays {
            let slot = aget_mut(base, &k).expect("exists");
            replace_recursive_into(slot, rv);
        } else {
            aset(base, &k, rv.clone());
        }
    }
}

/// PHP `array_replace( $base, $replacements )` (shallow).
pub fn array_replace(base: &Value, replacements: &Value) -> Value {
    let mut out = if is_arr(base) {
        base.clone()
    } else {
        Value::Array(vec![])
    };
    for (k, rv) in entries(replacements) {
        aset(&mut out, &k, rv.clone());
    }
    out
}

/// PHP `array_merge()` for two arrays: integer keys are renumbered, string keys overwrite.
pub fn array_merge(a: &Value, b: &Value) -> Value {
    let mut out = Value::Array(vec![]);
    for src in [a, b] {
        for (k, v) in entries(src) {
            if is_int_key(&k) {
                apush(&mut out, v.clone());
            } else {
                aset(&mut out, &k, v.clone());
            }
        }
    }
    out
}

/// `wp_is_numeric_array()`: every key is an integer.
pub fn wp_is_numeric_array(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(m) => m.keys().all(|k| is_int_key(k)),
        _ => false,
    }
}

/// `wp_recursive_ksort()`: sorts maps by key (PHP 8 `ksort` ordering) recursively.
pub fn wp_recursive_ksort(v: &mut Value) {
    match v {
        Value::Array(a) => {
            for x in a.iter_mut() {
                wp_recursive_ksort(x);
            }
        }
        Value::Object(m) => {
            for (_, x) in m.iter_mut() {
                wp_recursive_ksort(x);
            }
            let mut items: Vec<(String, Value)> = std::mem::take(m).into_iter().collect();
            items.sort_by(|(a, _), (b, _)| php_key_cmp(a, b));
            for (k, x) in items {
                m.insert(k, x);
            }
        }
        _ => {}
    }
}

/// PHP 8 `ksort()` default comparison of two array keys.
pub fn php_key_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let ai = is_int_key(a).then(|| a.parse::<i64>().unwrap_or(0));
    let bi = is_int_key(b).then(|| b.parse::<i64>().unwrap_or(0));
    match (ai, bi) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(x), None) => php_compare_int_string(x, b),
        (None, Some(y)) => php_compare_int_string(y, a).reverse(),
        (None, None) => a.cmp(b),
    }
}

/// PHP 8 comparison of an int with a non-numeric-int string key.
fn php_compare_int_string(i: i64, s: &str) -> std::cmp::Ordering {
    if rf_core::php::is_numeric(s) {
        let f = rf_core::php::floatval(s);
        (i as f64)
            .partial_cmp(&f)
            .unwrap_or(std::cmp::Ordering::Equal)
    } else {
        i.to_string().as_str().cmp(s)
    }
}

/// PHP `is_numeric()` on a value.
pub fn is_numeric(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => rf_core::php::is_numeric(s),
        _ => false,
    }
}

/// PHP `(string)` cast (floats use PHP's shortest round-trip representation).
pub fn to_str(v: &Value) -> String {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                php_float_to_string(n.as_f64().unwrap_or(0.0))
            }
        }
        other => rf_core::php::to_php_string(other),
    }
}

/// PHP 8 `(string)` of a float: `precision` ini (14 significant digits), `1.0E+20` style
/// exponents. (`rf_core::php::float_to_string` implements `serialize_precision = -1`, which
/// is what `var_export()`/`json_encode()` use, not string casts.)
pub fn php_float_to_string(f: f64) -> String {
    if f.is_nan() {
        return "NAN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF".into() } else { "-INF".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let e = format!("{:.13e}", f);
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let sign = if neg { "-" } else { "" };
    if !(-4..14).contains(&exp) {
        let rest = if digits.len() > 1 { &digits[1..] } else { "0" };
        let es = if exp < 0 {
            format!("-{}", -exp)
        } else {
            format!("+{exp}")
        };
        return format!("{sign}{}.{rest}E{es}", &digits[..1]);
    }
    if exp < 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize));
    }
    let int_len = exp as usize + 1;
    if digits.len() <= int_len {
        format!("{sign}{digits}{}", "0".repeat(int_len - digits.len()))
    } else {
        format!("{sign}{}.{}", &digits[..int_len], &digits[int_len..])
    }
}

/// PHP `(float)` cast.
pub fn to_f64(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        Value::Bool(b) if *b => 1.0,
        _ => 0.0,
    }
}

/// PHP `round( $value, $precision )` (PHP 5.3–8.3 algorithm with pre-rounding, half up).
pub fn php_round(value: f64, places: i32) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    fn intpow10(power: i32) -> f64 {
        if !(0..=22).contains(&power) {
            return 10f64.powi(power);
        }
        [
            1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
            1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
        ][power as usize]
    }
    fn get_basic(value: f64, places: i32) -> f64 {
        let f1 = intpow10(places.abs());
        if places >= 0 { value * f1 } else { value / f1 }
    }
    let precision_places = 14 - value.abs().log10().floor() as i32;
    let f1 = intpow10(places.abs());
    let mut tmp_value;
    if precision_places > places && precision_places - 15 < places {
        let mut use_precision = precision_places.max(-(4 * 15));
        tmp_value = round_helper(get_basic(value, use_precision));
        use_precision = places - use_precision;
        use_precision = use_precision.max(-(4 * 15));
        tmp_value /= intpow10(use_precision.abs());
    } else {
        tmp_value = if places >= 0 { value * f1 } else { value / f1 };
        if tmp_value.abs() >= 1e15 {
            return value;
        }
    }
    tmp_value = round_helper(tmp_value);
    if places.abs() < 23 {
        if places > 0 {
            tmp_value / f1
        } else {
            tmp_value * f1
        }
    } else {
        let s = format!("{tmp_value:.15}e{}", -places);
        s.parse().unwrap_or(tmp_value)
    }
}

fn round_helper(v: f64) -> f64 {
    if v >= 0.0 {
        (v + 0.5).floor()
    } else {
        (v - 0.5).ceil()
    }
}

/// A PHP number value from an f64: integral values that came from integer arithmetic stay
/// floats in PHP; the string form is what matters for CSS output, see [`to_str`].
pub fn num(f: f64) -> Value {
    serde_json::Number::from_f64(f)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

/// Shape a value the way PHP's `json_encode()` would see the equivalent PHP array: maps whose
/// keys are exactly `0..n-1` (including empty maps) become lists.
pub fn to_php_json(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(to_php_json).collect()),
        Value::Object(m) => {
            let is_list = m.keys().enumerate().all(|(i, k)| *k == i.to_string());
            if is_list {
                Value::Array(m.values().map(to_php_json).collect())
            } else {
                let mut o = Map::new();
                for (k, x) in m {
                    o.insert(k.clone(), to_php_json(x));
                }
                Value::Object(o)
            }
        }
        other => other.clone(),
    }
}

/// Loose equality of two values used for PHP `in_array(..., true)` on strings/arrays.
pub fn str_eq(v: Option<&Value>, s: &str) -> bool {
    matches!(v, Some(Value::String(x)) if x == s)
}

/// `$v['key'] ?? null` as an owned string if it is a string.
pub fn get_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    aget(v, key).and_then(Value::as_str)
}

/// Build a PHP list value from strings.
pub fn str_list<S: AsRef<str>>(items: &[S]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|s| Value::String(s.as_ref().to_string()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn set_get_unset() {
        let mut v = json!([]);
        wp_array_set(&mut v, &["a", "b"], json!(1));
        assert_eq!(v, json!({"a":{"b":1}}));
        let mut l = json!([1, 2, 3]);
        aunset(&mut l, "1");
        assert_eq!(l, json!({"0":1,"2":3}));
        let mut l = json!([1, 2, 3]);
        aset(&mut l, "theme", json!(4));
        assert_eq!(l, json!({"0":1,"1":2,"2":3,"theme":4}));
        assert_eq!(
            wp_array_get(&json!({"a":null}), &["a"], json!("d")),
            json!(null)
        );
        assert_eq!(
            wp_array_get(&json!({"a":1}), &["b"], json!("d")),
            json!("d")
        );
    }

    #[test]
    fn replace_recursive() {
        let a = json!({"a":{"b":1,"c":[1,2,3]},"d":1});
        let b = json!({"a":{"c":[9]},"e":2});
        assert_eq!(
            array_replace_recursive(&a, &b),
            json!({"a":{"b":1,"c":[9,2,3]},"d":1,"e":2})
        );
    }

    #[test]
    fn float_strings() {
        assert_eq!(php_float_to_string(0.1 + 0.2), "0.3");
        assert_eq!(php_float_to_string(1.0 / 3.0), "0.33333333333333");
        assert_eq!(php_float_to_string(1e20), "1.0E+20");
        assert_eq!(php_float_to_string(17.0 / 255.0), "0.066666666666667");
        assert_eq!(php_float_to_string(1.5), "1.5");
        assert_eq!(php_float_to_string(-0.00001), "-1.0E-5");
        assert_eq!(php_float_to_string(0.0001), "0.0001");
        assert_eq!(php_float_to_string(123456.0), "123456");
        assert_eq!(php_float_to_string(0.984), "0.984");
    }

    #[test]
    fn round_like_php() {
        assert_eq!(php_round(1.955, 2), 1.96);
        assert_eq!(php_round(0.285, 2), 0.29);
        assert_eq!(php_round(-1.5, 0), -2.0);
        assert_eq!(php_round(2.5, 0), 3.0);
    }
}
