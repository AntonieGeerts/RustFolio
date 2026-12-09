//! Small PHP/WordPress utility functions used everywhere.

use crate::Value;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};
use serde_json::Map;

/// PHP `rawurlencode()` set: everything except `A-Za-z0-9-_.~`.
pub const RAWURLENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
/// PHP `urlencode()` set (like rawurlencode but `~` encoded; space handled as `+`).
pub const URLENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.');

/// PHP `rawurlencode()`.
pub fn rawurlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, RAWURLENCODE_SET).to_string()
}
/// PHP `urlencode()`.
pub fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, URLENCODE_SET).to_string().replace("%20", "+")
}
/// PHP `urldecode()` (`+` → space).
pub fn urldecode(s: &str) -> String {
    percent_encoding::percent_decode_str(&s.replace('+', " ")).decode_utf8_lossy().into_owned()
}
/// PHP `rawurldecode()`.
pub fn rawurldecode(s: &str) -> String {
    percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned()
}

/// `trailingslashit()`.
pub fn trailingslashit(s: &str) -> String {
    format!("{}/", untrailingslashit(s))
}
/// `untrailingslashit()` (strips `/` and `\`).
pub fn untrailingslashit(s: &str) -> String {
    s.trim_end_matches(['/', '\\']).to_string()
}

/// `wp_parse_args()` for objects: defaults overridden by args.
pub fn wp_parse_args(args: &Value, defaults: &Value) -> Value {
    let mut out = match defaults {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    match args {
        Value::Object(m) => {
            for (k, v) in m {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::String(qs) => {
            if let Value::Object(m) = crate::http::parse_str(qs) {
                for (k, v) in m {
                    out.insert(k, v);
                }
            }
        }
        _ => {}
    }
    Value::Object(out)
}

/// Build a query string PHP `http_build_query()`-style (urlencode, nested `a[b]=c`).
pub fn build_query(v: &Value) -> String {
    fn walk(prefix: &str, v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}[{k}]") };
                    walk(&key, v, out);
                }
            }
            Value::Array(a) => {
                for (i, v) in a.iter().enumerate() {
                    let key = if prefix.is_empty() { i.to_string() } else { format!("{prefix}[{i}]") };
                    walk(&key, v, out);
                }
            }
            Value::Null => {}
            Value::Bool(false) => out.push(format!("{}=0", urlencode(prefix))),
            other => out.push(format!("{}={}", urlencode(prefix), urlencode(&crate::php::to_php_string(other)))),
        }
    }
    let mut out = Vec::new();
    walk("", v, &mut out);
    out.join("&")
}

