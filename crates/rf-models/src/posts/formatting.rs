//! Local ports of the `formatting.php` helpers the content layer needs.
//!
//! rf-models may not depend on rf-formatting, so the handful of sanitizers used by
//! post saving (`sanitize_key`, `sanitize_title`, `sanitize_title_with_dashes`,
//! `remove_accents`, `utf8_uri_encode`, `sanitize_mime_type`, `strip_tags`, `esc_js`,
//! `esc_textarea`, a conservative `sanitize_url`/`esc_url`) are re-implemented here
//! with the same semantics and filter names.

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, apply_filters_str, has_filter};
use rf_core::{Ctx, Value, json};
use unicode_normalization::UnicodeNormalization;

/// `sanitize_key()` without the `sanitize_key` filter (usable at boot).
pub fn sanitize_key_raw(key: &str) -> String {
    key.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
        .collect()
}

/// `sanitize_key( $key )` — lowercase alphanumerics, dashes and underscores; `sanitize_key` filter.
pub fn sanitize_key(ctx: &Ctx, key: &str) -> String {
    let s = sanitize_key_raw(key);
    apply_filters_str(ctx, "sanitize_key", s, &[json!(key)])
}

/// `sanitize_mime_type( $mime_type )`.
pub fn sanitize_mime_type(ctx: &Ctx, mime: &str) -> String {
    let s: String = mime
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '*' | '.' | '/'))
        .collect();
    apply_filters_str(ctx, "sanitize_mime_type", s, &[json!(mime)])
}

/// `remove_accents( $text )` for the default (non-German/Danish/Catalan/Serbian) locale.
pub fn remove_accents(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let normalized: String = text.nfc().collect();
    let mut out = String::with_capacity(normalized.len());
    for c in normalized.chars() {
        match super::accents::accent_replacement(c) {
            Some(r) => out.push_str(r),
            None => out.push(c),
        }
    }
    out
}

/// `remove_accents( $text, $locale )` with the locale-specific overrides.
pub fn remove_accents_locale(text: &str, locale: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let normalized: String = text.nfc().collect();
    let normalized =
        if locale == "ca" { normalized.replace("l·l", "ll") } else { normalized };
    let mut out = String::with_capacity(normalized.len());
    for c in normalized.chars() {
        let over: Option<&str> = if locale.starts_with("de") {
            match c {
                'Ä' => Some("Ae"),
                'ä' => Some("ae"),
                'Ö' => Some("Oe"),
                'ö' => Some("oe"),
                'Ü' => Some("Ue"),
                'ü' => Some("ue"),
                'ẞ' => Some("SS"),
                'ß' => Some("ss"),
                _ => None,
            }
        } else if locale == "da_DK" {
            match c {
                'Æ' => Some("Ae"),
                'æ' => Some("ae"),
                'Ø' => Some("Oe"),
                'ø' => Some("oe"),
                'Å' => Some("Aa"),
                'å' => Some("aa"),
                _ => None,
            }
        } else if locale == "sr_RS" || locale == "bs_BA" {
            match c {
                'Đ' => Some("DJ"),
                'đ' => Some("dj"),
                _ => None,
            }
        } else {
            None
        };
        match over.or_else(|| super::accents::accent_replacement(c)) {
            Some(r) => out.push_str(r),
            None => out.push(c),
        }
    }
    out
}

/// `utf8_uri_encode( $utf8_string, $length, $encode_ascii_characters )`.
pub fn utf8_uri_encode(s: &str, length: usize, encode_ascii: bool) -> String {
    let bytes = s.as_bytes();
    let mut unicode = String::new();
    let mut values: Vec<u8> = Vec::new();
    let mut num_octets = 1usize;
    let mut unicode_length = 0usize;
    for &value in bytes {
        if value < 128 {
            let ch = value as char;
            let encoded = if encode_ascii { rf_core::util::rawurlencode(&ch.to_string()) } else { ch.to_string() };
            if length > 0 && unicode_length + encoded.len() > length {
                break;
            }
            unicode_length += encoded.len();
            unicode.push_str(&encoded);
        } else {
            if values.is_empty() {
                num_octets = if value < 224 {
                    2
                } else if value < 240 {
                    3
                } else {
                    4
                };
            }
            values.push(value);
            if length > 0 && unicode_length + num_octets * 3 > length {
                break;
            }
            if values.len() == num_octets {
                for v in &values {
                    unicode.push_str(&format!("%{v:x}"));
                }
                unicode_length += num_octets * 3;
                values.clear();
                num_octets = 1;
            }
        }
    }
    unicode
}

