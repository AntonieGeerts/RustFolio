//! Selector helpers and viewport breakpoints of `WP_Theme_JSON`.

use super::consts::DEFAULT_VIEWPORT_BREAKPOINTS;
use crate::arr::aget;
use crate::util::css_trim;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::Value;

const SPECIAL: &[u8] = b"/'\"(<\\";

fn has_none_of(s: &str, set: &[u8]) -> bool {
    !s.bytes().any(|b| set.contains(&b))
}

static COMMA_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[ \t\n]*,[ \t\n]*").unwrap());

/// `WP_Theme_JSON::append_to_selector( $selector, $to_append )`.
pub fn append_to_selector(selector: &str, to_append: &str) -> String {
    if !selector.contains(',') {
        return format!("{}{to_append}", css_trim(selector));
    }
    if has_none_of(selector, SPECIAL) {
        let rep = format!("{to_append}, ");
        return format!(
            "{}{to_append}",
            COMMA_RE.replace_all(css_trim(selector), regex::NoExpand(&rep))
        );
    }
    split_selector_list(selector)
        .iter()
        .map(|s| format!("{s}{to_append}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `WP_Theme_JSON::prepend_to_selector( $selector, $to_prepend )`.
pub fn prepend_to_selector(selector: &str, to_prepend: &str) -> String {
    if !selector.contains(',') {
        return format!("{to_prepend}{}", css_trim(selector));
    }
    if has_none_of(selector, SPECIAL) {
        let rep = format!(", {to_prepend}");
        return format!(
            "{to_prepend}{}",
            COMMA_RE.replace_all(css_trim(selector), regex::NoExpand(&rep))
        );
    }
    split_selector_list(selector)
        .iter()
        .map(|s| format!("{to_prepend}{s}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// PHP `strcspn( $s, $chars, $offset )` on bytes.
fn strcspn(s: &[u8], chars: &[u8], offset: usize) -> usize {
    s[offset.min(s.len())..]
        .iter()
        .take_while(|b| !chars.contains(b))
        .count()
}

/// `WP_Theme_JSON::split_selector_list( $selector )`.
pub fn split_selector_list(selector: &str) -> Vec<String> {
    if !selector.contains(',') {
        return vec![css_trim(selector).to_string()];
    }
    let s = selector.as_bytes();
    let len = s.len();
    let mut out = Vec::new();
    let mut depth: i64 = 0;
    let mut at = 0usize;
    let mut was_at = 0usize;
    let sub =
        |a: usize, b: usize| -> String { css_trim(&String::from_utf8_lossy(&s[a..b])).to_string() };
    while at < len {
        let next_at = at + strcspn(s, b"/,'\"()<-\\", at);
        if next_at >= len {
            break;
        }
        let cp = s[next_at];
        if cp == b'\\' {
            at = (next_at + 2).min(len);
            continue;
        }
        if cp == b'(' || cp == b')' {
            depth += if cp == b'(' { 1 } else { -1 };
            at = next_at + 1;
            continue;
        }
        if cp == b'\'' || cp == b'"' {
            let mut end = next_at + 1;
            while end < len {
                end += strcspn(s, &[cp, b'\\'], end);
                if end >= len {
                    break;
                }
                let ec = s[end];
                if ec == b'\\' {
                    end += 2;
                    continue;
                }
                if ec == cp {
                    end += 1;
                    break;
                }
                end += 1;
            }
            at = end;
            continue;
        }
        if cp == b'/' && next_at + 1 < len && s[next_at + 1] == b'*' {
            let rest = &selector[next_at + 1..];
            at = match rest.find("*/") {
                Some(p) => next_at + 1 + p + 2,
                None => len,
            };
            continue;
        }
        if (cp == b'<' && s[next_at..].starts_with(b"<!--"))
            || (cp == b'-' && s[next_at..].starts_with(b"-->"))
        {
            at = next_at + if cp == b'<' { 4 } else { 3 };
            continue;
        }
        if cp == b',' && depth == 0 {
            out.push(sub(was_at, next_at));
            at = next_at + 1;
            was_at = at;
            continue;
        }
        at = next_at + 1;
    }
    if was_at < len {
        out.push(sub(was_at, len));
    }
    out
}

/// `WP_Theme_JSON::scope_selector( $scope, $selector )`.
pub fn scope_selector(scope: &str, selector: &str) -> String {
    if scope.is_empty() || scope == "0" || selector.is_empty() || selector == "0" {
        return selector.to_string();
    }
    let scopes = split_selector_list(scope);
    let selectors = split_selector_list(selector);
    let mut scoped = Vec::new();
    let empty = |s: &str| s.is_empty() || s == "0";
    for outer in &scopes {
        for inner in &selectors {
            if !empty(outer) && !empty(inner) {
                scoped.push(format!("{outer} {inner}"));
            } else if empty(outer) {
                scoped.push(inner.clone());
            } else if empty(inner) {
                scoped.push(outer.clone());
            }
        }
    }
    scoped.join(", ")
}

static FIRST_TOKEN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^ \t\n\x0B\x0C\r:]+").unwrap());

/// `WP_Theme_JSON::get_block_style_variation_selector( $variation_name, $block_selector )`.
pub fn get_block_style_variation_selector(variation_name: &str, block_selector: &str) -> String {
    let class = format!(".is-style-{variation_name}");
    if block_selector.is_empty() || block_selector == "0" {
        return class;
    }
    split_selector_list(block_selector)
        .iter()
        .map(|part| {
            FIRST_TOKEN_RE
                .replacen(part, 1, |c: &regex::Captures| format!("{}{class}", &c[0]))
                .into_owned()
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `WP_Theme_JSON::get_block_style_variation_feature_selector( $style_variation, $feature_selector )`.
pub fn get_block_style_variation_feature_selector(
    style_variation: &Value,
    feature_selector: &str,
) -> String {
    let name = match aget(style_variation, "name").filter(|v| !v.is_null()) {
        Some(n) => crate::arr::to_str(n),
        None => match aget(style_variation, "path") {
            Some(p) => crate::arr::values(p)
                .last()
                .map(|v| crate::arr::to_str(v))
                .unwrap_or_default(),
            None => String::new(),
        },
    };
    if name.is_empty() || name == "0" {
        return match aget(style_variation, "selector").filter(|v| !v.is_null()) {
            Some(s) => crate::arr::to_str(s),
            None => feature_selector.to_string(),
        };
    }
    let prefix = format!(".is-style-{name} ");
    let parts: Vec<String> = split_selector_list(feature_selector)
        .into_iter()
        .map(|s| {
            if let Some(r) = s.strip_prefix(&prefix) {
                r.to_string()
            } else {
                s
            }
        })
        .collect();
    get_block_style_variation_selector(&name, &parts.join(", "))
}

/// `WP_Theme_JSON::get_viewport_media_queries( $viewport_settings, $options )`.
pub fn get_viewport_media_queries(
    viewport_settings: Option<&Value>,
    include_desktop: bool,
) -> IndexMap<String, String> {
    let bp = sanitize_viewport_settings(viewport_settings);
    let mut out = IndexMap::new();
    if let Some(m) = bp.get("mobile") {
        out.insert("@mobile".to_string(), format!("@media (width <= {m})"));
    }
    if let Some(t) = bp.get("tablet") {
        let q = match bp.get("mobile") {
            Some(m) => format!("@media ({m} < width <= {t})"),
            None => format!("@media (width <= {t})"),
        };
        out.insert("@tablet".to_string(), q);
    }
    if include_desktop {
        let d = bp
            .get("tablet")
            .or_else(|| bp.get("mobile"))
            .cloned()
            .unwrap_or_default();
        out.insert("@desktop".to_string(), format!("@media (width > {d})"));
    }
    out
}

static BREAKPOINT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?:\d+|\d*\.\d+)(?:px|em|rem)$").unwrap());

/// `WP_Theme_JSON::get_viewport_breakpoint_value_in_pixels( $value )`.
fn breakpoint_px(value: &Value) -> Option<f64> {
    let Value::String(s) = value else { return None };
    let v = crate::util::php_trim(s);
    if v.is_empty() || !BREAKPOINT_RE.is_match(v) {
        return None;
    }
    let (unit, number) = if let Some(n) = v.strip_suffix("rem") {
        ("rem", rf_core::php::floatval(n))
    } else {
        (&v[v.len() - 2..], rf_core::php::floatval(&v[..v.len() - 2]))
    };
    Some(if unit == "px" { number } else { number * 16.0 })
}

/// `WP_Theme_JSON::sanitize_viewport_settings( $viewport_settings )`.
pub fn sanitize_viewport_settings(viewport_settings: Option<&Value>) -> IndexMap<String, String> {
    let defaults = || {
        DEFAULT_VIEWPORT_BREAKPOINTS
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<IndexMap<_, _>>()
    };
    let Some(vs) = viewport_settings.filter(|v| crate::arr::is_arr(v)) else {
        return defaults();
    };
    let mut bps: IndexMap<String, (String, f64)> = IndexMap::new();
    for (bp, _) in DEFAULT_VIEWPORT_BREAKPOINTS {
        let value = aget(vs, bp).cloned().unwrap_or(Value::Null);
        if let Some(px) = breakpoint_px(&value) {
            bps.insert(
                bp.to_string(),
                (
                    crate::util::php_trim(value.as_str().unwrap_or("")).to_string(),
                    px,
                ),
            );
        }
    }
    if bps.is_empty() {
        return defaults();
    }
    if bps.len() == 1 {
        let (k, (v, _)) = bps.into_iter().next().expect("one");
        let mut m = IndexMap::new();
        m.insert(k, v);
        return m;
    }
    let mut out = IndexMap::new();
    let mobile = bps["mobile"].clone();
    out.insert("mobile".to_string(), mobile.0.clone());
    if let Some(t) = bps.get("tablet")
        && mobile.1 < t.1
    {
        out.insert("tablet".to_string(), t.0.clone());
    }
    out
}

/// [`sanitize_viewport_settings`] as a PHP array value.
pub fn sanitize_viewport_settings_value(viewport_settings: Option<&Value>) -> Value {
    let mut m = rf_core::Map::new();
    for (k, v) in sanitize_viewport_settings(viewport_settings) {
        m.insert(k, Value::String(v));
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors() {
        assert_eq!(append_to_selector("a, b", ":hover"), "a:hover, b:hover");
        assert_eq!(append_to_selector(".x", " .y"), ".x .y");
        assert_eq!(
            append_to_selector(":is(a, b), c", ":hover"),
            ":is(a, b):hover, c:hover"
        );
        assert_eq!(prepend_to_selector("a, b", ".p "), ".p a, .p b");
        assert_eq!(
            split_selector_list("a[x=\",\"], b"),
            vec!["a[x=\",\"]", "b"]
        );
        assert_eq!(scope_selector(".s", "a, b"), ".s a, .s b");
        assert_eq!(
            get_block_style_variation_selector("fill", ".wp-block-button .wp-block-button__link"),
            ".wp-block-button.is-style-fill .wp-block-button__link"
        );
        assert_eq!(
            get_block_style_variation_selector("x", "a:hover, b"),
            "a.is-style-x:hover, b.is-style-x"
        );
    }

    #[test]
    fn viewports() {
        let q = get_viewport_media_queries(None, false);
        assert_eq!(q["@mobile"], "@media (width <= 480px)");
        assert_eq!(q["@tablet"], "@media (480px < width <= 782px)");
        let v = rf_core::json!({"mobile": "30em", "tablet": "400px"});
        assert_eq!(sanitize_viewport_settings(Some(&v)).len(), 1);
    }
}
