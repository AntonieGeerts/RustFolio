//! Escaping: `esc_html()`, `esc_attr()`, `esc_textarea()`, `esc_js()`, `esc_xml()`,
//! `esc_url()`/`esc_url_raw()`/`sanitize_url()`, `_wp_specialchars()`,
//! `wp_specialchars_decode()`, `wp_check_invalid_utf8()`, `tag_escape()`,
//! `format_for_editor()`, `format_to_edit()`, `htmlentities2()` and `wp_allowed_protocols()`.

use crate::kses::{wp_kses_bad_protocol, wp_kses_normalize_entities};
use crate::phpfn::{self, DocType, Quotes, htmlspecialchars};
use crate::preg;
use crate::{lazy_re, util};
use rf_core::hooks::{apply_filters, apply_filters_str, has_filter};
use rf_core::{Ctx, json};

/// The default `wp_allowed_protocols()` list.
pub const DEFAULT_ALLOWED_PROTOCOLS: [&str; 22] = [
    "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp",
    "feed", "telnet", "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
];

/// `wp_allowed_protocols()` (filter `kses_allowed_protocols`).
pub fn wp_allowed_protocols(ctx: &Ctx) -> Vec<String> {
    let base: Vec<String> = DEFAULT_ALLOWED_PROTOCOLS
        .iter()
        .map(|s| s.to_string())
        .collect();
    if !has_filter(ctx, "kses_allowed_protocols") {
        return base;
    }
    let v = apply_filters(
        ctx,
        "kses_allowed_protocols",
        util::string_list_value(&base),
        &[],
    );
    let mut out: Vec<String> = Vec::new();
    for p in util::value_to_string_list(&v) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The `$quote_style` argument of `_wp_specialchars()` / `wp_specialchars_decode()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteStyle {
    /// `ENT_NOQUOTES` (also any "empty" value)
    NoQuotes,
    /// `ENT_COMPAT`
    Compat,
    /// `ENT_QUOTES`
    Quotes,
    /// `'single'` (back-compat: `'` → `&#039;` only)
    Single,
    /// `'double'` (= `ENT_COMPAT`)
    Double,
    /// `ENT_XML1` (treated as `ENT_QUOTES | ENT_XML1`)
    Xml1,
}

/// `_wp_specialchars( $text, $quote_style, false, $double_encode )` (UTF-8 charset).
pub fn _wp_specialchars(text: &str, quote_style: QuoteStyle, double_encode: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    if !text
        .bytes()
        .any(|c| matches!(c, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return text.to_string();
    }
    let (quotes, doctype) = match quote_style {
        QuoteStyle::NoQuotes | QuoteStyle::Single => (Quotes::None, DocType::Html401),
        QuoteStyle::Compat | QuoteStyle::Double => (Quotes::Double, DocType::Html401),
        QuoteStyle::Quotes => (Quotes::Both, DocType::Html401),
        QuoteStyle::Xml1 => (Quotes::Both, DocType::Xml1),
    };
    let mut text = text.to_string();
    if !double_encode {
        text = wp_kses_normalize_entities(
            &text,
            if doctype == DocType::Xml1 {
                "xml"
            } else {
                "html"
            },
        );
    }
    let mut text = htmlspecialchars(&text, quotes, doctype, double_encode);
    if quote_style == QuoteStyle::Single {
        text = text.replace('\'', "&#039;");
    }
    text
}

lazy_re!(RE_D_39, r"&#0*39;");
lazy_re!(RE_D_X27, r"(?i)&#x0*27;");
lazy_re!(RE_D_34, r"&#0*34;");
lazy_re!(RE_D_X22, r"(?i)&#x0*22;");
lazy_re!(RE_D_60, r"&#0*60;");
lazy_re!(RE_D_62, r"&#0*62;");
lazy_re!(RE_D_38, r"&#0*38;");
lazy_re!(RE_D_X26, r"(?i)&#x0*26;");

/// `wp_specialchars_decode( $text, $quote_style )`.
pub fn wp_specialchars_decode(text: &str, quote_style: QuoteStyle) -> String {
    if text.is_empty() {
        return String::new();
    }
    if !text.contains('&') {
        return text.to_string();
    }
    let single: [(&str, &str); 2] = [("&#039;", "'"), ("&#x27;", "'")];
    let double: [(&str, &str); 3] = [("&quot;", "\""), ("&#034;", "\""), ("&#x22;", "\"")];
    let others: [(&str, &str); 7] = [
        ("&lt;", "<"),
        ("&#060;", "<"),
        ("&gt;", ">"),
        ("&#062;", ">"),
        ("&amp;", "&"),
        ("&#038;", "&"),
        ("&#x26;", "&"),
    ];
    let (use_single, use_double) = match quote_style {
        QuoteStyle::Quotes | QuoteStyle::Xml1 => (true, true),
        QuoteStyle::Compat | QuoteStyle::Double => (false, true),
        QuoteStyle::Single => (true, false),
        QuoteStyle::NoQuotes => (false, false),
    };
    let mut t = text.to_string();
    if use_single {
        t = preg::replace(&RE_D_39, &t, "&#039;");
        t = preg::replace(&RE_D_X27, &t, "&#x27;");
    }
    if use_double {
        t = preg::replace(&RE_D_34, &t, "&#034;");
        t = preg::replace(&RE_D_X22, &t, "&#x22;");
    }
    t = preg::replace(&RE_D_60, &t, "&#060;");
    t = preg::replace(&RE_D_62, &t, "&#062;");
    t = preg::replace(&RE_D_38, &t, "&#038;");
    t = preg::replace(&RE_D_X26, &t, "&#x26;");
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    if use_single {
        pairs.extend_from_slice(&single);
    }
    if use_double {
        pairs.extend_from_slice(&double);
    }
    pairs.extend_from_slice(&others);
    phpfn::strtr(&t, &pairs)
}

/// `wp_check_invalid_utf8( $text, $strip )` for Rust strings, which are always valid
/// UTF-8: returns the text unchanged.
pub fn wp_check_invalid_utf8(text: &str, _strip: bool) -> String {
    text.to_string()
}

/// `wp_check_invalid_utf8()` on raw bytes: valid UTF-8 is returned as-is; invalid input
/// returns `""`, or with `strip` the scrubbed text (`wp_scrub_utf8()`: each maximal
/// invalid subpart becomes U+FFFD).
pub fn wp_check_invalid_utf8_bytes(bytes: &[u8], strip: bool) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) if strip => String::from_utf8_lossy(bytes).into_owned(),
        Err(_) => String::new(),
    }
}