/// PHP `strip_tags()` (no allowed tags): removes tags, comments and PHP blocks.
pub fn strip_tags(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    // state: 0 = text, 1 = in tag, 2 = in comment-ish (<! ... >), 4 = in <!-- comment -->
    let mut state = 0u8;
    let mut depth = 0i32;
    let mut in_q: u8 = 0;
    while i < b.len() {
        let c = b[i];
        match state {
            0 => {
                if c == b'<' {
                    let next = b.get(i + 1).copied();
                    if next.is_some_and(|n| n.is_ascii_whitespace()) || next.is_none() {
                        out.push(c);
                    } else if b[i..].starts_with(b"<!--") {
                        state = 4;
                        i += 4;
                        continue;
                    } else {
                        state = 1;
                        in_q = 0;
                        depth = 0;
                    }
                } else if c == b'>' && depth > 0 {
                    depth -= 1;
                } else {
                    out.push(c);
                }
            }
            1 => {
                if in_q != 0 {
                    if c == in_q {
                        in_q = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    in_q = c;
                } else if c == b'<' {
                    depth += 1;
                } else if c == b'>' {
                    if depth > 0 {
                        depth -= 1;
                    } else {
                        state = 0;
                    }
                }
            }
            _ => {
                if b[i..].starts_with(b"-->") {
                    state = 0;
                    i += 3;
                    continue;
                }
            }
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `wp_strip_all_tags( $text, $remove_breaks )`.
pub fn wp_strip_all_tags(text: &str, remove_breaks: bool) -> String {
    static SCRIPT_STYLE: Lazy<fancy_like::Re> = Lazy::new(fancy_like::Re::script_style);
    let text = SCRIPT_STYLE.strip(text);
    let mut text = strip_tags(&text);
    if remove_breaks {
        static BREAKS: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").unwrap());
        text = BREAKS.replace_all(&text, " ").into_owned();
    }
    text.trim().to_string()
}

/// Minimal helper for removing `<script>`/`<style>` elements with their contents
/// (`@<(script|style)[^>]*?>.*?</\1>@si`) without backreference support in `regex`.
mod fancy_like {
    pub struct Re;
    impl Re {
        pub fn script_style() -> Re {
            Re
        }
        pub fn strip(&self, s: &str) -> String {
            let lower = s.to_ascii_lowercase();
            let mut out = String::with_capacity(s.len());
            let mut i = 0;
            while i < s.len() {
                let rest = &lower[i..];
                let tag = if rest.starts_with("<script") {
                    Some("script")
                } else if rest.starts_with("<style") {
                    Some("style")
                } else {
                    None
                };
                if let Some(tag) = tag
                    && let Some(gt) = rest.find('>') {
                        let close = format!("</{tag}>");
                        if let Some(end) = rest[gt..].find(&close) {
                            i += gt + end + close.len();
                            continue;
                        }
                    }
                let ch = s[i..].chars().next().unwrap_or(' ');
                out.push(ch);
                i += ch.len_utf8();
            }
            out
        }
    }
}

static OCTET: Lazy<Regex> = Lazy::new(|| Regex::new(r"%([a-fA-F0-9][a-fA-F0-9])").unwrap());
static OCTET_MARK: Lazy<Regex> = Lazy::new(|| Regex::new(r"---([a-fA-F0-9][a-fA-F0-9])---").unwrap());
static ENTITY: Lazy<Regex> = Lazy::new(|| Regex::new(r"&.+?;").unwrap());
static WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static DASHES: Lazy<Regex> = Lazy::new(|| Regex::new(r"-+").unwrap());

const STRIP_SAVE: &[&str] = &[
    "%c2%ad", "%c2%a1", "%c2%bf", "%c2%ab", "%c2%bb", "%e2%80%b9", "%e2%80%ba", "%e2%80%98", "%e2%80%99",
    "%e2%80%9c", "%e2%80%9d", "%e2%80%9a", "%e2%80%9b", "%e2%80%9e", "%e2%80%9f", "%e2%80%a2", "%c2%a9",
    "%c2%ae", "%c2%b0", "%e2%80%a6", "%e2%84%a2", "%c2%b4", "%cb%8a", "%cc%81", "%cd%81", "%cc%80", "%cc%84",
    "%cc%8c", "%e2%80%8b", "%e2%80%8c", "%e2%80%8d", "%e2%80%8e", "%e2%80%8f", "%e2%80%aa", "%e2%80%ab",
    "%e2%80%ac", "%e2%80%ad", "%e2%80%ae", "%ef%bb%bf", "%ef%bf%bc",
];
const DASH_SAVE: &[&str] = &[
    "%e2%80%80", "%e2%80%81", "%e2%80%82", "%e2%80%83", "%e2%80%84", "%e2%80%85", "%e2%80%86", "%e2%80%87",
    "%e2%80%88", "%e2%80%89", "%e2%80%8a", "%e2%80%a8", "%e2%80%a9", "%e2%80%af",
];

/// `sanitize_title_with_dashes( $title, $raw_title, $context )`.
pub fn sanitize_title_with_dashes(title: &str, context: &str) -> String {
    let mut title = strip_tags(title);
    title = OCTET.replace_all(&title, "---$1---").into_owned();
    title = title.replace('%', "");
    title = OCTET_MARK.replace_all(&title, "%$1").into_owned();
    // Rust strings are always valid UTF-8 (wp_is_valid_utf8).
    title = title.to_lowercase();
    title = utf8_uri_encode(&title, 200, false);
    title = title.to_ascii_lowercase();
    if context == "save" {
        for s in ["%c2%a0", "%e2%80%91", "%e2%80%93", "%e2%80%94"] {
            title = title.replace(s, "-");
        }
        for s in ["&nbsp;", "&#8209;", "&#160;", "&ndash;", "&#8211;", "&mdash;", "&#8212;"] {
            title = title.replace(s, "-");
        }
        title = title.replace('/', "-");
        for s in STRIP_SAVE {
            title = title.replace(s, "");
        }
        for s in DASH_SAVE {
            title = title.replace(s, "-");
        }
        title = title.replace("%c3%97", "x");
    }
    title = ENTITY.replace_all(&title, "").into_owned();
    title = title.replace('.', "-");
    title = title
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '%' | ' ' | '_' | '-'))
        .collect();
    title = WS.replace_all(&title, "-").into_owned();
    title = DASHES.replace_all(&title, "-").into_owned();
    title.trim_matches('-').to_string()
}

/// `sanitize_title( $title, $fallback_title, $context )` — applies the `sanitize_title`
/// filter (whose default callback is `sanitize_title_with_dashes`, registered by
/// `post_types::register`). When no callback is registered at all (offline unit
/// tests), `sanitize_title_with_dashes` is applied directly.
pub fn sanitize_title(ctx: &Ctx, title: &str, fallback: &str, context: &str) -> String {
    let raw = title.to_string();
    let mut t = if context == "save" { remove_accents(title) } else { title.to_string() };
    if has_filter(ctx, "sanitize_title") {
        let v = apply_filters(ctx, "sanitize_title", Value::String(t), &[json!(raw), json!(context)]);
        t = match v {
            Value::String(s) => s,
            Value::Bool(false) | Value::Null => String::new(),
            other => rf_core::php::to_php_string(&other),
        };
    } else {
        t = sanitize_title_with_dashes(&t, context);
    }
    if t.is_empty() { fallback.to_string() } else { t }
}

/// `sanitize_title_for_query( $title )`.
pub fn sanitize_title_for_query(ctx: &Ctx, title: &str) -> String {
    sanitize_title(ctx, title, "", "query")
}

/// `htmlspecialchars( $s, ENT_QUOTES )` with double encoding (PHP default) — `esc_textarea` core.
pub fn htmlspecialchars(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#039;"),
            _ => o.push(c),
        }
    }
    o
}

