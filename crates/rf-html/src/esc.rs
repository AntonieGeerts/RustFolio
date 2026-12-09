//! Context-free ports of the WordPress escaping helpers the HTML API needs.
//!
//! The canonical, filter-aware implementations live in `rf-formatting`, which wave-1 crates
//! may not depend on. The Tag Processor calls `esc_url()` (for URI attributes in
//! `set_attribute()`) and the Interactivity API calls `esc_html()`/`esc_attr()`. These are
//! faithful ports of the PHP functions *without* their filters (`clean_url`, `esc_html`,
//! `attribute_escape`, `kses_allowed_protocols`, `wp_kses_uri_attributes`).
//!
//! An application may install filter-aware replacements:
//! * per app (preferred), receiving the request `Ctx` so the `clean_url`,
//!   `kses_allowed_protocols` and `wp_kses_uri_attributes` filters apply:
//!   [`set_url_escaper_ctx`] / [`set_uri_attributes_provider_ctx`] (stored in the
//!   [`HtmlEscapers`] app registry slot), used by [`esc_url_ctx`],
//!   [`wp_kses_uri_attributes_ctx`] and `set_attribute_ctx()` of the Tag/HTML Processor;
//! * process-wide fn pointers (legacy, no `Ctx`): [`set_url_escaper`] and
//!   [`set_uri_attributes_provider`], used by the ctx-free `set_attribute()`.
//!
//! [`esc_html_ctx`] / [`esc_attr_ctx`] apply WordPress' `esc_html` / `attribute_escape`
//! filters on top of the context-free escaping.

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{AppBuilder, Ctx, json};
use std::sync::{Arc, OnceLock};

/// A filter-aware `esc_url()`: `(ctx, url) -> escaped`.
pub type CtxUrlEscaper = Arc<dyn Fn(&Ctx, &str) -> String + Send + Sync>;
/// A filter-aware `wp_kses_uri_attributes()`: `ctx -> attribute names`.
pub type CtxUriAttributesProvider = Arc<dyn Fn(&Ctx) -> Vec<String> + Send + Sync>;

/// App registry slot for the ctx-aware escapers (see the module docs).
#[derive(Default, Clone)]
pub struct HtmlEscapers {
    /// `esc_url( $url )` with filters (e.g. rf-formatting's `esc_url`).
    pub url_escaper: Option<CtxUrlEscaper>,
    /// `wp_kses_uri_attributes()` with filters (e.g. rf-formatting's).
    pub uri_attributes: Option<CtxUriAttributesProvider>,
}

/// Installs the app's filter-aware `esc_url()` (used by [`esc_url_ctx`] and
/// `set_attribute_ctx()` for URI attributes), e.g.
/// `rf_html::esc::set_url_escaper_ctx(b, |ctx, url| rf_formatting::esc_url(ctx, url))`.
pub fn set_url_escaper_ctx(b: &mut AppBuilder, f: impl Fn(&Ctx, &str) -> String + Send + Sync + 'static) {
    b.registry::<HtmlEscapers>().url_escaper = Some(Arc::new(f));
}

/// Installs the app's filter-aware `wp_kses_uri_attributes()`.
pub fn set_uri_attributes_provider_ctx(b: &mut AppBuilder, f: impl Fn(&Ctx) -> Vec<String> + Send + Sync + 'static) {
    b.registry::<HtmlEscapers>().uri_attributes = Some(Arc::new(f));
}

/// `esc_url( $url )` for a request: the app's [`HtmlEscapers::url_escaper`]; else the
/// process-wide escaper or the context-free [`esc_url`], followed by the `clean_url` filter
/// (`kses_allowed_protocols` cannot apply without the installed escaper).
pub fn esc_url_ctx(ctx: &Ctx, url: &str) -> String {
    if let Some(f) = ctx.reg::<HtmlEscapers>().and_then(|e| e.url_escaper.clone()) {
        return f(ctx, url);
    }
    let escaped = tag_processor_esc_url(url);
    // esc_url() returns early (unfiltered) when nothing is left of the URL.
    if escaped.is_empty() || !rf_core::hooks::has_filter(ctx, "clean_url") {
        return escaped;
    }
    rf_core::hooks::apply_filters_str(ctx, "clean_url", escaped, &[json!(url), json!("display")])
}