/// PHP `_http_build_query( $data, null, $sep, '', $urlencode )`.
pub fn http_build_query_ex(v: &Value, sep: &str, urlencode_parts: bool) -> String {
    fn walk(key: &str, v: &Value, enc: bool, out: &mut Vec<String>) {
        let emit = |k: String, v: &Value, out: &mut Vec<String>| match v {
            Value::Null => {}
            Value::Object(_) | Value::Array(_) => walk(&k, v, enc, out),
            Value::Bool(false) => out.push(format!("{k}=0")),
            other => {
                let s = crate::php::to_php_string(other);
                out.push(if enc { format!("{k}={}", urlencode(&s)) } else { format!("{k}={s}") });
            }
        };
        match v {
            Value::Object(m) => {
                for (k, item) in m {
                    let k = if enc { urlencode(k) } else { k.clone() };
                    let k = if key.is_empty() { k } else { format!("{key}%5B{k}%5D") };
                    emit(k, item, out);
                }
            }
            Value::Array(a) => {
                for (i, item) in a.iter().enumerate() {
                    let k = if key.is_empty() { i.to_string() } else { format!("{key}%5B{i}%5D") };
                    emit(k, item, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk("", v, urlencode_parts, &mut out);
    out.join(sep)
}

/// WordPress `build_query()` — `_http_build_query()` without urlencoding.
pub fn wp_build_query(v: &Value) -> String {
    http_build_query_ex(v, "&", false)
}

fn urlencode_deep(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(urlencode(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(urlencode_deep).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, urlencode_deep(v))).collect()),
        other => other,
    }
}

/// `add_query_arg()` with a list of key/value pairs; `None` removes the key
/// (like passing `false`). New values are inserted verbatim (WP does not encode them);
/// the existing query is parsed and re-urlencoded exactly like WordPress does.
pub fn add_query_arg(args: &[(&str, Option<&str>)], url: &str) -> String {
    let vals: Vec<(&str, Option<Value>)> =
        args.iter().map(|(k, v)| (*k, v.map(|s| Value::String(s.to_string())))).collect();
    add_query_arg_values(&vals, url)
}

/// `add_query_arg()` with arbitrary values (arrays become `k[a]=b`); `None` removes the key.
pub fn add_query_arg_values(args: &[(&str, Option<Value>)], url: &str) -> String {
    let (uri, frag) = match url.find('#') {
        Some(i) => (&url[..i], &url[i..]),
        None => (url, ""),
    };
    let lower = uri.get(..8).unwrap_or(uri).to_ascii_lowercase();
    let (protocol, uri) = if lower.starts_with("http://") {
        (&uri[..7], &uri[7..])
    } else if lower.starts_with("https://") {
        (&uri[..8], &uri[8..])
    } else {
        ("", uri)
    };
    let (base, query) = if let Some(i) = uri.find('?') {
        (format!("{}?", &uri[..i]), &uri[i + 1..])
    } else if !protocol.is_empty() || !uri.contains('=') {
        (format!("{uri}?"), "")
    } else {
        (String::new(), uri)
    };
    let mut qs = match urlencode_deep(crate::http::parse_str(query)) {
        Value::Object(m) => m,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Map::new(),
    };
    for (k, v) in args {
        match v {
            Some(v) => {
                qs.insert((*k).to_string(), v.clone());
            }
            None => {
                qs.shift_remove(*k);
            }
        }
    }
    let ret = wp_build_query(&Value::Object(qs));
    let ret = ret.trim_matches('?');
    static EMPTY_EQ: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"=(&|$)").unwrap());
    let ret = EMPTY_EQ.replace_all(ret, "$1");
    let ret = format!("{protocol}{base}{ret}{frag}");
    let ret = ret.trim_end_matches('?');
    ret.replace("?#", "#")
}

/// `remove_query_arg()`.
pub fn remove_query_arg(keys: &[&str], url: &str) -> String {
    let args: Vec<(&str, Option<&str>)> = keys.iter().map(|k| (*k, None)).collect();
    add_query_arg(&args, url)
}

/// PHP `json_encode()` flags.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonFlags {
    pub unescaped_slashes: bool,
    pub unescaped_unicode: bool,
    pub pretty_print: bool,
    pub hex_tag: bool,
    pub hex_amp: bool,
    pub hex_apos: bool,
    pub hex_quot: bool,
    /// `JSON_UNESCAPED_LINE_TERMINATORS` (only meaningful with `unescaped_unicode`).
    pub unescaped_line_terminators: bool,
    /// `JSON_PRESERVE_ZERO_FRACTION`.
    pub preserve_zero_fraction: bool,
}

/// `wp_json_encode()` with default flags (escapes `/` as `\/` and non-ASCII as `\uXXXX`),
/// byte-compatible with PHP.
pub fn wp_json_encode(v: &Value) -> String {
    php_json_encode(v, JsonFlags::default())
}

/// PHP `json_encode()` with flags.
pub fn php_json_encode(v: &Value, f: JsonFlags) -> String {
    let mut out = String::new();
    enc(v, f, 0, &mut out);
    out
}