/// `esc_textarea( $text )`.
pub fn esc_textarea(ctx: &Ctx, text: &str) -> String {
    let safe = htmlspecialchars(text);
    apply_filters_str(ctx, "esc_textarea", safe, &[json!(text)])
}

/// `esc_attr( $text )` (with the `attribute_escape` filter).
pub fn esc_attr(ctx: &Ctx, text: &str) -> String {
    let safe = rf_core::escape::esc_attr(text);
    apply_filters_str(ctx, "attribute_escape", safe, &[json!(text)])
}

/// `esc_js( $text )`.
pub fn esc_js(ctx: &Ctx, text: &str) -> String {
    static APOS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#(?:x0*27|0*39);?").unwrap());
    // _wp_specialchars( ENT_COMPAT ): & < > " (no double encoding of valid entities).
    let sc = rf_core::escape::specialchars(text).replace("&#039;", "'");
    let sc = APOS.replace_all(&stripslashes(&sc), "'").into_owned();
    let sc = sc.replace('\r', "");
    let sc = addslashes(&sc).replace('\n', "\\n");
    apply_filters_str(ctx, "js_escape", sc, &[json!(text)])
}

/// PHP `stripslashes()`.
pub fn stripslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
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

/// PHP `addslashes()`.
pub fn addslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\'' | '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\0"),
            _ => out.push(c),
        }
    }
    out
}

