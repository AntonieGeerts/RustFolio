//! Small PHP-semantics helpers shared by the widget and nav-menu ports.

use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value};

/// PHP `(string) $v`.
pub fn s(v: &Value) -> String {
    to_php_string(v)
}

/// `$arr[$key] ?? null` on a PHP array / object value.
pub fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    match v {
        Value::Object(m) => m.get(key).unwrap_or(&NULL),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)).unwrap_or(&NULL),
        _ => &NULL,
    }
}

/// `$arr[$key]` as a PHP string (`''` when unset).
pub fn get_s(v: &Value, key: &str) -> String {
    s(get(v, key))
}

/// `isset( $arr[$key] )` (set and not null).
pub fn isset(v: &Value, key: &str) -> bool {
    !get(v, key).is_null()
}

/// `! empty( $arr[$key] )`.
pub fn not_empty(v: &Value, key: &str) -> bool {
    truthy(get(v, key))
}

/// `(int) $arr[$key]`.
pub fn get_i(v: &Value, key: &str) -> i64 {
    value_intval(get(v, key))
}

/// `(array) $v` as an ordered map (lists get their integer keys as strings).
pub fn to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        Value::Null => Map::new(),
        Value::Bool(false) => Map::new(),
        other => {
            let mut m = Map::new();
            m.insert("0".into(), other.clone());
            m
        }
    }
}

/// Key/value pairs of a PHP array value (`foreach ( (array) $v as $k => $x )`).
pub fn pairs(v: &Value) -> Vec<(String, Value)> {
    to_map(v).into_iter().collect()
}

/// The values of a PHP array (`array_values( (array) $v )`).
pub fn values(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        Value::Null | Value::Bool(false) => vec![],
        other => vec![other.clone()],
    }
}

/// Build a PHP array from key/value pairs: a JSON list when the keys are `0..n-1` in
/// order (a PHP "list"), otherwise an ordered map (keeps gaps like `array_intersect()`).
pub fn from_pairs(p: Vec<(String, Value)>) -> Value {
    if p.iter().enumerate().all(|(i, (k, _))| *k == i.to_string()) {
        Value::Array(p.into_iter().map(|(_, v)| v).collect())
    } else {
        Value::Object(p.into_iter().collect())
    }
}

/// A map as a PHP array value (see [`from_pairs`]).
pub fn map_to_php(m: Map<String, Value>) -> Value {
    from_pairs(m.into_iter().collect())
}

/// PHP's loose `==` between two scalars as used by `checked()` / `selected()`
/// (`(string) $a === (string) $b`).
fn helper(a: &Value, b: &Value, ty: &str) -> String {
    if s(a) == s(b) { format!(" {ty}='{ty}'") } else { String::new() }
}

/// `checked( $checked, $current = true, false )`.
pub fn checked(checked: &Value, current: &Value) -> String {
    helper(checked, current, "checked")
}

/// `checked( $checked )` (current = true).
pub fn checked1(v: &Value) -> String {
    checked(v, &Value::Bool(true))
}

/// `selected( $selected, $current, false )`.
pub fn selected(sel: &Value, current: &Value) -> String {
    helper(sel, current, "selected")
}

/// `__( $text )` in the default text domain.
pub fn __(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}

/// `_x( $text, $context )` in the default text domain.
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::_x(ctx, text, context, "default")
}

/// `esc_attr()`.
pub fn esc_attr(ctx: &Ctx, v: &str) -> String {
    rf_formatting::escape::esc_attr(ctx, v)
}

/// `esc_html()`.
pub fn esc_html(ctx: &Ctx, v: &str) -> String {
    rf_formatting::escape::esc_html(ctx, v)
}

/// `esc_url()`.
pub fn esc_url(ctx: &Ctx, v: &str) -> String {
    rf_formatting::escape::esc_url(ctx, v)
}

/// `esc_textarea()`.
pub fn esc_textarea(ctx: &Ctx, v: &str) -> String {
    rf_formatting::escape::esc_textarea(ctx, v)
}

/// `sanitize_text_field()`.
pub fn sanitize_text_field(ctx: &Ctx, v: &str) -> String {
    rf_formatting::sanitize::sanitize_text_field(ctx, v)
}

/// PHP `sprintf()` with `%s`, `%d` and positional arguments.
pub fn sprintf(format: &str, args: &[&str]) -> String {
    rf_core::util::sprintf(format, args)
}

/// PHP `strip_tags()`.
pub fn strip_tags(v: &str) -> String {
    rf_formatting::phpfn::strip_tags(v)
}