/// `esc_html( $text )` (filter `esc_html`).
pub fn esc_html(ctx: &Ctx, text: &str) -> String {
    let safe = _wp_specialchars(text, QuoteStyle::Quotes, false);
    apply_filters_str(ctx, "esc_html", safe, &[json!(text)])
}

/// `esc_attr( $text )` (filter `attribute_escape`).
pub fn esc_attr(ctx: &Ctx, text: &str) -> String {
    let safe = _wp_specialchars(text, QuoteStyle::Quotes, false);
    apply_filters_str(ctx, "attribute_escape", safe, &[json!(text)])
}

/// `esc_html()` without filters (pure).
pub fn esc_html_raw(text: &str) -> String {
    _wp_specialchars(text, QuoteStyle::Quotes, false)
}

/// `esc_textarea( $text )` (filter `esc_textarea`).
pub fn esc_textarea(ctx: &Ctx, text: &str) -> String {
    let safe = htmlspecialchars(text, Quotes::Both, DocType::Html401, true);
    apply_filters_str(ctx, "esc_textarea", safe, &[json!(text)])
}

lazy_re!(RE_JS_APOS, r"(?i)&#(?:x0*27|0*39);?");

/// `esc_js( $text )` (filter `js_escape`).
pub fn esc_js(ctx: &Ctx, text: &str) -> String {
    let safe = _wp_specialchars(text, QuoteStyle::Compat, false);
    // '/&#(x)?0*(?(1)27|39);?/i' — conditional on the `x` group.
    let safe = preg::replace(&RE_JS_APOS, &phpfn::stripslashes(&safe), "'");
    let safe = safe.replace('\r', "");
    let safe = phpfn::addslashes(&safe).replace('\n', "\\n");
    apply_filters_str(ctx, "js_escape", safe, &[json!(text)])
}

/// `esc_xml( $text )` (filter `esc_xml`): escapes everything outside CDATA sections.
pub fn esc_xml(ctx: &Ctx, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // Emulates the regex: (?=.*?CDATA)(.*?)(CDATA) | (.*) with /s.
    let mut rest = text;
    loop {
        match rest.find("<![CDATA[") {
            Some(start) => match rest[start + 9..].find("]]>") {
                Some(end_rel) => {
                    let end = start + 9 + end_rel + 3;
                    out.push_str(&_wp_specialchars(&rest[..start], QuoteStyle::Xml1, false));
                    out.push_str(&rest[start..end]);
                    rest = &rest[end..];
                }
                None => {
                    // No complete CDATA section ahead: the remainder is non-CDATA.
                    out.push_str(&_wp_specialchars(rest, QuoteStyle::Xml1, false));
                    break;
                }
            },
            None => {
                out.push_str(&_wp_specialchars(rest, QuoteStyle::Xml1, false));
                break;
            }
        }
        if rest.is_empty() {
            break;
        }
    }
    apply_filters_str(ctx, "esc_xml", out, &[json!(text)])
}