/// `wp_kses_uri_attributes()` for a request: the app's [`HtmlEscapers::uri_attributes`];
/// else the default (or process-wide) list through the `wp_kses_uri_attributes` filter.
pub fn wp_kses_uri_attributes_ctx(ctx: &Ctx) -> Vec<String> {
    if let Some(f) = ctx.reg::<HtmlEscapers>().and_then(|e| e.uri_attributes.clone()) {
        return f(ctx);
    }
    let list = wp_kses_uri_attributes();
    if !rf_core::hooks::has_filter(ctx, "wp_kses_uri_attributes") {
        return list;
    }
    let v = rf_core::hooks::apply_filters(ctx, "wp_kses_uri_attributes", json!(list), &[]);
    match v {
        serde_json::Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
        serde_json::Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `in_array( $comparable_name, wp_kses_uri_attributes(), true )` for a request.
pub(crate) fn is_uri_attribute_ctx(ctx: &Ctx, comparable_name: &str) -> bool {
    let has_slot = ctx.reg::<HtmlEscapers>().is_some_and(|e| e.uri_attributes.is_some());
    if !has_slot && !rf_core::hooks::has_filter(ctx, "wp_kses_uri_attributes") {
        return is_uri_attribute(comparable_name);
    }
    wp_kses_uri_attributes_ctx(ctx).iter().any(|a| a == comparable_name)
}

/// `esc_html( $text )` with the `esc_html` filter.
pub fn esc_html_ctx(ctx: &Ctx, text: &str) -> String {
    let safe = esc_html(text);
    if !rf_core::hooks::has_filter(ctx, "esc_html") {
        return safe;
    }
    rf_core::hooks::apply_filters_str(ctx, "esc_html", safe, &[json!(text)])
}

/// `esc_attr( $text )` with the `attribute_escape` filter.
pub fn esc_attr_ctx(ctx: &Ctx, text: &str) -> String {
    let safe = esc_attr(text);
    if !rf_core::hooks::has_filter(ctx, "attribute_escape") {
        return safe;
    }
    rf_core::hooks::apply_filters_str(ctx, "attribute_escape", safe, &[json!(text)])
}

/// Signature of a replacement `esc_url()` implementation.
pub type UrlEscaper = fn(&str) -> String;

static URL_ESCAPER: OnceLock<UrlEscaper> = OnceLock::new();
static URI_ATTRIBUTES: OnceLock<fn() -> Vec<String>> = OnceLock::new();

/// Installs a process-wide `esc_url()` used by [`crate::TagProcessor::set_attribute`] for
/// URI attributes. Can be set once; returns `false` if one was already installed.
pub fn set_url_escaper(f: UrlEscaper) -> bool {
    URL_ESCAPER.set(f).is_ok()
}

/// Installs a process-wide provider for `wp_kses_uri_attributes()` (e.g. one that applies
/// the `wp_kses_uri_attributes` filter). Can be set once.
pub fn set_uri_attributes_provider(f: fn() -> Vec<String>) -> bool {
    URI_ATTRIBUTES.set(f).is_ok()
}

/// The `esc_url()` used by the Tag Processor (installed escaper or [`esc_url`]).
pub(crate) fn tag_processor_esc_url(url: &str) -> String {
    match URL_ESCAPER.get() {
        Some(f) => f(url),
        None => esc_url(url),
    }
}

/// `wp_kses_uri_attributes()` (unfiltered default list unless a provider was installed).
pub fn wp_kses_uri_attributes() -> Vec<String> {
    if let Some(f) = URI_ATTRIBUTES.get() {
        return f();
    }
    [
        "action",
        "archive",
        "background",
        "cite",
        "classid",
        "codebase",
        "data",
        "formaction",
        "href",
        "icon",
        "longdesc",
        "manifest",
        "poster",
        "profile",
        "src",
        "usemap",
        "xmlns",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

pub(crate) fn is_uri_attribute(comparable_name: &str) -> bool {
    if let Some(f) = URI_ATTRIBUTES.get() {
        return f().iter().any(|a| a == comparable_name);
    }
    matches!(
        comparable_name,
        "action"
            | "archive"
            | "background"
            | "cite"
            | "classid"
            | "codebase"
            | "data"
            | "formaction"
            | "href"
            | "icon"
            | "longdesc"
            | "manifest"
            | "poster"
            | "profile"
            | "src"
            | "usemap"
            | "xmlns"
    )
}

/// `wp_allowed_protocols()` default list (unfiltered).
pub const DEFAULT_ALLOWED_PROTOCOLS: &[&str] = &[
    "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp",
    "feed", "telnet", "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
];

/// `$allowedentitynames` from kses.php.
pub const ALLOWED_ENTITY_NAMES: &[&str] = &[
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf",
    "laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "acute", "micro", "para", "middot",
    "cedil", "ordm", "raquo", "iquest", "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring",
    "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml",
    "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave",
    "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde",
    "auml", "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave", "iacute",
    "icirc", "iuml", "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide",
    "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn", "yuml", "quot", "amp", "lt",
    "gt", "apos", "OElig", "oelig", "Scaron", "scaron", "Yuml", "circ", "tilde", "ensp", "emsp",
    "thinsp", "zwnj", "zwj", "lrm", "rlm", "ndash", "mdash", "lsquo", "rsquo", "sbquo", "ldquo",
    "rdquo", "bdquo", "dagger", "Dagger", "permil", "lsaquo", "rsaquo", "euro", "fnof", "Alpha",
    "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa", "Lambda", "Mu",
    "Nu", "Xi", "Omicron", "Pi", "Rho", "Sigma", "Tau", "Upsilon", "Phi", "Chi", "Psi", "Omega",
    "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa",
    "lambda", "mu", "nu", "xi", "omicron", "pi", "rho", "sigmaf", "sigma", "tau", "upsilon", "phi",
    "chi", "psi", "omega", "thetasym", "upsih", "piv", "bull", "hellip", "prime", "Prime", "oline",
    "frasl", "weierp", "image", "real", "trade", "alefsym", "larr", "uarr", "rarr", "darr", "harr",
    "crarr", "lArr", "uArr", "rArr", "dArr", "hArr", "forall", "part", "exist", "empty", "nabla",
    "isin", "notin", "ni", "prod", "sum", "minus", "lowast", "radic", "prop", "infin", "ang",
    "and", "or", "cap", "cup", "int", "sim", "cong", "asymp", "ne", "equiv", "le", "ge", "sub",
    "sup", "nsub", "sube", "supe", "oplus", "otimes", "perp", "sdot", "lceil", "rceil", "lfloor",
    "rfloor", "lang", "rang", "loz", "spades", "clubs", "hearts", "diams", "sup1", "sup2", "sup3",
    "frac14", "frac12", "frac34", "there4",
];

/// `valid_unicode()`.
pub fn valid_unicode(i: u64) -> bool {
    i == 0x9
        || i == 0xA
        || i == 0xD
        || (0x20..=0xD7FF).contains(&i)
        || (0xE000..=0xFFFD).contains(&i)
        || (0x10000..=0x10FFFF).contains(&i)
}

static RE_NORM_DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&amp;#(0*[1-9][0-9]{0,6});").unwrap());
static RE_NORM_HEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"&amp;#[Xx](0*[1-9A-Fa-f][0-9A-Fa-f]{0,5});").unwrap());
static RE_NORM_NAMED: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"&amp;([A-Za-z]{2,8}[0-9]{0,2});").unwrap());

