//! URL helpers needed by rf-core itself (the HTTP API): a port of PHP's `parse_url()`
//! (`php_url_parse_ex2`) and of kses' `wp_kses_bad_protocol()` family. rf-formatting has
//! the same ports for the rest of WordPress; these are kept byte-identical.

use once_cell::sync::Lazy;
use regex::Regex;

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

fn bytes_to_string(b: Vec<u8>) -> String {
    match String::from_utf8(b) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn ctrl(b: &[u8]) -> String {
    // php_replace_controlchars_ex(): control characters become '_'
    bytes_to_string(b.iter().map(|&c| if c < 0x20 || c == 0x7f { b'_' } else { c }).collect())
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

/// PHP default `trim()` character list.
fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
}

static RE_NO_NULL: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\x00-\x08\x0B\x0C\x0E-\x1F]").expect("static regex"));
static RE_SLASH_ZERO: Lazy<Regex> = Lazy::new(|| Regex::new(r"\\+0+").expect("static regex"));
static RE_COLON_SPLIT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i):|&#0*58;|&#x0*3a;|&colon;").expect("static regex"));

/// `wp_kses_no_null( $content )` (default options: `\0`-style sequences removed too).
pub fn wp_kses_no_null(content: &str) -> String {
    let c = RE_NO_NULL.replace_all(content, "");
    RE_SLASH_ZERO.replace_all(&c, "").into_owned()
}

