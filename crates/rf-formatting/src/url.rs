//! URL helpers: a port of PHP's `parse_url()`, `wp_parse_url()`, `wp_internal_hosts()`,
//! `wp_is_internal_link()`, `wp_make_link_relative()`, `url_shorten()`,
//! `utf8_uri_encode()`, `wp_basename()`, `links_add_base_url()`, `links_add_target()`,
//! `get_url_in_content()` and `WP_Http::make_absolute_url()`.

use crate::lazy_re;
use crate::preg;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value};

/// The components of a parsed URL (PHP `parse_url()` array).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub pass: Option<String>,
    pub path: Option<String>,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

impl ParsedUrl {
    /// Whether no component is set (an empty PHP array).
    pub fn is_empty(&self) -> bool {
        *self == ParsedUrl::default()
    }
}

/// A `PHP_URL_*` component selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlComponent {
    Scheme,
    Host,
    Port,
    User,
    Pass,
    Path,
    Query,
    Fragment,
}

fn ctrl(b: &[u8]) -> String {
    // php_replace_controlchars_ex(): control characters become '_'
    let v: Vec<u8> = b
        .iter()
        .map(|&c| if c < 0x20 || c == 0x7f { b'_' } else { c })
        .collect();
    preg::to_string(v)
}

fn parse_port_digits(d: &[u8]) -> Option<u16> {
    // ZEND_STRTOL semantics on a <=5 char buffer.
    let s = std::str::from_utf8(d).ok()?;
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let v: i64 = digits.parse().ok()?;
    let v = if neg { -v } else { v };
    if (0..=65535).contains(&v) {
        Some(v as u16)
    } else {
        None
    }
}