fn enc_str(s: &str, f: JsonFlags, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' if f.hex_quot => out.push_str("\\u0022"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if !f.unescaped_slashes => out.push_str("\\/"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' if f.hex_tag => out.push_str("\\u003C"),
            '>' if f.hex_tag => out.push_str("\\u003E"),
            '&' if f.hex_amp => out.push_str("\\u0026"),
            '\'' if f.hex_apos => out.push_str("\\u0027"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c == '\u{2028}' || c == '\u{2029}') && f.unescaped_unicode && !f.unescaped_line_terminators => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c if (c as u32) > 0x7f && !f.unescaped_unicode => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn indent(n: usize, out: &mut String) {
    for _ in 0..n {
        out.push_str("    ");
    }
}

fn enc(v: &Value, f: JsonFlags, depth: usize, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if n.is_f64() {
                let x = n.as_f64().unwrap_or(0.0);
                let s = crate::php::float_repr(x, 'e');
                let whole = s.bytes().all(|b| b.is_ascii_digit() || b == b'-');
                out.push_str(&s);
                if f.preserve_zero_fraction && whole {
                    out.push_str(".0");
                }
            } else {
                out.push_str(&n.to_string());
            }
        }
        Value::String(s) => enc_str(s, f, out),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if f.pretty_print {
                    out.push('\n');
                    indent(depth + 1, out);
                }
                enc(item, f, depth + 1, out);
            }
            if f.pretty_print {
                out.push('\n');
                indent(depth, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            if m.is_empty() {
                out.push_str("{}");
                return;
            }
            if m.keys().enumerate().all(|(i, k)| *k == i.to_string()) {
                // A PHP array with keys 0..n-1 encodes as a JSON list.
                let list: Vec<Value> = m.values().cloned().collect();
                enc(&Value::Array(list), f, depth, out);
                return;
            }
            out.push('{');
            for (i, (k, item)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if f.pretty_print {
                    out.push('\n');
                    indent(depth + 1, out);
                }
                enc_str(k, f, out);
                out.push(':');
                if f.pretty_print {
                    out.push(' ');
                }
                enc(item, f, depth + 1, out);
            }
            if f.pretty_print {
                out.push('\n');
                indent(depth, out);
            }
            out.push('}');
        }
    }
}

/// `wp_generate_password()`.
pub fn wp_generate_password(length: usize, special_chars: bool, extra_special_chars: bool) -> String {
    use rand::Rng;
    let mut chars = String::from("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789");
    if special_chars {
        chars.push_str("!@#$%^&*()");
    }
    if extra_special_chars {
        chars.push_str("-_ []{}<>~`+=,.;:/?|");
    }
    let chars: Vec<char> = chars.chars().collect();
    let mut rng = rand::thread_rng();
    (0..length).map(|_| chars[rng.gen_range(0..chars.len())]).collect()
}

/// `wp_rand()`.
pub fn wp_rand(min: i64, max: i64) -> i64 {
    use rand::Rng;
    if max <= min {
        return min;
    }
    rand::thread_rng().gen_range(min..=max)
}

/// PHP `md5()` (hex).
pub fn md5_hex(s: &[u8]) -> String {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    h.update(s);
    format!("{:x}", h.finalize())
}

/// PHP `ltrim($s, '/')`-style helper for paths.
pub fn ltrim_slash(s: &str) -> &str {
    s.trim_start_matches('/')
}