/// `tag_escape( $tag_name )` (filter `tag_escape`).
pub fn tag_escape(ctx: &Ctx, tag_name: &str) -> String {
    let safe: String = tag_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
        .collect::<String>()
        .to_ascii_lowercase();
    apply_filters_str(ctx, "tag_escape", safe, &[json!(tag_name)])
}

/// `_deep_replace( $search, $subject )`.
pub fn _deep_replace(search: &[&str], subject: &str) -> String {
    let mut s = subject.to_string();
    loop {
        let mut count = 0;
        for needle in search {
            if !needle.is_empty() {
                let n = s.matches(needle).count();
                if n > 0 {
                    count += n;
                    s = s.replace(needle, "");
                }
            }
        }
        if count == 0 {
            return s;
        }
    }
}

fn esc_url_allowed_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric()
        || c >= 0x80
        || matches!(
            c,
            b'-' | b'~'
                | b'+'
                | b'_'
                | b'.'
                | b'?'
                | b'#'
                | b'='
                | b'!'
                | b'&'
                | b';'
                | b','
                | b'/'
                | b':'
                | b'%'
                | b'@'
                | b'$'
                | b'|'
                | b'*'
                | b'\''
                | b'('
                | b')'
                | b'['
                | b']'
        )
}

lazy_re!(RE_PHP_FILE, r"(?i)^[a-z0-9-]+?\.php");

