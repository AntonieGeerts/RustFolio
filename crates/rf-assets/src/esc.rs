//! Escaping helpers needed by the script loader. rf-formatting owns the canonical
//! implementations, but wave-1 crates may only depend on rf-core, so the subset used here is
//! ported locally (`esc_url`, `esc_url_raw`, `esc_js`, `wp_make_link_relative`,
//! `wp_strip_all_tags`).

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters_str, has_filter};
use rf_core::{Ctx, json};

pub use rf_core::escape::{esc_attr, esc_html};

/// `wp_allowed_protocols()` (without the `kses_allowed_protocols` filter).
pub const ALLOWED_PROTOCOLS: &[&str] = &[
    "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp",
    "feed", "telnet", "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
];

fn allowed_url_char(c: char) -> bool {
    if !c.is_ascii() {
        return true;
    }
    c.is_ascii_alphanumeric() || "-~+_.?#=!&;,/:%@$|*'()[]".contains(c)
}

/// `_deep_replace( $search, $subject )`.
pub fn deep_replace(search: &[&str], subject: &str) -> String {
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

static ENTITY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^&(?:[A-Za-z][A-Za-z0-9]{0,31}|#[0-9]{1,7}|#[xX][0-9A-Fa-f]{1,6});").unwrap()
});

/// Simplified `wp_kses_normalize_entities()`: a bare `&` becomes `&amp;`; well-formed
/// named/numeric entities are kept.
pub fn normalize_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut i = 0;
    while let Some(off) = s[i..].find('&') {
        out.push_str(&s[i..i + off]);
        let rest = &s[i + off..];
        if let Some(m) = ENTITY_RE.find(rest) {
            out.push_str(m.as_str());
            i += off + m.end();
        } else {
            out.push_str("&amp;");
            i += off + 1;
        }
    }
    out.push_str(&s[i..]);
    out
}

fn bad_protocol(url: &str, protocols: Option<&[&str]>) -> bool {
    // wp_kses_bad_protocol_once(): split at the first ':' (or its entity forms).
    static SPLIT: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i):|&#0*58;|&#x0*3a;|&colon;").unwrap());
    if let Some(m) = SPLIT.find(url) {
        let before = &url[..m.start()];
        if before.contains('/') {
            return false;
        }
        let scheme: String = before
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '\0')
            .collect::<String>()
            .to_lowercase();
        return !protocols.unwrap_or(ALLOWED_PROTOCOLS).contains(&scheme.as_str());
    }
    false
}

fn esc_url_ctx(ctx: Option<&Ctx>, url: &str, display: bool) -> String {
    esc_url_full(ctx, url, display, None)
}

fn esc_url_full(ctx: Option<&Ctx>, url: &str, display: bool, protocols: Option<&[&str]>) -> String {
    let original = url;
    if url.is_empty() {
        return String::new();
    }
    let url = url
        .trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
        .replace(' ', "%20");
    let mut url: String = url.chars().filter(|c| allowed_url_char(*c)).collect();
    if url.is_empty() {
        return url;
    }
    if !url.to_ascii_lowercase().starts_with("mailto:") {
        url = deep_replace(&["%0d", "%0a", "%0D", "%0A"], &url);
    }
    url = url.replace(";//", "://");
    if !url.contains(':') && !url.starts_with(['/', '#', '?']) && !php_file_prefix(&url) {
        url = format!("http://{url}");
    }
    if display {
        url = normalize_entities(&url);
        url = url.replace("&amp;", "&#038;");
        url = url.replace('\'', "&#039;");
    }
    if url.contains('[') || url.contains(']') {
        let front_len = authority_end(&url);
        let (front, end) = url.split_at(front_len);
        url = format!("{front}{}", end.replace('[', "%5B").replace(']', "%5D"));
    }
    if !url.starts_with('/') && bad_protocol(&url, protocols) {
        return String::new();
    }
    match ctx {
        Some(ctx) if has_filter(ctx, "clean_url") => apply_filters_str(
            ctx,
            "clean_url",
            url,
            &[
                json!(original),
                json!(if display { "display" } else { "db" }),
            ],
        ),
        _ => url,
    }
}

fn php_file_prefix(url: &str) -> bool {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+?\.php").unwrap());
    RE.is_match(url)
}

