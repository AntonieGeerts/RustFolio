//! Small PHP-semantics helpers shared by the block renderers of this crate.

use rf_blocks::php_json::{dig, php_empty};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value, json};

/// `isset( $v[a][b]... )`: the path exists and is not `null`.
pub fn isset(v: &Value, path: &[&str]) -> bool {
    dig(v, path).is_some_and(|x| !x.is_null())
}

/// `$v[a][b] ?? null` (`None` for a missing / null value).
pub fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    dig(v, path).filter(|x| !x.is_null())
}

/// `! empty( $v[a][b] )`.
pub fn not_empty(v: &Value, path: &[&str]) -> bool {
    dig(v, path).is_some_and(|x| !php_empty(x))
}

/// `(string) ( $v[a][b] ?? '' )`.
pub fn get_str(v: &Value, path: &[&str]) -> String {
    get(v, path).map(to_php_string).unwrap_or_default()
}

/// The common `has-text-align-*` / `has-link-color` class list most comment blocks build.
pub fn align_and_link_classes(attributes: &Value) -> Vec<String> {
    let mut classes = Vec::new();
    if isset(attributes, &["textAlign"]) {
        classes.push(format!(
            "has-text-align-{}",
            get_str(attributes, &["textAlign"])
        ));
    }
    if isset(attributes, &["style", "elements", "link", "color", "text"]) {
        classes.push("has-link-color".to_string());
    }
    classes
}

/// `get_block_wrapper_attributes( array( 'class' => $class ) )`.
pub fn wrapper_with_class(ctx: &Ctx, class: &str) -> String {
    let mut extra = Map::new();
    extra.insert("class".into(), json!(class));
    rf_blocks::get_block_wrapper_attributes(ctx, &extra)
}

/// `get_block_wrapper_attributes( $extra )`.
pub fn wrapper(ctx: &Ctx, extra: &[(&str, &str)]) -> String {
    let mut m = Map::new();
    for (k, v) in extra {
        m.insert((*k).into(), json!(v));
    }
    rf_blocks::get_block_wrapper_attributes(ctx, &m)
}

/// `__( $text )` in the default text domain.
pub fn __(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}

/// `_x( $text, $context )` in the default text domain.
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::_x(ctx, text, context, "default")
}

/// `_n( $single, $plural, $number )` in the default text domain.
pub fn _n(ctx: &Ctx, single: &str, plural: &str, number: i64) -> String {
    rf_l10n::_n(ctx, single, plural, number, "default")
}

/// `esc_html()` (with the `esc_html` filter).
pub fn esc_html(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_html(ctx, s)
}

/// `esc_attr()` (with the `attribute_escape` filter).
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_attr(ctx, s)
}

/// `esc_url()`.
pub fn esc_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_url(ctx, s)
}

/// PHP `sprintf()` (string / integer conversions).
pub fn sprintf(format: &str, args: &[&str]) -> String {
    rf_core::util::sprintf(format, args)
}

/// PHP `trim()` with the default character list.
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// PHP `round()` (half away from zero) of a numeric value, formatted like `(string)`.
pub fn php_round_str(v: &Value) -> String {
    let f = match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        Value::Bool(true) => 1.0,
        _ => 0.0,
    };
    rf_core::php::float_to_string(f.round())
}

/// `wp_json_encode( $v, JSON_HEX_TAG | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_AMP )`.
pub fn wp_json_encode_hex(v: &Value) -> String {
    rf_core::util::php_json_encode(
        v,
        rf_core::util::JsonFlags {
            hex_tag: true,
            hex_apos: true,
            hex_quot: true,
            hex_amp: true,
            ..Default::default()
        },
    )
}

/// PHP `uniqid()`: 13 hex digits from the current time (seconds + microseconds).
pub fn uniqid() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let mut st = UNIQ.lock().unwrap_or_else(|e| e.into_inner());
    let (mut sec, mut usec) = (now.as_secs(), u64::from(now.subsec_micros()));
    // PHP sleeps a microsecond between calls so that ids are unique; emulate by bumping.
    if (sec, usec) <= *st {
        (sec, usec) = if st.1 >= 999_999 {
            (st.0 + 1, 0)
        } else {
            (st.0, st.1 + 1)
        };
    }
    *st = (sec, usec);
    format!("{sec:08x}{usec:05x}")
}

static UNIQ: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((0, 0));

/// PHP `strip_tags()` (no allowed tags) — the subset used for attachment alt texts.
pub fn strip_tags(s: &str) -> String {
    rf_formatting::phpfn::strip_tags(s)
}