/// `esc_url( $url, $protocols, $_context )`. `protocols = None` uses
/// [`wp_allowed_protocols`]; `context` is `"display"` or `"db"`. Filter `clean_url`.
pub fn esc_url_ex(ctx: &Ctx, url: &str, protocols: Option<&[&str]>, context: &str) -> String {
    let original = url;
    if url.is_empty() {
        return String::new();
    }
    let u = phpfn::ltrim_chars(url, phpfn::TRIM_DEFAULT).replace(' ', "%20");
    let u: Vec<u8> = u.bytes().filter(|&c| esc_url_allowed_byte(c)).collect();
    let mut url = preg::to_string(u);
    if url.is_empty() {
        return url;
    }
    if !url
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("mailto:"))
    {
        url = _deep_replace(&["%0d", "%0a", "%0D", "%0A"], &url);
    }
    url = url.replace(";//", "://");
    let first = url.as_bytes().first().copied().unwrap_or(0);
    if !url.contains(':')
        && !matches!(first, b'/' | b'#' | b'?')
        && !RE_PHP_FILE.is_match(url.as_bytes())
    {
        let scheme = if protocols
            .and_then(|p| p.first())
            .is_some_and(|p| *p == "https")
        {
            "https://"
        } else {
            "http://"
        };
        url = format!("{scheme}{url}");
    }
    if context == "display" {
        url = wp_kses_normalize_entities(&url, "html");
        url = url.replace("&amp;", "&#038;");
        url = url.replace('\'', "&#039;");
    }
    if url.contains('[') || url.contains(']') {
        let parsed = crate::url::wp_parse_url(&url).unwrap_or_default();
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
        if let Some(p) = &parsed.pass {
            front.push(':');
            front.push_str(p);
        }
        if parsed.user.is_some() || parsed.pass.is_some() {
            front.push('@');
        }
        if let Some(h) = &parsed.host {
            front.push_str(h);
        }
        if let Some(p) = parsed.port {
            front.push_str(&format!(":{p}"));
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
    let good = if url.starts_with('/') {
        url
    } else {
        let owned: Vec<String>;
        let list: Vec<&str> = match protocols {
            Some(p) => p.to_vec(),
            None => {
                owned = wp_allowed_protocols(ctx);
                owned.iter().map(String::as_str).collect()
            }
        };
        let good = wp_kses_bad_protocol(&url, &list);
        if !good.eq_ignore_ascii_case(&url) {
            return String::new();
        }
        good
    };
    apply_filters_str(ctx, "clean_url", good, &[json!(original), json!(context)])
}

/// `esc_url( $url )` for display.
pub fn esc_url(ctx: &Ctx, url: &str) -> String {
    esc_url_ex(ctx, url, None, "display")
}

/// `esc_url( $url, $protocols )` for display with an explicit protocol list.
pub fn esc_url_protocols(ctx: &Ctx, url: &str, protocols: &[&str]) -> String {
    esc_url_ex(ctx, url, Some(protocols), "display")
}

/// `sanitize_url( $url, $protocols )` (= `esc_url( $url, $protocols, 'db' )`).
pub fn sanitize_url(ctx: &Ctx, url: &str, protocols: Option<&[&str]>) -> String {
    esc_url_ex(ctx, url, protocols, "db")
}

/// `esc_url_raw( $url, $protocols )`.
pub fn esc_url_raw(ctx: &Ctx, url: &str, protocols: Option<&[&str]>) -> String {
    sanitize_url(ctx, url, protocols)
}

/// `format_for_editor( $text, $default_editor )` (filter `format_for_editor`).
pub fn format_for_editor(ctx: &Ctx, text: &str, default_editor: Option<&str>) -> String {
    let t = if !text.is_empty() && text != "0" {
        htmlspecialchars(text, Quotes::None, DocType::Html401, true)
    } else {
        text.to_string()
    };
    apply_filters_str(ctx, "format_for_editor", t, &[json!(default_editor)])
}

/// `format_to_edit( $content, $rich_text )` (filter `format_to_edit`).
pub fn format_to_edit(ctx: &Ctx, content: &str, rich_text: bool) -> String {
    let c = apply_filters_str(ctx, "format_to_edit", content, &[]);
    if !rich_text { esc_textarea(ctx, &c) } else { c }
}

/// `htmlentities2( $text )`: converts characters to HTML entities without double-encoding
/// `&` that already starts an entity.
pub fn htmlentities2(text: &str) -> String {
    use once_cell::sync::Lazy;
    static TABLE: Lazy<phpfn::StrTr> = Lazy::new(|| {
        let mut pairs: Vec<(String, String)> = Vec::new();
        for name in crate::data::html401_data::HTML401_ENTITY_NAMES {
            if *name == "amp" {
                continue;
            }
            if let Some(ch) = crate::entities::decode_named_html5(name) {
                pairs.push((ch.to_string(), format!("&{name};")));
            }
        }
        pairs.push(("'".to_string(), "&#039;".to_string()));
        phpfn::StrTr::new(pairs)
    });
    let t = TABLE.apply(text);
    // '/&(?![A-Za-z]{0,4}\w{2,3};|#[0-9]{2,3};)/' → '&amp;'
    let b = t.as_bytes();
    let mut out = String::with_capacity(t.len());
    let mut last = 0;
    for (i, &c) in b.iter().enumerate() {
        if c != b'&' {
            continue;
        }
        let rest = &b[i + 1..];
        let named = {
            // [A-Za-z]{0,4}\w{2,3}; — total 2..7 word chars where the leading ones are letters
            let mut ok = false;
            for alpha in 0..=4usize {
                if rest.len() < alpha || !rest[..alpha].iter().all(|c| c.is_ascii_alphabetic()) {
                    break;
                }
                for w in 2..=3usize {
                    if rest.len() > alpha + w
                        && rest[alpha..alpha + w].iter().all(|&c| phpfn::is_word(c))
                        && rest[alpha + w] == b';'
                    {
                        ok = true;
                    }
                }
            }
            ok
        };
        let numeric = rest.first() == Some(&b'#') && {
            let d = rest[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            (2..=3).contains(&d.min(3)) && d >= 2 && {
                // #[0-9]{2,3}; — exactly 2 or 3 digits then ';'
                (d == 2 || d == 3) && rest.get(1 + d) == Some(&b';')
            }
        };
        if !named && !numeric {
            out.push_str(&t[last..i]);
            out.push_str("&amp;");
            last = i + 1;
        }
    }
    out.push_str(&t[last..]);
    out
}

/// `wp_slash()` — RustFolio request data is never slashed, so this is the identity
/// (kept for API parity; see ARCHITECTURE.md).
pub fn wp_slash(value: &str) -> String {
    value.to_string()
}

/// `wp_unslash()` — identity in RustFolio (request data is not slashed).
pub fn wp_unslash(value: &str) -> String {
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn specialchars_decode() {
        assert_eq!(
            wp_specialchars_decode(
                "&lt;a&gt; &amp;amp; &#0060; &#x00026; &quot; &#39;",
                QuoteStyle::NoQuotes
            ),
            "<a> &amp; < & &quot; &#39;"
        );
        assert_eq!(
            wp_specialchars_decode("&quot; &#39; &#x27;", QuoteStyle::Quotes),
            "\" ' '"
        );
    }
    #[test]
    fn deep_replace() {
        assert_eq!(_deep_replace(&["%0d", "%0a"], "a%0%0dd0a"), "a0a");
    }
}