/// PHP `ucfirst()`.
pub fn ucfirst(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// PHP `ucwords()` (space-delimited).
pub fn ucwords(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut up = true;
    for ch in s.chars() {
        if up {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
        up = matches!(ch, ' ' | '\t' | '\r' | '\n' | '\x0c' | '\x0b');
    }
    out
}

// ---------------------------------------------------------------------------------------
// Unique ids (functions.php). PHP keeps the counters in function statics, i.e. one per
// request; here they live in the request's typed state so every crate shares them.
// ---------------------------------------------------------------------------------------

/// The per-request counters of `wp_unique_id()` / `wp_unique_prefixed_id()`.
#[derive(Default, Debug)]
pub struct UniqueIdCounters {
    /// `static $id_counter` of `wp_unique_id()`.
    pub counter: u64,
    /// `static $id_counters` of `wp_unique_prefixed_id()`.
    pub prefixed: indexmap::IndexMap<String, u64>,
}

/// `wp_unique_id( $prefix )`: `$prefix . ++$id_counter` with one counter per request
/// shared by every crate.
pub fn wp_unique_id(ctx: &crate::Ctx, prefix: &str) -> String {
    let st = ctx.st::<UniqueIdCounters>();
    let mut c = st.borrow_mut();
    c.counter += 1;
    format!("{prefix}{}", c.counter)
}

/// `wp_unique_prefixed_id( $prefix )`: an incrementing id per prefix (per request).
pub fn wp_unique_prefixed_id(ctx: &crate::Ctx, prefix: &str) -> String {
    let st = ctx.st::<UniqueIdCounters>();
    let mut c = st.borrow_mut();
    let n = c.prefixed.entry(prefix.to_string()).or_insert(0);
    *n += 1;
    format!("{prefix}{n}")
}

/// `wp_unique_id_from_values( $data, $prefix )`: `$prefix` + the first 8 hex digits of
/// `md5( wp_json_encode( $data ) )`.
pub fn wp_unique_id_from_values(data: &Value, prefix: &str) -> String {
    if !crate::php::truthy(data) {
        tracing::debug!("_doing_it_wrong: wp_unique_id_from_values(): The $data parameter must not be empty.");
    }
    format!("{prefix}{}", &md5_hex(wp_json_encode(data).as_bytes())[..8])
}

/// PHP `sprintf()` for string arguments: `%s`, `%d` (integer cast of the argument),
/// positional `%n$s` / `%n$d` and `%%`. Other conversions are copied verbatim.
pub fn sprintf(format: &str, args: &[&str]) -> String {
    let b = format.as_bytes();
    let mut out = String::with_capacity(format.len() + 16);
    let mut next = 0usize;
    let mut i = 0usize;
    let mut lit = 0usize;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&format[lit..i]);
        if b.get(i + 1) == Some(&b'%') {
            out.push('%');
            i += 2;
            lit = i;
            continue;
        }
        let mut j = i + 1;
        let ds = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let mut idx = None;
        if j > ds && b.get(j) == Some(&b'$') {
            idx = format[ds..j].parse::<usize>().ok().map(|n| n.saturating_sub(1));
            j += 1;
        } else {
            j = ds;
        }
        match b.get(j) {
            Some(&c @ (b's' | b'd')) => {
                let k = idx.unwrap_or_else(|| {
                    next += 1;
                    next - 1
                });
                let a = args.get(k).copied().unwrap_or("");
                if c == b'd' {
                    out.push_str(&crate::php::intval(a).to_string());
                } else {
                    out.push_str(a);
                }
                i = j + 1;
            }
            _ => {
                out.push('%');
                i += 1;
            }
        }
        lit = i;
    }
    out.push_str(&format[lit..]);
    out
}