/// `wp_kses_normalize_entities( $content, 'html' )`.
pub fn wp_kses_normalize_entities(content: &str) -> String {
    let content = content.replace('&', "&amp;");
    let content = RE_NORM_DEC.replace_all(&content, |c: &regex::Captures| {
        let i = &c[1];
        let n: u64 = i.parse().unwrap_or(0);
        if valid_unicode(n) {
            let t = i.trim_start_matches('0');
            format!("&#{:0>3};", t)
        } else {
            format!("&amp;#{i};")
        }
    });
    let content = RE_NORM_HEX.replace_all(&content, |c: &regex::Captures| {
        let h = &c[1];
        let n = u64::from_str_radix(h, 16).unwrap_or(0);
        if !valid_unicode(n) {
            format!("&amp;#x{h};")
        } else {
            format!("&#x{};", h.trim_start_matches('0'))
        }
    });
    let content = RE_NORM_NAMED.replace_all(&content, |c: &regex::Captures| {
        let i = &c[1];
        if ALLOWED_ENTITY_NAMES.contains(&i) {
            format!("&{i};")
        } else {
            format!("&amp;{i};")
        }
    });
    content.into_owned()
}

/// PHP's HTML 4.01 `unicode_cp_is_allowed()` used by `htmlspecialchars( double_encode=false )`.
fn html401_cp_allowed(cp: u64) -> bool {
    (0x20..=0x7E).contains(&cp)
        || cp == 0x0A
        || cp == 0x09
        || cp == 0x0D
        || (0xA0..=0xD7FF).contains(&cp)
        || ((0xE000..=0x10FFFF).contains(&cp)
            && (cp & 0xFFFF) < 0xFFFE
            && !(0xFDD0..=0xFDEF).contains(&cp))
}