/// PHP `parse_url( $url )` (`php_url_parse_ex2`). `None` = `false` (seriously malformed).
pub fn parse_url(url: &str) -> Option<ParsedUrl> {
    let b = url.as_bytes();
    let ue = b.len();
    let mut ret = ParsedUrl::default();
    let mut s = 0usize;
    let colon = b.iter().position(|&c| c == b':');

    enum Next {
        ParsePort(usize),
        ParseHost,
        JustPath,
    }

    let next: Next = match colon {
        Some(e) if e != 0 => {
            // validate scheme
            let mut invalid = false;
            for &c in &b[..e] {
                if !(c.is_ascii_alphanumeric() || c == b'+' || c == b'.' || c == b'-') {
                    invalid = true;
                    break;
                }
            }
            if invalid {
                let q = b.iter().position(|&c| c == b'?');
                if e + 1 < ue && q.is_some_and(|q| e < q) {
                    Next::ParsePort(e)
                } else if s + 1 < ue && b[s] == b'/' && b[s + 1] == b'/' {
                    s += 2;
                    Next::ParseHost
                } else {
                    Next::JustPath
                }
            } else if e + 1 == ue {
                ret.scheme = Some(ctrl(&b[..e]));
                return Some(ret);
            } else if b[e + 1] != b'/' {
                let mut p = e + 1;
                while p < ue && b[p].is_ascii_digit() {
                    p += 1;
                }
                if (p == ue || b[p] == b'/') && (p - e) < 7 {
                    Next::ParsePort(e)
                } else {
                    ret.scheme = Some(ctrl(&b[..e]));
                    s = e + 1;
                    Next::JustPath
                }
            } else {
                ret.scheme = Some(ctrl(&b[..e]));
                if e + 2 < ue && b[e + 2] == b'/' {
                    s = e + 3;
                    let mut nxt = Next::ParseHost;
                    if ret
                        .scheme
                        .as_deref()
                        .is_some_and(|sc| sc.eq_ignore_ascii_case("file"))
                        && e + 3 < ue
                        && b[e + 3] == b'/'
                    {
                        if e + 5 < ue && b[e + 5] == b':' {
                            s = e + 4;
                        }
                        nxt = Next::JustPath;
                    }
                    nxt
                } else {
                    s = e + 1;
                    Next::JustPath
                }
            }
        }
        Some(e) => Next::ParsePort(e),
        None => {
            if s + 1 < ue && b[s] == b'/' && b[s + 1] == b'/' {
                s += 2;
                Next::ParseHost
            } else {
                Next::JustPath
            }
        }
    };

    let next = match next {
        Next::ParsePort(e) => {
            let p = e + 1;
            let mut pp = p;
            while pp < ue && pp - p < 6 && b[pp].is_ascii_digit() {
                pp += 1;
            }
            if pp - p > 0 && pp - p < 6 && (pp == ue || b[pp] == b'/') {
                {
                    let port = parse_port_digits(&b[p..pp])?;
                    ret.port = Some(port);
                    if s + 1 < ue && b[s] == b'/' && b[s + 1] == b'/' {
                        s += 2;
                    }
                    Next::ParseHost
                }
            } else if p == pp && pp == ue {
                return None;
            } else if s + 1 < ue && b[s] == b'/' && b[s + 1] == b'/' {
                s += 2;
                Next::ParseHost
            } else {
                Next::JustPath
            }
        }
        other => other,
    };

    if let Next::ParseHost = next {
        let mut e = ue;
        for c in *b"/?#" {
            if let Some(p) = b[s..e].iter().position(|&x| x == c) {
                e = s + p;
            }
        }
        // login and password
        if let Some(p) = b[s..e].iter().rposition(|&x| x == b'@') {
            let p = s + p;
            if let Some(pp) = b[s..p].iter().position(|&x| x == b':') {
                let pp = s + pp;
                ret.user = Some(ctrl(&b[s..pp]));
                ret.pass = Some(ctrl(&b[pp + 1..p]));
            } else {
                ret.user = Some(ctrl(&b[s..p]));
            }
            s = p + 1;
        }
        // port
        let p = if s < ue && b[s] == b'[' && e > 0 && b[e - 1] == b']' {
            None
        } else if s <= e {
            b[s..e].iter().rposition(|&x| x == b':').map(|i| s + i)
        } else {
            None
        };
        let host_end = match p {
            Some(p) => {
                if ret.port.is_none() || ret.port == Some(0) {
                    let pd = p + 1;
                    if e - pd > 5 {
                        return None;
                    } else if e > pd {
                        {
                            let port = parse_port_digits(&b[pd..e])?;
                            ret.port = Some(port)
                        }
                    }
                }
                p
            }
            None => e,
        };
        if host_end <= s {
            return None;
        }
        ret.host = Some(ctrl(&b[s..host_end]));
        if e == ue {
            return Some(ret);
        }
        s = e;
    }

    // just_path
    let mut e = ue;
    if let Some(p) = b[s..e].iter().position(|&x| x == b'#') {
        let p = s + p + 1;
        ret.fragment = Some(if p < e { ctrl(&b[p..e]) } else { String::new() });
        e = p - 1;
    }
    if let Some(p) = b[s..e].iter().position(|&x| x == b'?') {
        let p = s + p + 1;
        ret.query = Some(if p < e { ctrl(&b[p..e]) } else { String::new() });
        e = p - 1;
    }
    if s < e || s == ue {
        ret.path = Some(ctrl(&b[s..e.max(s)]));
    }
    Some(ret)
}

/// `wp_parse_url( $url )`: `parse_url()` that also handles relative and
/// protocol-relative URLs.
pub fn wp_parse_url(url: &str) -> Option<ParsedUrl> {
    let (to_unset_scheme, to_unset_host, u) = if url.starts_with("//") {
        (true, false, format!("placeholder:{url}"))
    } else if url.starts_with('/') {
        (true, true, format!("placeholder://placeholder{url}"))
    } else {
        (false, false, url.to_string())
    };
    let mut parts = parse_url(&u)?;
    if to_unset_scheme {
        parts.scheme = None;
    }
    if to_unset_host {
        parts.host = None;
    }
    Some(parts)
}