/// `wp_privacy_anonymize_ip( $ip_addr, $ipv6_fallback )`: IPv4 addresses lose their last
/// octet (and port), IPv6 addresses are reduced to their /64 network (brackets, port and
/// scope stripped), IPv4-mapped IPv6 addresses keep their `::ffff:` prefix. Invalid input
/// gives `0.0.0.0` (or `::` for malformed IPv6).
pub fn wp_privacy_anonymize_ip(ip_addr: &str, _ipv6_fallback: bool) -> String {
    if ip_addr.is_empty() || ip_addr == "0" {
        return "0.0.0.0".into();
    }
    let mut ip = ip_addr.to_string();
    let mut prefix = "";
    let mut is_ipv6 = ip.matches(':').count() > 1;
    let is_ipv4 = ip.matches('.').count() == 3;
    if is_ipv6 && is_ipv4 {
        // IPv6 compatibility mode: strip the IPv6 part and treat it like IPv4.
        prefix = "::ffff:";
        static RE: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)^\[?[0-9a-f:]*:").expect("static regex"));
        ip = RE.replace(&ip, "").replace(']', "");
        is_ipv6 = false;
    }
    if is_ipv6 {
        // PHP finds `%` before stripping the brackets and cuts the stripped string at that
        // offset (so `[fe80::1%eth0]` keeps the `%` and is rejected below).
        let (l, r, percent) = (ip.find('['), ip.find(']'), ip.find('%'));
        match (l, r) {
            (Some(l), Some(r)) => ip = ip.get(l + 1..r).unwrap_or("").to_string(),
            (None, None) => {}
            _ => return "::".into(),
        }
        if let Some(p) = percent {
            ip = ip.get(..p).unwrap_or(&ip).to_string();
        }
        if ip.bytes().any(|c| !(c.is_ascii_hexdigit() || c == b':')) {
            return "::".into();
        }
        let Ok(addr) = ip.parse::<std::net::Ipv6Addr>() else {
            return "::".into();
        };
        let masked = u128::from(addr) & 0xffff_ffff_ffff_ffff_0000_0000_0000_0000u128;
        ip = std::net::Ipv6Addr::from(masked).to_string();
    } else if is_ipv4 {
        let last = ip.rfind('.').unwrap_or(0);
        ip = format!("{}.0", &ip[..last]);
    } else {
        return "0.0.0.0".into();
    }
    format!("{prefix}{ip}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn query_args() {
        assert_eq!(add_query_arg(&[("a", Some("1"))], "http://x.com/p/"), "http://x.com/p/?a=1");
        assert_eq!(add_query_arg(&[("a", Some("2"))], "http://x.com/?a=1&b=2#f"), "http://x.com/?a=2&b=2#f");
        assert_eq!(remove_query_arg(&["a"], "http://x.com/?a=1&b=2"), "http://x.com/?b=2");
        assert_eq!(remove_query_arg(&["a"], "http://x.com/?a=1"), "http://x.com/");
    }
    #[test]
    fn json_php() {
        assert_eq!(wp_json_encode(&json!({"u":"http://a/b","e":"\u{e9}","n":[]})), "{\"u\":\"http:\\/\\/a\\/b\",\"e\":\"\\u00e9\",\"n\":[]}");
        assert_eq!(wp_json_encode(&json!(1.5)), "1.5");
        assert_eq!(wp_json_encode(&json!([1.0, 1e17, 1e-5])), "[1,1.0e+17,1.0e-5]");
        assert_eq!(wp_json_encode(&json!({"0": "a", "1": "b"})), "[\"a\",\"b\"]");
        let f = JsonFlags { unescaped_unicode: true, ..Default::default() };
        assert_eq!(php_json_encode(&json!("a\u{2028}"), f), "\"a\\u2028\"");
    }
    #[test]
    fn sprintf_php() {
        assert_eq!(sprintf("%1$s and %2$s, %s%%", &["a", "b"]), "a and b, a%");
        assert_eq!(sprintf("%d items in %s", &["3x", "box"]), "3 items in box");
        assert_eq!(sprintf("100%", &[]), "100%");
    }
    #[test]
    fn unique_ids() {
        let ctx = crate::Ctx::cli(crate::testing::offline_app());
        // PHP: wp_unique_id() x2, wp_unique_prefixed_id('a-') x2 share no counter.
        assert_eq!(wp_unique_id(&ctx, "x-"), "x-1");
        assert_eq!(wp_unique_id(&ctx, "y-"), "y-2");
        assert_eq!(wp_unique_prefixed_id(&ctx, "a-"), "a-1");
        assert_eq!(wp_unique_prefixed_id(&ctx, "a-"), "a-2");
        assert_eq!(wp_unique_prefixed_id(&ctx, "b-"), "b-1");
        assert_eq!(wp_unique_id(&ctx, ""), "3");
        // wp-php: echo wp_unique_id_from_values( array( 'a' => 1, 'b' => '/x' ), 'p-' );
        assert_eq!(wp_unique_id_from_values(&json!({"a": 1, "b": "/x"}), "p-"), UNIQUE_FROM_VALUES);
    }
    #[test]
    fn anonymize_ip_php() {
        // Expected values captured from wp-php: wp_privacy_anonymize_ip( $ip ).
        for (ip, want) in [
            ("", "0.0.0.0"),
            ("127.0.0.1", "127.0.0.0"),
            ("192.168.1.55:8080", "192.168.1.0"),
            ("2001:db8:85a3::8a2e:370:7334", "2001:db8:85a3::"),
            ("[2001:db8::1]:443", "2001:db8::"),
            ("2001:db8::1%eth0", "2001:db8::"),
            ("::ffff:192.168.1.10", "::ffff:192.168.1.0"),
            ("[::ffff:10.0.0.1]", "::ffff:10.0.0.0"),
            ("fe80::1", "fe80::"),
            ("2001:0db8:0000:0000:0001:0000:0000:0001", "2001:db8::"),
            ("abc", "0.0.0.0"),
            ("[fe80::1%eth0]:443", "::"),
            ("::1.2.3", "::"),
            ("1::", "1::"),
            ("[2001:db8::1", "::"),
            ("zz::1", "::"),
            ("1:2:3:4:5:6:7:8", "1:2:3:4::"),
            ("::1", "::"),
            ("1.2.3", "0.0.0.0"),
        ] {
            assert_eq!(wp_privacy_anonymize_ip(ip, false), want, "{ip}");
        }
    }
    const UNIQUE_FROM_VALUES: &str = "p-3b635edd";
}