const ALLOWED_PROTOCOLS: &[&str] = &[
    "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp", "feed", "telnet",
    "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
];

/// Conservative local port of `esc_url( $url, null, $context )` (`display` or `db`).
/// Handles the common cases exactly (allowed characters, protocol check, `&` → `&#038;`
/// in display context); rf-formatting holds the canonical implementation.
pub fn esc_url_local(url: &str, context: &str) -> String {
    static BAD: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)[^a-z0-9\-~+_.?#=!&;,/:%@$|*'()\[\]\x{80}-\x{10FFFF}]").unwrap());
    if url.is_empty() {
        return String::new();
    }
    let mut url = url.replace(' ', "%20");
    url = BAD.replace_all(&url, "").into_owned();
    if url.is_empty() {
        return url;
    }
    if url.to_ascii_lowercase().contains("mailto:") {
        // keep as is
    } else {
        url = url.replace(";//", "://");
    }
    let has_proto = url.contains(':');
    let first = url.chars().next().unwrap_or(' ');
    if !has_proto && !matches!(first, '/' | '#' | '?') && !url.ends_with(".php") {
        static HOSTLIKE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z0-9-]+?\.php").unwrap());
        if !HOSTLIKE.is_match(&url) {
            url = format!("http://{url}");
        }
    }
    if context == "display" {
        url = url.replace("&amp;", "&#038;").replace('&', "&#038;").replace("&#038;#038;", "&#038;");
        url = url.replace('\'', "&#039;");
    }
    if let Some(colon) = url.find(':') {
        let scheme = &url[..colon];
        if !scheme.contains('/') && !scheme.contains('?') && !scheme.contains('#') {
            let s = scheme.to_ascii_lowercase();
            if !ALLOWED_PROTOCOLS.contains(&s.as_str()) {
                return String::new();
            }
        }
    }
    url
}

/// `sanitize_trackback_urls( $to_ping )`.
pub fn sanitize_trackback_urls(ctx: &Ctx, to_ping: &str) -> String {
    static HTTP: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^https?://.").unwrap());
    let urls: Vec<String> = to_ping
        .trim()
        .split(['\r', '\n', '\t', ' '])
        .filter(|s| !s.is_empty() && HTTP.is_match(s))
        .map(|u| esc_url_local(u, "db"))
        .collect();
    let joined = urls.join("\n");
    apply_filters_str(ctx, "sanitize_trackback_urls", joined, &[json!(to_ping)])
}

