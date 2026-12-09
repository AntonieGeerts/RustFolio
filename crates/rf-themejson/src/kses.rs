//! `safecss_filter_attr()` and the bits of kses it needs (ported from wp-includes/kses.php).
//!
//! theme.json uses `safecss_filter_attr()` to validate every generated declaration and the
//! style engine uses it to filter output, so a faithful local port is required here.

use crate::util::php_trim;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, did_action, has_filter};
use rf_core::{Ctx, Value, json};

/// Default `safe_style_css` list (kses.php, WordPress 7.1).
pub const SAFE_STYLE_CSS: &[&str] = &[
    "background",
    "background-color",
    "background-image",
    "background-position",
    "background-repeat",
    "background-size",
    "background-attachment",
    "background-blend-mode",
    "border",
    "border-radius",
    "border-width",
    "border-color",
    "border-style",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-spacing",
    "border-collapse",
    "caption-side",
    "columns",
    "column-count",
    "column-fill",
    "column-gap",
    "column-rule",
    "column-span",
    "column-width",
    "display",
    "color",
    "filter",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "line-height",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-transform",
    "white-space",
    "height",
    "min-height",
    "max-height",
    "width",
    "min-width",
    "max-width",
    "margin",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-top",
    "margin-block-start",
    "margin-block-end",
    "margin-inline-start",
    "margin-inline-end",
    "padding",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "padding-top",
    "padding-block-start",
    "padding-block-end",
    "padding-inline-start",
    "padding-inline-end",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "gap",
    "column-gap",
    "row-gap",
    "grid-template-columns",
    "grid-auto-columns",
    "grid-column-start",
    "grid-column-end",
    "grid-column",
    "grid-column-gap",
    "grid-template-rows",
    "grid-auto-rows",
    "grid-row-start",
    "grid-row-end",
    "grid-row",
    "grid-row-gap",
    "grid-gap",
    "justify-content",
    "justify-items",
    "justify-self",
    "align-content",
    "align-items",
    "align-self",
    "clear",
    "cursor",
    "direction",
    "float",
    "list-style-type",
    "object-fit",
    "object-position",
    "opacity",
    "overflow",
    "vertical-align",
    "writing-mode",
    "position",
    "top",
    "right",
    "bottom",
    "left",
    "z-index",
    "box-shadow",
    "aspect-ratio",
    "container-type",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "color-interpolation",
    "color-interpolation-filters",
    "paint-order",
    "stop-color",
    "stop-opacity",
    "flood-color",
    "flood-opacity",
    "lighting-color",
    "marker",
    "marker-end",
    "marker-mid",
    "marker-start",
    "clip-path",
    "clip-rule",
    "mask",
    "mask-type",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x",
    "y",
    "d",
    "alignment-baseline",
    "baseline-shift",
    "dominant-baseline",
    "glyph-orientation-horizontal",
    "glyph-orientation-vertical",
    "text-anchor",
    "unicode-bidi",
    "word-spacing",
    "font-size-adjust",
    "font-stretch",
    "color-rendering",
    "image-rendering",
    "shape-rendering",
    "text-rendering",
    "vector-effect",
    "transform",
    "transform-origin",
    "pointer-events",
    "visibility",
    "--*",
];

const CSS_URL_DATA_TYPES: &[&str] = &[
    "background",
    "background-image",
    "cursor",
    "filter",
    "list-style",
    "list-style-image",
    "clip-path",
    "fill",
    "marker",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "stroke",
];
const CSS_GRADIENT_DATA_TYPES: &[&str] = &["background", "background-image"];

/// Default `wp_allowed_protocols()`.
pub const ALLOWED_PROTOCOLS: &[&str] = &[
    "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp",
    "feed", "telnet", "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
];

static CTRL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\x00-\x08\x0B\x0C\x0E-\x1F]").unwrap());
static SLASH_ZERO_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\\+0+").unwrap());
static CUSTOM_VAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^--[a-zA-Z0-9-_]+$").unwrap());
static URL_MATCH_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"url\([^)]+\)").unwrap());
static URL_PIECES_RE: Lazy<fancy_regex::Regex> =
    Lazy::new(|| fancy_regex::Regex::new(r#"(?s)^url\(\s*(['"]?)(.*)(\1)\s*\)$"#).unwrap());
static GRADIENT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:repeating-)?(?:linear|radial|conic)-gradient\((?:[^()]|\([^()]*\))*\)").unwrap()
});
static UNSAFE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\\(&=}]|/\*").unwrap());

/// `wp_kses_no_null()` with the default `slash_zero => remove`.
pub fn wp_kses_no_null(content: &str) -> String {
    let c = CTRL_RE.replace_all(content, "");
    SLASH_ZERO_RE.replace_all(&c, "").into_owned()
}