/// `wp_parse_url( $url, $component )`.
pub fn wp_parse_url_component(url: &str, component: UrlComponent) -> Option<String> {
    let p = wp_parse_url(url)?;
    match component {
        UrlComponent::Scheme => p.scheme,
        UrlComponent::Host => p.host,
        UrlComponent::Port => p.port.map(|p| p.to_string()),
        UrlComponent::User => p.user,
        UrlComponent::Pass => p.pass,
        UrlComponent::Path => p.path,
        UrlComponent::Query => p.query,
        UrlComponent::Fragment => p.fragment,
    }
}

/// `wp_internal_hosts()` (filter `wp_internal_hosts`).
pub fn wp_internal_hosts(ctx: &Ctx) -> Vec<String> {
    let home = rf_core::links::home_url(ctx, "");
    let host = wp_parse_url_component(&home, UrlComponent::Host);
    let mut hosts = vec![host.map(Value::String).unwrap_or(Value::Null)];
    if has_filter(ctx, "wp_internal_hosts") {
        let v = apply_filters(ctx, "wp_internal_hosts", Value::Array(hosts), &[]);
        hosts = match v {
            Value::Array(a) => a,
            Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
            other => vec![other],
        };
    }
    let mut out: Vec<String> = Vec::new();
    for h in hosts {
        let h = rf_core::php::to_php_string(&h).to_ascii_lowercase();
        if !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// `wp_is_internal_link( $link )`.
pub fn wp_is_internal_link(ctx: &Ctx, link: &str) -> bool {
    let link = link.to_ascii_lowercase();
    let scheme = wp_parse_url_component(&link, UrlComponent::Scheme);
    if let Some(scheme) = scheme
        && crate::escape::wp_allowed_protocols(ctx).contains(&scheme)
    {
        let host = wp_parse_url_component(&link, UrlComponent::Host);
        return match host {
            Some(h) => wp_internal_hosts(ctx).contains(&h),
            None => false,
        };
    }
    false
}

lazy_re!(RE_LINK_RELATIVE, r"(?i)^(https?:)?//[^/]+(/?.*)");

/// `wp_make_link_relative( $link )`.
pub fn wp_make_link_relative(link: &str) -> String {
    preg::replace(&RE_LINK_RELATIVE, link, "$2")
}

/// `url_shorten( $url, $length )`.
pub fn url_shorten(url: &str, length: usize) -> String {
    let stripped = crate::phpfn::str_replace_all(url, &["https://", "http://", "www."], "");
    let mut short = crate::phpfn::rtrim_chars(&stripped, b"/\\").to_string();
    if short.len() > length {
        let cut = length.saturating_sub(3);
        let bytes = &short.as_bytes()[..cut.min(short.len())];
        short = format!("{}&hellip;", preg::to_string(bytes.to_vec()));
    }
    short
}

/// `utf8_uri_encode( $utf8_string, $length, $encode_ascii_characters )`.
pub fn utf8_uri_encode(s: &str, length: usize, encode_ascii: bool) -> String {
    let b = s.as_bytes();
    let mut unicode = String::new();
    let mut values: Vec<u8> = Vec::new();
    let mut num_octets = 1;
    let mut unicode_length = 0;
    for &value in b {
        if value < 128 {
            let ch = value as char;
            let encoded = if encode_ascii {
                rf_core::util::rawurlencode(&ch.to_string())
            } else {
                ch.to_string()
            };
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
                    unicode.push_str(&format!("%{:x}", v));
                }
                unicode_length += num_octets * 3;
                values.clear();
                num_octets = 1;
            }
        }
    }
    unicode
}

/// `wp_basename( $path, $suffix )`: i18n-friendly `basename()`.
pub fn wp_basename(path: &str, suffix: &str) -> String {
    let enc = rf_core::util::urlencode(path)
        .replace("%2F", "/")
        .replace("%5C", "/");
    let base = crate::phpfn::basename(&enc, suffix);
    rf_core::util::urldecode(&base)
}