/// `convert_invalid_entities( $content )`: Windows-1252 numeric entities (`&#128;` ..
/// `&#159;`) become their Unicode equivalents.
pub fn convert_invalid_entities(content: &str) -> String {
    const MAP: [(&str, &str); 32] = [
        ("&#128;", "&#8364;"), ("&#129;", ""), ("&#130;", "&#8218;"), ("&#131;", "&#402;"),
        ("&#132;", "&#8222;"), ("&#133;", "&#8230;"), ("&#134;", "&#8224;"), ("&#135;", "&#8225;"),
        ("&#136;", "&#710;"), ("&#137;", "&#8240;"), ("&#138;", "&#352;"), ("&#139;", "&#8249;"),
        ("&#140;", "&#338;"), ("&#141;", ""), ("&#142;", "&#381;"), ("&#143;", ""),
        ("&#144;", ""), ("&#145;", "&#8216;"), ("&#146;", "&#8217;"), ("&#147;", "&#8220;"),
        ("&#148;", "&#8221;"), ("&#149;", "&#8226;"), ("&#150;", "&#8211;"), ("&#151;", "&#8212;"),
        ("&#152;", "&#732;"), ("&#153;", "&#8482;"), ("&#154;", "&#353;"), ("&#155;", "&#8250;"),
        ("&#156;", "&#339;"), ("&#157;", ""), ("&#158;", "&#382;"), ("&#159;", "&#376;"),
    ];
    if !content.contains("&#1") {
        return content.to_string();
    }
    // strtr(): one left-to-right pass; all keys have the same length and no replacement
    // can form a new key, so sequential replacement is equivalent.
    let mut s = content.to_string();
    for (k, v) in MAP {
        if s.contains(k) {
            s = s.replace(k, v);
        }
    }
    s
}

/// `wp_parse_id_list( $input_list )`: comma/space separated or array → unique absints.
pub fn wp_parse_id_list(v: &Value) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for item in wp_parse_list(v) {
        let n = rf_core::php::absint(&item);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// `wp_parse_list( $input_list )`: splits strings on `[\s,]+`; arrays returned as is.
pub fn wp_parse_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        Value::Null | Value::Bool(false) => Vec::new(),
        other => {
            let s = rf_core::php::to_php_string(other);
            static SPLIT: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\s,]+").unwrap());
            SPLIT.split(&s).filter(|p| !p.is_empty()).map(|p| Value::String(p.to_string())).collect()
        }
    }
}

/// `wp_basename( $path, $suffix )`.
pub fn wp_basename(path: &str) -> String {
    let p = path.replace("%2F", "/").replace("%5C", "\\");
    let p = p.trim_end_matches(['/', '\\']);
    let base = p.rsplit(['/', '\\']).next().unwrap_or("");
    base.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(sanitize_title_with_dashes("Hello World!", "save"), "hello-world");
        assert_eq!(sanitize_title_with_dashes("  Ça va?  très bien", "save"), "%c3%a7a-va-tres-bien".replace("tres", "tr%c3%a8s"));
        assert_eq!(sanitize_title_with_dashes(&remove_accents("Ça va? très bien"), "save"), "ca-va-tres-bien");
        assert_eq!(sanitize_title_with_dashes("<b>Bold</b> &amp; Co.", "save"), "bold-co");
        assert_eq!(sanitize_title_with_dashes("100% sure", "save"), "100-sure");
        assert_eq!(sanitize_title_with_dashes("a – b — c", "save"), "a-b-c");
        assert_eq!(sanitize_key_raw("Hello World_-9!"), "helloworld_-9");
    }

    #[test]
    fn utf8_encode() {
        assert_eq!(utf8_uri_encode("日本", 0, false), "%e6%97%a5%e6%9c%ac");
        assert_eq!(utf8_uri_encode("日本", 4, false), "");
        assert_eq!(utf8_uri_encode("日本", 9, false), "%e6%97%a5");
        assert_eq!(utf8_uri_encode("日本", 17, false), "%e6%97%a5");
    }

    #[test]
    fn strip() {
        assert_eq!(strip_tags("a <b class=\"x>y\">bold</b> c < d <!-- x --> e"), "a bold c < d  e");
        assert_eq!(wp_strip_all_tags("<script>alert(1)</script> hi <p>there</p> ", false), "hi there");
    }
}
