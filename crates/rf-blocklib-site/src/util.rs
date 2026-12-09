//! Small PHP-semantics helpers shared by the block renderers of this crate.

use rf_blocks::php_json::{dig, php_empty};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value};

/// `__( $text )` in the `default` text domain.
pub fn t(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}

/// `_x( $text, $context )` in the `default` text domain.
pub fn tx(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::_x(ctx, text, context, "default")
}

/// `isset( $map[ $key ] )`.
pub fn isset(m: &Map<String, Value>, key: &str) -> bool {
    m.get(key).is_some_and(|v| !v.is_null())
}

/// `isset( $map[a][b]... )`.
pub fn isset_path(m: &Map<String, Value>, path: &[&str]) -> bool {
    let Some((first, rest)) = path.split_first() else { return false };
    match m.get(*first) {
        Some(v) if !v.is_null() => rest.is_empty() || dig(v, rest).is_some_and(|x| !x.is_null()),
        _ => false,
    }
}

/// `$map[a][b]...` (`None` when unset or null).
pub fn get_path<'a>(m: &'a Map<String, Value>, path: &[&str]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let v = m.get(*first)?;
    let v = if rest.is_empty() { v } else { dig(v, rest)? };
    (!v.is_null()).then_some(v)
}

/// `empty( $map[ $key ] )`.
pub fn empty(m: &Map<String, Value>, key: &str) -> bool {
    m.get(key).is_none_or(php_empty)
}

/// `empty( $map[a][b]... )`.
pub fn empty_path(m: &Map<String, Value>, path: &[&str]) -> bool {
    get_path(m, path).is_none_or(php_empty)
}

/// `(string) $map[ $key ]` (empty string when unset).
pub fn s(m: &Map<String, Value>, key: &str) -> String {
    m.get(key).map(to_php_string).unwrap_or_default()
}

/// `(string) $map[a][b]...` (empty string when unset).
pub fn s_path(m: &Map<String, Value>, path: &[&str]) -> String {
    get_path(m, path).map(to_php_string).unwrap_or_default()
}

/// PHP truthiness of `$map[ $key ]` (false when unset).
pub fn truthy(m: &Map<String, Value>, key: &str) -> bool {
    m.get(key).is_some_and(rf_core::php::truthy)
}

/// `true === $map[ $key ]`.
pub fn is_true(m: &Map<String, Value>, key: &str) -> bool {
    m.get(key) == Some(&Value::Bool(true))
}

/// `(int) $value`.
pub fn intval(v: &Value) -> i64 {
    rf_core::php::value_intval(v)
}

/// `get_post( $post )` for a block attribute / context value, with PHP's semantics: an
/// `empty()` value returns the global `$post`; anything else goes through
/// `WP_Post::get_instance( (int) $post )` (so `-4` or `"abc"` find nothing, `"4"` and `4.0`
/// find post 4).
pub fn get_post_php(ctx: &Ctx, v: &Value) -> Option<rf_models::Post> {
    if php_empty(v) {
        return rf_query::global_post(ctx);
    }
    let id = intval(v);
    if id <= 0 {
        return None;
    }
    rf_models::posts::get_post(ctx, id as u64).ok().flatten()
}

/// The block attributes as a map (`array()` for anything that is not an array).
pub fn as_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        _ => Map::new(),
    }
}

/// `get_block_wrapper_attributes( array( ... ) )` with string extra attributes.
pub fn wrapper(ctx: &Ctx, extra: &[(&str, &str)]) -> String {
    let mut m = Map::new();
    for (k, v) in extra {
        m.insert((*k).to_string(), Value::String((*v).to_string()));
    }
    rf_blocks::get_block_wrapper_attributes(ctx, &m)
}

/// `esc_attr()`.
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_attr(ctx, s)
}

/// `esc_html()`.
pub fn esc_html(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_html(ctx, s)
}

/// `esc_url()`.
pub fn esc_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_url(ctx, s)
}

/// `wp_kses_post()`.
pub fn kses_post(ctx: &Ctx, s: &str) -> String {
    rf_formatting::wp_kses_post(ctx, s)
}

/// `wp_strip_all_tags()`.
pub fn strip_all_tags(s: &str) -> String {
    rf_formatting::text::wp_strip_all_tags(s, false)
}

/// PHP `trim()` (default character list).
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// `WP_DEBUG && WP_DEBUG_DISPLAY`.
pub fn is_debug_display(ctx: &Ctx) -> bool {
    ctx.constant_bool("WP_DEBUG", false) && ctx.constant_bool("WP_DEBUG_DISPLAY", true)
}

/// `parse_url( $url, PHP_URL_SCHEME )` is non-empty.
pub fn url_has_scheme(url: &str) -> bool {
    rf_formatting::url::parse_url(url).and_then(|p| p.scheme).is_some_and(|s| !s.is_empty() && s != "0")
}

/// `parse_url( $url, PHP_URL_QUERY )`.
pub fn url_query(url: &str) -> Option<String> {
    rf_formatting::url::parse_url(url).and_then(|p| p.query)
}