/// `WP_Http::make_absolute_url( $maybe_relative_path, $url )`.
pub fn make_absolute_url(maybe_relative: &str, url: &str) -> String {
    if url.is_empty() {
        return maybe_relative.to_string();
    }
    let Some(url_parts) = wp_parse_url(url) else {
        return maybe_relative.to_string();
    };
    if url_parts.is_empty() {
        return maybe_relative.to_string();
    }
    let Some(rel) = wp_parse_url(maybe_relative) else {
        return maybe_relative.to_string();
    };
    if rel.is_empty() {
        return maybe_relative.to_string();
    }
    if rel
        .scheme
        .as_deref()
        .is_some_and(|s| !s.is_empty() && s != "0")
    {
        return maybe_relative.to_string();
    }
    let mut absolute = format!("{}://", url_parts.scheme.clone().unwrap_or_default());
    if let Some(h) = &rel.host {
        absolute.push_str(h);
        if let Some(p) = rel.port {
            absolute.push_str(&format!(":{p}"));
        }
    } else {
        absolute.push_str(url_parts.host.as_deref().unwrap_or(""));
        if let Some(p) = url_parts.port {
            absolute.push_str(&format!(":{p}"));
        }
    }
    let nonempty = |s: &Option<String>| s.as_deref().is_some_and(|v| !v.is_empty() && v != "0");
    let mut path = if nonempty(&url_parts.path) {
        url_parts.path.clone().unwrap_or_default()
    } else {
        "/".to_string()
    };
    if nonempty(&rel.path) && rel.path.as_deref().is_some_and(|p| p.starts_with('/')) {
        path = rel.path.clone().unwrap_or_default();
    } else if nonempty(&rel.path) {
        let cut = path.rfind('/').map(|i| i + 1).unwrap_or(0);
        path.truncate(cut);
        path.push_str(rel.path.as_deref().unwrap_or(""));
        lazy_re!(RE_DOTDOT, r"[^/]+/\.\./");
        while path.find("../").is_some_and(|i| i > 1) {
            let (np, n) = preg::replace_count(&RE_DOTDOT, &path, "");
            path = np;
            if n == 0 {
                break;
            }
        }
        lazy_re!(RE_LEAD_DOTDOT, r"^/(\.\./)+");
        path = preg::replace(&RE_LEAD_DOTDOT, &path, "");
    }
    if nonempty(&rel.query) {
        path.push('?');
        path.push_str(rel.query.as_deref().unwrap_or(""));
    }
    if nonempty(&rel.fragment) {
        path.push('#');
        path.push_str(rel.fragment.as_deref().unwrap_or(""));
    }
    format!("{absolute}/{}", path.trim_start_matches('/'))
}