/// PHP `trim()` with the default character list.
pub fn trim(v: &str) -> &str {
    v.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// PHP `stristr( $haystack, 'http' ) !== $haystack` loop helper: drop leading characters
/// until the string starts with `http` (case-insensitively) — used by the RSS widget.
pub fn strip_to_http(mut v: String) -> String {
    loop {
        if v.is_empty() {
            return v;
        }
        let lower = v.to_ascii_lowercase();
        match lower.find("http") {
            Some(0) => return v,
            _ => {
                // substr( $v, 1 ): drop one byte (keep UTF-8 valid by dropping a char).
                let mut it = v.chars();
                it.next();
                v = it.as_str().to_string();
            }
        }
    }
}

/// PHP `implode( $sep, $values )` of string values.
pub fn implode(sep: &str, v: &[String]) -> String {
    v.join(sep)
}

/// `apply_filters( $tag, $value, ...$args )` returning a PHP string.
pub fn filter_s(ctx: &Ctx, tag: &str, value: impl Into<String>, args: &[Value]) -> String {
    s(&rf_core::hooks::apply_filters(ctx, tag, Value::String(value.into()), args))
}

/// `current_theme_supports( 'html5', 'navigation-widgets' ) ? 'html5' : 'xhtml'` through
/// the `navigation_widgets_format` filter.
pub fn navigation_widgets_format(ctx: &Ctx) -> String {
    let format = if rf_theme::current_theme_supports(ctx, "html5", &[Value::String("navigation-widgets".into())]) { "html5" } else { "xhtml" };
    filter_s(ctx, "navigation_widgets_format", format, &[])
}

/// `current_user_can( $cap )`.
pub fn current_user_can(ctx: &Ctx, cap: &str) -> bool {
    rf_models::capabilities::current_user_can(ctx, cap, &[])
}

/// `wp_json_encode( $v, JSON_HEX_TAG | JSON_UNESCAPED_SLASHES )`.
pub fn json_hex_tag_unescaped_slashes(v: &Value) -> String {
    let flags = rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    rf_core::util::php_json_encode(v, flags)
}

/// `wp_parse_args( (array) $args, $defaults )` returning a map.
pub fn parse_args(args: &Value, defaults: &Value) -> Map<String, Value> {
    let args = match args {
        Value::Array(_) => Value::Object(to_map(args)),
        other => other.clone(),
    };
    match rf_core::util::wp_parse_args(&args, defaults) {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// Fill a PHP template segment: each `@@` is replaced by the next value (the inline HTML
/// was copied verbatim from the PHP file, with the newline PHP eats after `?>` removed).
pub fn t(tpl: &str, vals: &[&str]) -> String {
    let mut out = String::with_capacity(tpl.len() + vals.iter().map(|v| v.len()).sum::<usize>());
    let mut it = vals.iter();
    let mut rest = tpl;
    while let Some(i) = rest.find("@@") {
        out.push_str(&rest[..i]);
        out.push_str(it.next().copied().unwrap_or(""));
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// `rawurlencode()`.
pub fn rawurlencode(v: &str) -> String {
    rf_core::util::rawurlencode(v)
}

/// `apply_filters( 'widget_title', $title, $instance, $id_base )`.
pub fn widget_title(ctx: &Ctx, title: &str, instance: &Value, id_base: &str) -> String {
    filter_s(ctx, "widget_title", title, &[instance.clone(), Value::String(id_base.to_string())])
}

/// `$args[$key]` of the display arguments.
pub fn arg(args: &Map<String, Value>, key: &str) -> String {
    args.get(key).map(s).unwrap_or_default()
}

/// PHP 8 loose `<=>` of two scalar values (numeric strings compare numerically).
pub fn php_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    let num = |v: &Value| -> Option<f64> {
        match v {
            Value::Number(n) => n.as_f64(),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Null => Some(0.0),
            Value::String(x) => x.trim().parse::<f64>().ok(),
            _ => None,
        }
    };
    match (num(a), num(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        _ => s(a).cmp(&s(b)),
    }
}

/// `wp_list_sort( $list, $orderby, 'ASC' )` on a list of arrays/objects (PHP 8 sorts are stable).
pub fn wp_list_sort_asc(list: &mut [Value], key: &str) {
    list.sort_by(|a, b| php_cmp(get(a, key), get(b, key)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::json;

    #[test]
    fn list_sort_is_numeric_and_stable() {
        let mut v = vec![json!({"o": "10", "n": 1}), json!({"o": 2, "n": 2}), json!({"o": "2", "n": 3})];
        wp_list_sort_asc(&mut v, "o");
        let order: Vec<i64> = v.iter().map(|x| get_i(x, "n")).collect();
        assert_eq!(order, [2, 3, 1]);
    }
}