/// `wp_kses_bad_protocol( $content, $allowed_protocols )`.
pub fn wp_kses_bad_protocol(content: &str, allowed_protocols: &[&str]) -> String {
    let content = wp_kses_no_null(content);
    if (content.starts_with("https://") && allowed_protocols.contains(&"https"))
        || (content.starts_with("http://") && allowed_protocols.contains(&"http"))
    {
        return content;
    }
    let mut content = content;
    let mut iterations = 0;
    let mut original;
    loop {
        original = content.clone();
        content = wp_kses_bad_protocol_once(&content, allowed_protocols, 1);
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

/// Adds the missing `;` to `&#58` / `&#x3a` colon references
/// (`'/(&#0*58(?![;0-9])|&#x0*3a(?![;a-f0-9]))/i'` → `'$1;'`).
fn fix_colon_entities(content: &str) -> String {
    let b = content.as_bytes();
    let mut out = String::with_capacity(content.len() + 4);
    let mut last = 0;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'&' && b[i + 1] == b'#' {
            let mut j = i + 2;
            let hex = matches!(b.get(j), Some(b'x') | Some(b'X'));
            if hex {
                j += 1;
            }
            while j < b.len() && b[j] == b'0' {
                j += 1;
            }
            let (ok, end) = if hex {
                let m = b.len() >= j + 2 && b[j] == b'3' && (b[j + 1] == b'a' || b[j + 1] == b'A');
                let next_ok = !b.get(j + 2).is_some_and(|c| {
                    *c == b';'
                        || c.is_ascii_digit()
                        || (b'a'..=b'f').contains(&c.to_ascii_lowercase())
                });
                (m && next_ok, j + 2)
            } else {
                let m = b.len() >= j + 2 && b[j] == b'5' && b[j + 1] == b'8';
                let next_ok = !b
                    .get(j + 2)
                    .is_some_and(|c| *c == b';' || c.is_ascii_digit());
                (m && next_ok, j + 2)
            };
            if ok {
                out.push_str(&content[last..end]);
                out.push(';');
                last = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&content[last..]);
    out
}


/// `wp_kses_bad_protocol_once( $content, $allowed_protocols, $count )`.
pub fn wp_kses_bad_protocol_once(content: &str, allowed_protocols: &[&str], count: u32) -> String {
    let content = fix_colon_entities(content);
    let parts: Vec<&str> = RE_COLON_SPLIT.splitn(&content, 2).collect();
    if parts.len() == 2 && !parts[0].contains("/?") {
        let mut rest = php_trim(parts[1]).to_string();
        let protocol = wp_kses_bad_protocol_once2(parts[0], allowed_protocols);
        if protocol == "feed:" {
            if count > 2 {
                return String::new();
            }
            rest = wp_kses_bad_protocol_once(&rest, allowed_protocols, count + 1);
            if rest.is_empty() || rest == "0" {
                return rest;
            }
        }
        return format!("{protocol}{rest}");
    }
    content
}

/// `wp_kses_bad_protocol_once2( $scheme, $allowed_protocols )`.
pub fn wp_kses_bad_protocol_once2(scheme: &str, allowed_protocols: &[&str]) -> String {
    let scheme: Vec<u8> = wp_kses_decode_entities_bytes(scheme)
        .into_iter()
        .filter(|&c| !matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .collect();
    let scheme = wp_kses_no_null(&bytes_to_string(scheme)).to_ascii_lowercase();
    if allowed_protocols.iter().any(|p| p.to_ascii_lowercase() == scheme) {
        format!("{scheme}:")
    } else {
        String::new()
    }
}

/// `wp_kses_decode_entities( $content )` on bytes (PHP `chr()` wraps modulo 256).
pub fn wp_kses_decode_entities_bytes(content: &str) -> Vec<u8> {
    let b = content.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    // pass 1: &#([0-9]+);
    while i < b.len() {
        if b[i] == b'&' && b.get(i + 1) == Some(&b'#') {
            let ds = i + 2;
            let mut j = ds;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > ds && b.get(j) == Some(&b';') {
                let n = content[ds..j].parse::<u128>().unwrap_or(u128::MAX);
                // PHP chr( (int) "..." ): integer overflow saturates, then % 256
                let n = if n > i64::MAX as u128 {
                    i64::MAX as u128
                } else {
                    n
                };
                out.push((n % 256) as u8);
                i = j + 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    // pass 2: &#[Xx]([0-9A-Fa-f]+);
    let b = out;
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'&'
            && b.get(i + 1) == Some(&b'#')
            && matches!(b.get(i + 2), Some(b'x') | Some(b'X'))
        {
            let ds = i + 3;
            let mut j = ds;
            while j < b.len() && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > ds && b.get(j) == Some(&b';') {
                let s = std::str::from_utf8(&b[ds..j]).unwrap_or("0");
                // hexdec() → float for large values; chr() takes it modulo 256
                let n = if s.len() > 15 {
                    0
                } else {
                    u64::from_str_radix(s, 16).unwrap_or(0)
                };
                out.push((n % 256) as u8);
                i = j + 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_url_php() {
        let p = parse_url("https://user:pw@example.com:8443/a/b?x=1#frag").unwrap();
        assert_eq!(p.scheme.as_deref(), Some("https"));
        assert_eq!(p.host.as_deref(), Some("example.com"));
        assert_eq!(p.port, Some(8443));
        assert_eq!(p.user.as_deref(), Some("user"));
        assert_eq!(p.pass.as_deref(), Some("pw"));
        assert_eq!(p.path.as_deref(), Some("/a/b"));
        assert_eq!(p.query.as_deref(), Some("x=1"));
        assert_eq!(p.fragment.as_deref(), Some("frag"));
        assert!(parse_url("http:///example.com").is_none());
        assert_eq!(parse_url("//example.com/x").unwrap().host.as_deref(), Some("example.com"));
    }

    #[test]
    fn bad_protocol_php() {
        // Expected values from wp-php: wp_kses_bad_protocol( $s, array( 'http', 'https' ) ).
        let allowed = ["http", "https"];
        assert_eq!(wp_kses_bad_protocol("http://example.com/", &allowed), "http://example.com/");
        assert_eq!(wp_kses_bad_protocol("javascript:alert(1)", &allowed), "alert(1)");
        assert_eq!(wp_kses_bad_protocol("ftp://example.com/", &allowed), "//example.com/");
        assert_eq!(wp_kses_bad_protocol("HTTP://EXAMPLE.com", &allowed), "http://EXAMPLE.com");
        assert_eq!(wp_kses_bad_protocol("http&#58;//x.org", &allowed), "http://x.org");
        assert_eq!(wp_kses_bad_protocol("feed:feed:feed:javascript:x", &["http", "feed"]), "");
    }
}