/// `links_add_base_url( $content, $base, $attrs )`.
pub fn links_add_base_url(ctx: &Ctx, content: &str, base: &str, attrs: &[&str]) -> String {
    let attrs = attrs
        .iter()
        .map(|a| regex::escape(a))
        .collect::<Vec<_>>()
        .join("|");
    // `!($attrs)=(['"])(.+?)\2!i` — the back-reference is emulated with two alternatives.
    let re = preg::re(&format!(r#"(?i)({attrs})=(?:'(.+?)'|"(.+?)")"#));
    let protocols = crate::escape::wp_allowed_protocols(ctx);
    lazy_re!(RE_PROTO, r"^(\w{1,20}):");
    preg::replace_callback(&re, content, |c| {
        let name = preg::group(c, 1);
        let (q, url) = if c.get(2).is_some() {
            ('\'', preg::group(c, 2))
        } else {
            ('"', preg::group(c, 3))
        };
        let keep = preg::first_group(&RE_PROTO, &url, 1).is_some_and(|p| protocols.contains(&p));
        let u = if keep {
            url
        } else {
            make_absolute_url(&url, base)
        };
        format!("{name}={q}{u}{q}").into_bytes()
    })
}

/// `links_add_target( $content, $target, $tags )`.
pub fn links_add_target(ctx: &Ctx, content: &str, target: &str, tags: &[&str]) -> String {
    let tags = tags
        .iter()
        .map(|a| regex::escape(a))
        .collect::<Vec<_>>()
        .join("|");
    let re = preg::re(&format!(r"(?i)<({tags})((\s[^>]*)?)>"));
    lazy_re!(RE_TARGET, r#"(?i)( target=(?:'(?:.*?)'|"(?:.*?)"))"#);
    preg::replace_callback(&re, content, |c| {
        let tag = preg::group(c, 1);
        let link = preg::replace(&RE_TARGET, &preg::group(c, 2), "");
        format!(
            "<{tag}{link} target=\"{}\">",
            crate::escape::esc_attr(ctx, target)
        )
        .into_bytes()
    })
}

/// `get_url_in_content( $content )`: the first non-empty `href` of an `<a>` tag,
/// passed through `sanitize_url()`.
pub fn get_url_in_content(ctx: &Ctx, content: &str) -> Option<String> {
    if content.is_empty() || content == "0" {
        return None;
    }
    for tag in crate::tagscan::scan_tags(content) {
        if tag.name.eq_ignore_ascii_case("a")
            && !tag.closing
            && let Some(Some(href)) = tag
                .attributes
                .iter()
                .find(|(n, _)| n == "href")
                .map(|(_, v)| v.clone())
            && !href.is_empty()
        {
            return Some(crate::escape::sanitize_url(ctx, &href, None));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(u: &str) -> ParsedUrl {
        parse_url(u).unwrap()
    }

    #[test]
    fn parse_url_cases() {
        let x = p("http://user:pw@example.com:8080/a/b?x=1#frag");
        assert_eq!(x.scheme.as_deref(), Some("http"));
        assert_eq!(x.user.as_deref(), Some("user"));
        assert_eq!(x.pass.as_deref(), Some("pw"));
        assert_eq!(x.host.as_deref(), Some("example.com"));
        assert_eq!(x.port, Some(8080));
        assert_eq!(x.path.as_deref(), Some("/a/b"));
        assert_eq!(x.query.as_deref(), Some("x=1"));
        assert_eq!(x.fragment.as_deref(), Some("frag"));
        assert_eq!(p("mailto:a@b.c").scheme.as_deref(), Some("mailto"));
        assert_eq!(p("mailto:a@b.c").path.as_deref(), Some("a@b.c"));
        assert_eq!(p("example.com:80").host.as_deref(), Some("example.com"));
        assert_eq!(p("example.com:80").port, Some(80));
        assert_eq!(p("//example.com/x").host.as_deref(), Some("example.com"));
        assert_eq!(p("/x?y").path.as_deref(), Some("/x"));
        assert!(parse_url("http:///example.com").is_none());
        assert!(parse_url("http://:80").is_none());
        assert_eq!(p("http://[::1]:80/").host.as_deref(), Some("[::1]"));
        assert_eq!(p("").path.as_deref(), Some(""));
    }

    #[test]
    fn wp_parse() {
        let x = wp_parse_url("/foo?bar").unwrap();
        assert_eq!(x.host, None);
        assert_eq!(x.scheme, None);
        assert_eq!(x.path.as_deref(), Some("/foo"));
        let x = wp_parse_url("//example.org/foo").unwrap();
        assert_eq!(x.host.as_deref(), Some("example.org"));
        assert_eq!(x.scheme, None);
    }

    #[test]
    fn misc() {
        assert_eq!(wp_make_link_relative("http://example.org/a/b?c"), "/a/b?c");
        assert_eq!(wp_make_link_relative("//example.org"), "");
        assert_eq!(
            url_shorten(
                "http://www.example.com/some/very/long/path/that/goes/on/",
                35
            ),
            "example.com/some/very/long/path/&hellip;"
        );
        assert_eq!(utf8_uri_encode("héllo", 0, false), "h%c3%a9llo");
        assert_eq!(utf8_uri_encode("héllo", 3, false), "h");
        assert_eq!(wp_basename("/a/b/ü.txt", ".txt"), "ü");
        assert_eq!(
            make_absolute_url("../x.png", "http://e.com/a/b/c.html"),
            "http://e.com/a/x.png"
        );
        assert_eq!(
            make_absolute_url("/x.png?a#b", "https://e.com:81/a/"),
            "https://e.com:81/x.png?a#b"
        );
    }
}