/// Length of a valid (non-double-encodable) entity at the start of `s` according to PHP's
/// `htmlspecialchars( ..., double_encode: false )` with the HTML 4.01 table.
fn php_valid_entity_len(s: &[u8]) -> Option<usize> {
    if s.len() < 3 || s[0] != b'&' {
        return None;
    }
    if s[1] == b'#' {
        let hex = matches!(s.get(2), Some(b'x') | Some(b'X'));
        let start = if hex { 3 } else { 2 };
        let mut j = start;
        while j < s.len()
            && (if hex {
                s[j].is_ascii_hexdigit()
            } else {
                s[j].is_ascii_digit()
            })
        {
            j += 1;
        }
        if j == start || j >= s.len() || s[j] != b';' {
            return None;
        }
        let digits = std::str::from_utf8(&s[start..j]).ok()?;
        let cp = u64::from_str_radix(digits, if hex { 16 } else { 10 }).ok()?;
        if cp > 0x10FFFF || !html401_cp_allowed(cp) {
            return None;
        }
        return Some(j + 1);
    }
    let mut j = 1;
    while j < s.len() && s[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j == 1 || j >= s.len() || s[j] != b';' {
        return None;
    }
    let name = std::str::from_utf8(&s[1..j]).ok()?;
    // HTML 4.01 named entities are $allowedentitynames minus `apos`.
    if name != "apos" && ALLOWED_ENTITY_NAMES.contains(&name) {
        return Some(j + 1);
    }
    None
}

/// `htmlspecialchars( $text, ENT_QUOTES, 'UTF-8', false )` (HTML 4.01 entity table).
pub fn htmlspecialchars_no_double(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 8);
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        let rep = match b[i] {
            b'&' => {
                if let Some(len) = php_valid_entity_len(&b[i..]) {
                    i += len;
                    continue;
                }
                "&amp;"
            }
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#039;",
            _ => {
                i += 1;
                continue;
            }
        };
        out.push_str(&text[last..i]);
        out.push_str(rep);
        i += 1;
        last = i;
    }
    out.push_str(&text[last..]);
    out
}