/// `wp_allowed_protocols()` (the `kses_allowed_protocols` filter applies before `wp_loaded`).
pub fn wp_allowed_protocols(ctx: Option<&Ctx>) -> Vec<String> {
    let base: Vec<String> = ALLOWED_PROTOCOLS.iter().map(|s| s.to_string()).collect();
    let Some(ctx) = ctx else { return base };
    if did_action(ctx, "wp_loaded") > 0 || !has_filter(ctx, "kses_allowed_protocols") {
        return base;
    }
    let v = apply_filters(ctx, "kses_allowed_protocols", json!(base), &[]);
    let mut out: Vec<String> = Vec::new();
    for p in crate::arr::values(&v) {
        let s = crate::arr::to_str(p);
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// `wp_kses_bad_protocol()`.
pub fn wp_kses_bad_protocol(content: &str, allowed: &[String]) -> String {
    let mut content = wp_kses_no_null(content);
    let has = |p: &str| allowed.iter().any(|a| a == p);
    if (content.starts_with("https://") && has("https"))
        || (content.starts_with("http://") && has("http"))
    {
        return content;
    }
    let mut iterations = 0;
    let mut original;
    loop {
        original = content.clone();
        content = wp_kses_bad_protocol_once(&content, allowed, 1);
        iterations += 1;
        if original == content || iterations >= 6 {
            break;
        }
    }
    if original != content {
        return String::new();
    }
    content
}

static COLON_ENT_FIX: Lazy<fancy_regex::Regex> =
    Lazy::new(|| fancy_regex::Regex::new(r"(?i)(&#0*58(?![;0-9])|&#x0*3a(?![;a-f0-9]))").unwrap());
static COLON_SPLIT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i):|&#0*58;|&#x0*3a;|&colon;").unwrap());

fn wp_kses_bad_protocol_once(content: &str, allowed: &[String], count: u32) -> String {
    let content = COLON_ENT_FIX.replace_all(content, "$1;").into_owned();
    let mut split = COLON_SPLIT.splitn(&content, 2);
    let first = split.next().unwrap_or("").to_string();
    let second = split.next().map(str::to_string);
    if let Some(rest) = second
        && !first.contains("/?")
    {
        let mut rest = php_trim(&rest).to_string();
        let protocol = wp_kses_bad_protocol_once2(&first, allowed);
        if protocol == "feed:" {
            if count > 2 {
                return String::new();
            }
            rest = wp_kses_bad_protocol_once(&rest, allowed, count + 1);
            if rest.is_empty() {
                return rest;
            }
        }
        return format!("{protocol}{rest}");
    }
    content
}

fn wp_kses_bad_protocol_once2(scheme: &str, allowed: &[String]) -> String {
    // wp_kses_decode_entities: numeric entities only.
    let scheme = decode_numeric_entities(scheme);
    let scheme: String = scheme.chars().filter(|c| !c.is_whitespace()).collect();
    let scheme = wp_kses_no_null(&scheme).to_lowercase();
    if allowed.iter().any(|p| p.to_lowercase() == scheme) {
        format!("{scheme}:")
    } else {
        String::new()
    }
}

fn decode_numeric_entities(s: &str) -> String {
    static DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#([0-9]+);").unwrap());
    static HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#x([0-9a-f]+);").unwrap());
    let s = DEC.replace_all(s, |c: &regex::Captures| {
        c[1].parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_default()
    });
    HEX.replace_all(&s, |c: &regex::Captures| {
        u32::from_str_radix(&c[1], 16)
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_default()
    })
    .into_owned()
}

const CSS_FUNCTIONS: &[&str] = &[
    "var",
    "calc",
    "min",
    "max",
    "minmax",
    "clamp",
    "repeat",
    "matrix",
    "matrix3d",
    "perspective",
    "rotate",
    "rotate3d",
    "rotateX",
    "rotateY",
    "rotateZ",
    "scale",
    "scale3d",
    "scaleX",
    "scaleY",
    "scaleZ",
    "skew",
    "skewX",
    "skewY",
    "translate",
    "translate3d",
    "translateX",
    "translateY",
    "translateZ",
    "circle",
    "ellipse",
    "inset",
    "path",
    "polygon",
    "rect",
    "shape",
    "xywh",
];

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Length of a balanced parenthesised group starting at `s[0] == '('`, if balanced.
fn balanced_group_len(s: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    for (i, &c) in s.iter().enumerate() {
        if c == b'(' {
            depth += 1;
        } else if c == b')' {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
    }
    None
}

/// Equivalent of the recursive PCRE `\b(?:var|calc|...)(\((?:[^()]|(?1))*\))` removal.
fn strip_css_functions(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let at_boundary = is_word(b[i]) && (i == 0 || !is_word(b[i - 1]));
        if at_boundary {
            let mut matched = None;
            // PCRE alternation order: first alternative that leads to a full match wins.
            for f in CSS_FUNCTIONS {
                let fb = f.as_bytes();
                if b[i..].starts_with(fb)
                    && b.get(i + fb.len()) == Some(&b'(')
                    && let Some(len) = balanced_group_len(&b[i + fb.len()..])
                {
                    matched = Some(fb.len() + len);
                    break;
                }
            }
            if let Some(len) = matched {
                i += len;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn allowed_attr_list(ctx: Option<&Ctx>) -> Vec<String> {
    let base: Vec<String> = SAFE_STYLE_CSS.iter().map(|s| s.to_string()).collect();
    match ctx {
        Some(ctx) if has_filter(ctx, "safe_style_css") => {
            let v = apply_filters(ctx, "safe_style_css", json!(base), &[]);
            crate::arr::values(&v)
                .into_iter()
                .map(crate::arr::to_str)
                .collect()
        }
        _ => base,
    }
}

/// `safecss_filter_attr( $css )`.
pub fn safecss_filter_attr(ctx: Option<&Ctx>, css: &str) -> String {
    let css = wp_kses_no_null(css);
    let css = css.replace(['\n', '\r', '\t'], "");
    let allowed_protocols = wp_allowed_protocols(ctx);
    let css_array: Vec<&str> = php_trim(&css).split(';').collect();
    let mut allowed_attr = allowed_attr_list(ctx);
    if allowed_attr.is_empty() {
        return css;
    }
    let mut out = String::new();
    for css_item in css_array {
        if css_item.is_empty() {
            continue;
        }
        let css_item = php_trim(css_item);
        let mut css_test_string = css_item.to_string();
        let mut found = false;
        let mut url_attr = false;
        let mut gradient_attr = false;
        let mut is_custom_var = false;
        let mut value_part = "";
        if !css_item.contains(':') {
            found = true;
        } else {
            let (sel, val) = css_item.split_once(':').unwrap();
            value_part = val;
            let css_selector = php_trim(sel);
            if allowed_attr.iter().any(|a| a == "--*") && CUSTOM_VAR_RE.is_match(css_selector) {
                allowed_attr.push(css_selector.to_string());
                is_custom_var = true;
            }
            if allowed_attr.iter().any(|a| a == css_selector) {
                found = true;
                url_attr = CSS_URL_DATA_TYPES.contains(&css_selector);
                gradient_attr = CSS_GRADIENT_DATA_TYPES.contains(&css_selector);
            }
            if is_custom_var {
                let css_value = php_trim(val);
                url_attr = css_value.starts_with("url(");
                gradient_attr = css_value.contains("-gradient(");
            }
        }

        if found && url_attr {
            for m in URL_MATCH_RE.find_iter(value_part) {
                let url_match = m.as_str();
                let piece = URL_PIECES_RE
                    .captures(url_match)
                    .ok()
                    .flatten()
                    .and_then(|c| c.get(2).map(|x| x.as_str().to_string()));
                let piece = piece.unwrap_or_default();
                if piece.is_empty() || piece == "0" {
                    found = false;
                    break;
                }
                let url = php_trim(&piece).to_string();
                if url.is_empty()
                    || url == "0"
                    || wp_kses_bad_protocol(&url, &allowed_protocols) != url
                {
                    found = false;
                    break;
                }
                css_test_string = css_test_string.replace(url_match, "");
            }
        }

        if found && gradient_attr {
            let matches: Vec<String> = GRADIENT_RE
                .find_iter(&css_test_string)
                .map(|m| m.as_str().to_string())
                .collect();
            for g in matches {
                css_test_string = css_test_string.replace(&g, "");
            }
        }

        if found {
            let test = strip_css_functions(&css_test_string);
            let mut allow_css = !UNSAFE_RE.is_match(&test);
            if let Some(ctx) = ctx
                && has_filter(ctx, "safecss_filter_attr_allow_css")
            {
                let v = apply_filters(
                    ctx,
                    "safecss_filter_attr_allow_css",
                    Value::Bool(allow_css),
                    &[json!(test)],
                );
                allow_css = rf_core::php::truthy(&v);
            }
            if allow_css {
                if !out.is_empty() {
                    out.push(';');
                }
                out.push_str(css_item);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_css() {
        assert_eq!(safecss_filter_attr(None, "color: red"), "color: red");
        assert_eq!(
            safecss_filter_attr(None, "max-width: var(--wp--style--global--content-size)"),
            "max-width: var(--wp--style--global--content-size)"
        );
        assert_eq!(safecss_filter_attr(None, "foo: bar"), "");
        assert_eq!(safecss_filter_attr(None, "--wp--x: 1px"), "--wp--x: 1px");
        assert_eq!(safecss_filter_attr(None, "color: expression(alert(1))"), "");
        assert_eq!(
            safecss_filter_attr(None, "background-image: url('https://a.b/c.png')"),
            "background-image: url('https://a.b/c.png')"
        );
        assert_eq!(
            safecss_filter_attr(None, "background-image: url('javascript:alert(1)')"),
            ""
        );
        assert_eq!(
            safecss_filter_attr(
                None,
                "background: linear-gradient(135deg,rgb(6,147,227) 0%,rgb(155,81,224) 100%)"
            ),
            "background: linear-gradient(135deg,rgb(6,147,227) 0%,rgb(155,81,224) 100%)"
        );
        assert_eq!(
            safecss_filter_attr(
                None,
                "font-size: clamp(1rem, 1rem + ((1vw - 0.2rem) * 0.196), 1.125rem)"
            ),
            "font-size: clamp(1rem, 1rem + ((1vw - 0.2rem) * 0.196), 1.125rem)"
        );
        assert_eq!(safecss_filter_attr(None, "display: flex"), "display: flex");
    }
}