fn authority_end(url: &str) -> usize {
    let start = if let Some(i) = url.find("://") {
        i + 3
    } else if url.starts_with("//") {
        2
    } else {
        return 0;
    };
    url[start..]
        .find(['/', '?', '#'])
        .map(|j| start + j)
        .unwrap_or(url.len())
}

/// `esc_url( $url )` (display context) including the `clean_url` filter.
pub fn esc_url(ctx: &Ctx, url: &str) -> String {
    esc_url_ctx(Some(ctx), url, true)
}

/// `esc_url( $url, $protocols )` (display context) including the `clean_url` filter.
pub fn esc_url_protocols(ctx: &Ctx, url: &str, protocols: &[&str]) -> String {
    esc_url_full(Some(ctx), url, true, Some(protocols))
}

/// `esc_url_raw( $url )` / `sanitize_url()` (db context).
pub fn esc_url_raw(ctx: &Ctx, url: &str) -> String {
    esc_url_ctx(Some(ctx), url, false)
}

/// `esc_url()` without filters (pure function, for tests and contexts without a request).
pub fn esc_url_pure(url: &str) -> String {
    esc_url_ctx(None, url, true)
}

/// `esc_js( $text )` (without the `js_escape` filter).
pub fn esc_js(text: &str) -> String {
    // _wp_specialchars( ENT_COMPAT ): & < > " (single quotes untouched), no double encoding.
    let mut s = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or('\0');
        match c {
            '&' => {
                if let Some(m) = ENTITY_RE.find(rest) {
                    s.push_str(m.as_str());
                    i += m.end();
                    continue;
                }
                s.push_str("&amp;");
            }
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            _ => s.push(c),
        }
        i += c.len_utf8();
    }
    static APOS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#(?:x0*27|0*39);?").unwrap());
    let s = stripslashes(&s);
    let s = APOS.replace_all(&s, "'").into_owned();
    let s = s.replace('\r', "");
    addslashes(&s).replace('\n', "\\n")
}

fn stripslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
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

fn addslashes(s: &str) -> String {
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

/// `wp_make_link_relative( $link )`.
pub fn wp_make_link_relative(link: &str) -> String {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?is)^(https?:)?//[^/]+(/?.*)").unwrap());
    RE.replace(link, "$2").into_owned()
}

/// `wp_strip_all_tags( $text, $remove_breaks )`.
pub fn wp_strip_all_tags(text: &str, remove_breaks: bool) -> String {
    static SCRIPTS: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?is)<(script|style)[^>]*?>.*?</(?:script|style)>").unwrap());
    static TAGS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
    static BREAKS: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").unwrap());
    let t = SCRIPTS.replace_all(text, "");
    let t = TAGS.replace_all(&t, "");
    let t = if remove_breaks {
        BREAKS.replace_all(&t, " ").into_owned()
    } else {
        t.into_owned()
    };
    t.trim().to_string()
}

/// PHP `rawurlencode()`.
pub fn rawurlencode(s: &str) -> String {
    rf_core::util::rawurlencode(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn esc_url_display() {
        assert_eq!(
            esc_url_pure("http://x/a.js?a=1&b=2"),
            "http://x/a.js?a=1&#038;b=2"
        );
        assert_eq!(esc_url_pure("javascript:alert(1)"), "");
        assert_eq!(esc_url_pure("example.com/a b"), "http://example.com/a%20b");
        assert_eq!(
            esc_url_pure("/wp-admin/load-styles.php?c=0&dir=ltr&load%5Bchunk_0%5D=a,b"),
            "/wp-admin/load-styles.php?c=0&#038;dir=ltr&#038;load%5Bchunk_0%5D=a,b"
        );
        assert_eq!(esc_url_pure("http://a/?x[]=1"), "http://a/?x%5B%5D=1");
        assert_eq!(
            esc_url_pure("http://a/?q=&amp;'"),
            "http://a/?q=&#038;&#039;"
        );
    }
    #[test]
    fn js() {
        assert_eq!(esc_js("en_US"), "en_US");
        assert_eq!(esc_js("a'b\"c\n"), "a\\'b&quot;c\\n");
    }
    #[test]
    fn relative() {
        assert_eq!(
            wp_make_link_relative("http://example.com/wp-includes/x.png"),
            "/wp-includes/x.png"
        );
        assert_eq!(wp_make_link_relative("//example.com"), "");
    }
}