/// `_wp_specialchars( $text, ENT_QUOTES )` — the core of `esc_html()` / `esc_attr()`.
pub fn wp_specialchars_quotes(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    if !text
        .bytes()
        .any(|c| matches!(c, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return text.to_string();
    }
    htmlspecialchars_no_double(&wp_kses_normalize_entities(text))
}

/// `esc_html()` without the `esc_html` filter.
pub fn esc_html(text: &str) -> String {
    wp_specialchars_quotes(text)
}

/// `esc_attr()` without the `attribute_escape` filter.
pub fn esc_attr(text: &str) -> String {
    wp_specialchars_quotes(text)
}

/// `wp_kses_no_null()` with `slash_zero => remove`.
pub fn wp_kses_no_null(content: &str) -> String {
    static RE_CTRL: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"[\x00-\x08\x0B\x0C\x0E-\x1F]").unwrap());
    static RE_SLASH_ZERO: Lazy<Regex> = Lazy::new(|| Regex::new(r"\\+0+").unwrap());
    let c = RE_CTRL.replace_all(content, "");
    RE_SLASH_ZERO.replace_all(&c, "").into_owned()
}

/// `wp_kses_decode_entities()` (numeric only; `chr()` semantics: value mod 256 as a byte).
fn wp_kses_decode_entities(content: &str) -> String {
    static RE_DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#([0-9]+);").unwrap());
    static RE_HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#[Xx]([0-9A-Fa-f]+);").unwrap());
    let chr = |n: u128| -> String {
        let b = (n % 256) as u8;
        if b < 0x80 {
            (b as char).to_string()
        } else {
            "\u{FFFD}".to_string()
        }
    };
    let c = RE_DEC.replace_all(content, |c: &regex::Captures| {
        chr(c[1].parse::<u128>().unwrap_or(u128::MAX))
    });
    RE_HEX
        .replace_all(&c, |c: &regex::Captures| {
            chr(u128::from_str_radix(&c[1], 16).unwrap_or(u128::MAX))
        })
        .into_owned()
}

fn wp_kses_bad_protocol_once2(scheme: &str, allowed: &[&str]) -> String {
    let scheme = wp_kses_decode_entities(scheme);
    let scheme: String = scheme
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'))
        .collect();
    let scheme = wp_kses_no_null(&scheme).to_ascii_lowercase();
    if allowed.iter().any(|p| p.to_ascii_lowercase() == scheme) {
        format!("{scheme}:")
    } else {
        String::new()
    }
}

fn wp_kses_bad_protocol_once(content: &str, allowed: &[&str], count: u32) -> String {
    // preg_replace( '/(&#0*58(?![;0-9])|&#x0*3a(?![;a-f0-9]))/i', '$1;', $content ) — emulated
    // without look-ahead.
    let content = fix_colon_entities(content);
    static RE_SPLIT: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i):|&#0*58;|&#x0*3a;|&colon;").unwrap());
    if let Some(m) = RE_SPLIT.find(&content) {
        let first = &content[..m.start()];
        let second = &content[m.end()..];
        if !first.contains("/?") {
            let mut rest = second
                .trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0b'))
                .to_string();
            let protocol = wp_kses_bad_protocol_once2(first, allowed);
            if protocol == "feed:" {
                if count > 2 {
                    return String::new();
                }
                rest = wp_kses_bad_protocol_once(&rest, allowed, count + 1);
                if rest.is_empty() || rest == "0" {
                    return rest;
                }
            }
            return format!("{protocol}{rest}");
        }
    }
    content
}

fn fix_colon_entities(content: &str) -> String {
    let b = content.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut i = 0;
    let mut last = 0;
    while i + 1 < b.len() {
        if b[i] == b'&' && b[i + 1] == b'#' {
            let mut j = i + 2;
            let hex = j < b.len() && (b[j] == b'x' || b[j] == b'X');
            if hex {
                j += 1;
            }
            while j < b.len() && b[j] == b'0' {
                j += 1;
            }
            let (want, len) = if hex { (b"3a", 2) } else { (b"58", 2) };
            if j + len <= b.len() && b[j..j + len].eq_ignore_ascii_case(&want[..]) {
                let end = j + len;
                let next = b.get(end).copied();
                let blocked = match next {
                    Some(c) if hex => c == b';' || c.is_ascii_hexdigit(),
                    Some(c) => c == b';' || c.is_ascii_digit(),
                    None => false,
                };
                if !blocked {
                    out.push_str(&content[last..end]);
                    out.push(';');
                    last = end;
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&content[last..]);
    out
}

/// `wp_kses_bad_protocol()`.
pub fn wp_kses_bad_protocol(content: &str, allowed: &[&str]) -> String {
    let mut content = wp_kses_no_null(content);
    if (content.starts_with("https://") && allowed.contains(&"https"))
        || (content.starts_with("http://") && allowed.contains(&"http"))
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

/// `_deep_replace()`.
fn deep_replace(search: &[&str], subject: &str) -> String {
    let mut s = subject.to_string();
    loop {
        let mut found = false;
        for needle in search {
            if s.contains(needle) {
                found = true;
                s = s.replace(needle, "");
            }
        }
        if !found {
            return s;
        }
    }
}

struct ParsedUrl {
    scheme: Option<String>,
    user: Option<String>,
    pass: Option<String>,
    host: Option<String>,
    port: Option<String>,
}

/// Minimal PHP `parse_url()` for the authority components `esc_url()` needs.
fn parse_url_authority(url: &str) -> ParsedUrl {
    let mut p = ParsedUrl {
        scheme: None,
        user: None,
        pass: None,
        host: None,
        port: None,
    };
    let mut rest = url;
    if let Some(colon) = url.find(':') {
        let cand = &url[..colon];
        if !cand.is_empty()
            && cand.as_bytes()[0].is_ascii_alphabetic()
            && cand
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
        {
            p.scheme = Some(cand.to_string());
            rest = &url[colon + 1..];
        }
    }
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let mut auth = &after[..end];
        if let Some(at) = auth.rfind('@') {
            let ui = &auth[..at];
            match ui.split_once(':') {
                Some((u, pw)) => {
                    p.user = Some(u.to_string());
                    p.pass = Some(pw.to_string());
                }
                None => p.user = Some(ui.to_string()),
            }
            auth = &auth[at + 1..];
        }
        let (host, port) = if auth.starts_with('[') {
            match auth.find(']') {
                Some(close) => {
                    let h = &auth[..=close];
                    let rem = &auth[close + 1..];
                    (h, rem.strip_prefix(':'))
                }
                None => (auth, None),
            }
        } else {
            match auth.rfind(':') {
                Some(c) => (&auth[..c], Some(&auth[c + 1..])),
                None => (auth, None),
            }
        };
        if !host.is_empty() {
            p.host = Some(host.to_string());
        }
        if let Some(port) = port
            && !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit()) {
                p.port = Some(port.trim_start_matches('0').to_string())
                    .map(|s| if s.is_empty() { "0".into() } else { s });
            }
    }
    p
}

/// `esc_url( $url )` in the `display` context with the default allowed protocols and
/// without the `clean_url` filter.
pub fn esc_url(url: &str) -> String {
    esc_url_with(url, DEFAULT_ALLOWED_PROTOCOLS)
}

/// `esc_url( $url, $protocols )` (display context, no `clean_url` filter).
pub fn esc_url_with(url: &str, protocols: &[&str]) -> String {
    if url.is_empty() {
        return String::new();
    }
    let url = url
        .trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
        .replace(' ', "%20");
    let url: String = url
        .chars()
        .filter(|&c| {
            (c as u32) >= 0x80
                || c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '-' | '~'
                        | '+'
                        | '_'
                        | '.'
                        | '?'
                        | '#'
                        | '='
                        | '!'
                        | '&'
                        | ';'
                        | ','
                        | '/'
                        | ':'
                        | '%'
                        | '@'
                        | '$'
                        | '|'
                        | '*'
                        | '\''
                        | '('
                        | ')'
                        | '['
                        | ']'
                )
        })
        .collect();
    if url.is_empty() {
        return url;
    }
    let mut url = if !url.to_ascii_lowercase().starts_with("mailto:") {
        deep_replace(&["%0d", "%0a", "%0D", "%0A"], &url)
    } else {
        url
    };
    url = url.replace(";//", "://");

    static RE_PHP: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+?\.php").unwrap());
    let first = url.as_bytes()[0];
    if !url.contains(':') && !matches!(first, b'/' | b'#' | b'?') && !RE_PHP.is_match(&url) {
        let scheme = if protocols.first() == Some(&"https") {
            "https://"
        } else {
            "http://"
        };
        url = format!("{scheme}{url}");
    }

    url = wp_kses_normalize_entities(&url);
    url = url.replace("&amp;", "&#038;").replace('\'', "&#039;");

    if url.contains('[') || url.contains(']') {
        let parsed = parse_url_authority(&url);
        let mut front = String::new();
        if let Some(s) = &parsed.scheme {
            front.push_str(s);
            front.push_str("://");
        } else if url.starts_with('/') {
            front.push_str("//");
        }
        if let Some(u) = &parsed.user {
            front.push_str(u);
        }
        if let Some(pw) = &parsed.pass {
            front.push(':');
            front.push_str(pw);
        }
        if parsed.user.is_some() || parsed.pass.is_some() {
            front.push('@');
        }
        if let Some(h) = &parsed.host {
            front.push_str(h);
        }
        if let Some(port) = &parsed.port {
            front.push(':');
            front.push_str(port);
        }
        let end_dirty = if front.is_empty() {
            url.clone()
        } else {
            url.replace(&front, "")
        };
        let end_clean = end_dirty.replace('[', "%5B").replace(']', "%5D");
        if !end_dirty.is_empty() {
            url = url.replace(&end_dirty, &end_clean);
        }
    }

    if url.starts_with('/') {
        url
    } else {
        let good = wp_kses_bad_protocol(&url, protocols);
        if good.to_lowercase() != url.to_lowercase() {
            return String::new();
        }
        good
    }
}

/// `wp_has_noncharacters()` — whether the text contains Unicode noncharacters.
pub fn wp_has_noncharacters(text: &str) -> bool {
    text.chars().any(|c| {
        let cp = c as u32;
        (0xFDD0..=0xFDEF).contains(&cp) || (cp & 0xFFFE) == 0xFFFE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_html_matches_wp() {
        // wp-php: esc_html("&apos; &foo; &amp; &#0; &#x41; &#65; &nbsp; &Nbsp; a&b &#1114112; &hellip; &#x1F600;")
        assert_eq!(
            esc_html(
                "&apos; &foo; &amp; &#0; &#x41; &#65; &nbsp; &Nbsp; a&b &#1114112; &hellip; &#x1F600;"
            ),
            "&amp;apos; &amp;foo; &amp; &amp;#0; &#x41; &#065; &nbsp; &amp;Nbsp; a&amp;b &amp;#1114112; &hellip; &#x1F600;"
        );
    }

    #[test]
    fn esc_url_matches_wp() {
        assert_eq!(esc_url("javascript:alert(1)"), "");
        assert_eq!(
            esc_url("http://a.com/x?a=1&b=2&amp;c='"),
            "http://a.com/x?a=1&#038;b=2&#038;c=&#039;"
        );
        assert_eq!(esc_url("example.com/[x]"), "http://example.com/%5Bx%5D");
        assert_eq!(esc_url("/a b"), "/a%20b");
        assert_eq!(esc_url("mailto:a@b.c"), "mailto:a@b.c");
        assert_eq!(esc_url("#foo"), "#foo");
        assert_eq!(esc_url("foo.php?a"), "foo.php?a");
        assert_eq!(esc_url("http://[::1]:80/a[b]"), "http://[::1]:80/a%5Bb%5D");
    }
}
