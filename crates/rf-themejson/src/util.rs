//! Small WordPress string helpers this crate needs (ported locally because wave-1 crates
//! may only depend on rf-core).

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{Ctx, Value, json};

static KEBAB_RE: Lazy<fancy_regex::Regex> = Lazy::new(|| {
    let rs_lower_range = "a-z\\x{df}-\\x{f6}\\x{f8}-\\x{ff}";
    let rs_non_char_range = "\\x{00}-\\x{2f}\\x{3a}-\\x{40}\\x{5b}-\\x{60}\\x{7b}-\\x{bf}";
    let rs_punctuation_range = "\\x{2000}-\\x{206f}";
    let rs_space_range = " \\t\\x{0b}\\x{0c}\\x{a0}\\x{feff}\\n\\r\\x{2028}\\x{2029}\\x{1680}\\x{180e}\\x{2000}\\x{2001}\\x{2002}\\x{2003}\\x{2004}\\x{2005}\\x{2006}\\x{2007}\\x{2008}\\x{2009}\\x{200a}\\x{202f}\\x{205f}\\x{3000}";
    let rs_upper_range = "A-Z\\x{c0}-\\x{d6}\\x{d8}-\\x{de}";
    let rs_break_range = format!("{rs_non_char_range}{rs_punctuation_range}{rs_space_range}");

    let rs_break = format!("[{rs_break_range}]");
    let rs_digits = "\\d+";
    let rs_lower = format!("[{rs_lower_range}]");
    let rs_misc = format!("[^{rs_break_range}\\d{rs_lower_range}{rs_upper_range}]");
    let rs_upper = format!("[{rs_upper_range}]");

    let rs_misc_lower = format!("(?:{rs_lower}|{rs_misc})");
    let rs_misc_upper = format!("(?:{rs_upper}|{rs_misc})");
    let rs_ord_lower = "\\d*(?:1st|2nd|3rd|(?![123])\\dth)(?=\\b|[A-Z_])";
    let rs_ord_upper = "\\d*(?:1ST|2ND|3RD|(?![123])\\dTH)(?=\\b|[a-z_])";

    let parts = [
        format!("{rs_upper}?{rs_lower}+(?={rs_break}|{rs_upper}|$)"),
        format!("{rs_misc_upper}+(?={rs_break}|{rs_upper}{rs_misc_lower}|$)"),
        format!("{rs_upper}?{rs_misc_lower}+"),
        format!("{rs_upper}+"),
        rs_ord_upper.to_string(),
        rs_ord_lower.to_string(),
        rs_digits.to_string(),
    ];
    fancy_regex::Regex::new(&parts.join("|")).expect("kebab regex")
});

/// `_wp_to_kebab_case()` — lodash-compatible kebab-case conversion.
pub fn wp_to_kebab_case(input: &str) -> String {
    let s = input.replace('\'', "");
    let mut words = Vec::new();
    let mut pos = 0;
    while pos <= s.len() {
        match KEBAB_RE.find_from_pos(&s, pos) {
            Ok(Some(m)) => {
                if m.end() == m.start() {
                    pos = m.end() + s[m.end()..].chars().next().map(char::len_utf8).unwrap_or(1);
                    continue;
                }
                words.push(m.as_str().to_string());
                pos = m.end();
            }
            _ => break,
        }
    }
    // PHP strtolower() only lowercases ASCII letters.
    words.join("-").to_ascii_lowercase()
}

/// `sanitize_key()` (with the `sanitize_key` filter).
pub fn sanitize_key(ctx: Option<&Ctx>, key: &str) -> String {
    let s: String = key
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
        .collect();
    match ctx {
        Some(ctx) => rf_core::hooks::apply_filters_str(ctx, "sanitize_key", s, &[json!(key)]),
        None => s,
    }
}

static PCT_OCTET: Lazy<Regex> = Lazy::new(|| Regex::new("%[a-fA-F0-9][a-fA-F0-9]").unwrap());

/// `sanitize_html_class()` (with the `sanitize_html_class` filter).
pub fn sanitize_html_class(ctx: Option<&Ctx>, classname: &str, fallback: &str) -> String {
    let s = PCT_OCTET.replace_all(classname, "");
    let s: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if s.is_empty() && !fallback.is_empty() {
        return sanitize_html_class(ctx, fallback, "");
    }
    match ctx {
        Some(ctx) => rf_core::hooks::apply_filters_str(
            ctx,
            "sanitize_html_class",
            s,
            &[json!(classname), json!(fallback)],
        ),
        None => s,
    }
}

static TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static SCRIPT_STYLE_RE: Lazy<fancy_regex::Regex> =
    Lazy::new(|| fancy_regex::Regex::new(r"(?si)<(script|style)[^>]*?>.*?</\1>").unwrap());
static BREAKS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").unwrap());

/// PHP `strip_tags()` (simplified: removes anything that looks like a tag or comment).
pub fn strip_tags(s: &str) -> String {
    // strip_tags() always drops NUL bytes.
    let owned;
    let s = if s.contains('\0') {
        owned = s.replace('\0', "");
        owned.as_str()
    } else {
        s
    };
    if !s.contains('<') {
        return s.to_string();
    }
    let s = TAG_RE.replace_all(s, "");
    // An unterminated tag strips the rest of the string in PHP.
    match s.find('<') {
        Some(i) if s[i..].len() > 1 && !s[i + 1..].starts_with(|c: char| c.is_whitespace()) => {
            s[..i].to_string()
        }
        _ => s.into_owned(),
    }
}

/// `wp_strip_all_tags()`.
pub fn wp_strip_all_tags(text: &str, remove_breaks: bool) -> String {
    let t = SCRIPT_STYLE_RE.replace_all(text, "").into_owned();
    let mut t = strip_tags(&t);
    if remove_breaks {
        t = BREAKS_RE.replace_all(&t, " ").into_owned();
    }
    t.trim().to_string()
}

/// `sanitize_title( $title )` in the `save` context: `remove_accents()` followed by the
/// default `sanitize_title` filter, `sanitize_title_with_dashes( $title, $raw, 'save' )`.
pub fn sanitize_title(title: &str) -> String {
    sanitize_title_with_dashes(&crate::accents::remove_accents(title), "save")
}

static PCT_HEX_RE: Lazy<Regex> = Lazy::new(|| Regex::new("%([a-fA-F0-9][a-fA-F0-9])").unwrap());
static DASHED_HEX_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new("---([a-fA-F0-9][a-fA-F0-9])---").unwrap());
static ENTITY_RE: Lazy<Regex> = Lazy::new(|| Regex::new("(?s)&.+?;").unwrap());
static NON_SLUG_RE: Lazy<Regex> = Lazy::new(|| Regex::new("[^%a-z0-9 _-]").unwrap());
static WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[ \t\n\r\x0B\x0C]+").unwrap());
static DASHES_RE: Lazy<Regex> = Lazy::new(|| Regex::new("-+").unwrap());

/// `utf8_uri_encode( $utf8_string, $length )` (ASCII characters are kept).
pub fn utf8_uri_encode(s: &str, length: usize) -> String {
    let mut out = String::new();
    let mut unicode_length = 0usize;
    for c in s.chars() {
        if c.is_ascii() {
            if length > 0 && unicode_length + 1 > length {
                break;
            }
            out.push(c);
            unicode_length += 1;
        } else {
            let mut buf = [0u8; 4];
            let bytes = c.encode_utf8(&mut buf).as_bytes();
            if length > 0 && unicode_length + bytes.len() * 3 > length {
                break;
            }
            for b in bytes {
                out.push_str(&format!("%{b:x}"));
            }
            unicode_length += bytes.len() * 3;
        }
    }
    out
}

/// `sanitize_title_with_dashes( $title, '', $context )`.
pub fn sanitize_title_with_dashes(title: &str, context: &str) -> String {
    let t = strip_tags(title);
    let t = PCT_HEX_RE.replace_all(&t, "---$1---").into_owned();
    let t = t.replace('%', "");
    let t = DASHED_HEX_RE.replace_all(&t, "%$1").into_owned();
    // mb_strtolower() then utf8_uri_encode( $title, 200 ), then strtolower().
    let mut t = utf8_uri_encode(&t.to_lowercase(), 200).to_ascii_lowercase();
    if context == "save" {
        for from in ["%c2%a0", "%e2%80%91", "%e2%80%93", "%e2%80%94"] {
            t = t.replace(from, "-");
        }
        for from in [
            "&nbsp;", "&#8209;", "&#160;", "&ndash;", "&#8211;", "&mdash;", "&#8212;",
        ] {
            t = t.replace(from, "-");
        }
        t = t.replace('/', "-");
        for from in [
            "%c2%ad",
            "%c2%a1",
            "%c2%bf",
            "%c2%ab",
            "%c2%bb",
            "%e2%80%b9",
            "%e2%80%ba",
            "%e2%80%98",
            "%e2%80%99",
            "%e2%80%9c",
            "%e2%80%9d",
            "%e2%80%9a",
            "%e2%80%9b",
            "%e2%80%9e",
            "%e2%80%9f",
            "%e2%80%a2",
            "%c2%a9",
            "%c2%ae",
            "%c2%b0",
            "%e2%80%a6",
            "%e2%84%a2",
            "%c2%b4",
            "%cb%8a",
            "%cc%81",
            "%cd%81",
            "%cc%80",
            "%cc%84",
            "%cc%8c",
            "%e2%80%8b",
            "%e2%80%8c",
            "%e2%80%8d",
            "%e2%80%8e",
            "%e2%80%8f",
            "%e2%80%aa",
            "%e2%80%ab",
            "%e2%80%ac",
            "%e2%80%ad",
            "%e2%80%ae",
            "%ef%bb%bf",
            "%ef%bf%bc",
        ] {
            t = t.replace(from, "");
        }
        for from in [
            "%e2%80%80",
            "%e2%80%81",
            "%e2%80%82",
            "%e2%80%83",
            "%e2%80%84",
            "%e2%80%85",
            "%e2%80%86",
            "%e2%80%87",
            "%e2%80%88",
            "%e2%80%89",
            "%e2%80%8a",
            "%e2%80%a8",
            "%e2%80%a9",
            "%e2%80%af",
        ] {
            t = t.replace(from, "-");
        }
        t = t.replace("%c3%97", "x");
    }
    let t = ENTITY_RE.replace_all(&t, "").into_owned();
    let t = t.replace('.', "-");
    let t = NON_SLUG_RE.replace_all(&t, "").into_owned();
    let t = WS_RE.replace_all(&t, "-").into_owned();
    let t = DASHES_RE.replace_all(&t, "-").into_owned();
    t.trim_matches('-').to_string()
}

/// PHP `strtr( $input, array( $from => $to ) )` with a single pair.
pub fn strtr1(input: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return input.to_string();
    }
    input.replace(from, to)
}

/// PHP `trim( $s, " \t\n" )` (CSS whitespace trim used by the selector helpers).
pub fn css_trim(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t' || c == '\n')
}

/// PHP `trim()` default character set.
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\0' || c == '\x0B')
}

static URL_STRIP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)[^a-z0-9\-~+_.?#=!&;,/:%@$|*'()\[\]\x{80}-\x{10FFFF}]").unwrap());
static PHP_FILE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+?\.php").unwrap());

/// `sanitize_url()` / `esc_url_raw()` (`esc_url( $url, null, 'db' )`).
///
pub fn sanitize_url(ctx: Option<&Ctx>, url: &str) -> String {
    let original_url = url;
    if url.is_empty() {
        return String::new();
    }
    let url = url
        .trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
        .replace(' ', "%20");
    let mut url = URL_STRIP_RE.replace_all(&url, "").into_owned();
    if url.is_empty() {
        return url;
    }
    if !url.to_ascii_lowercase().starts_with("mailto:") {
        // _deep_replace()
        loop {
            let before = url.clone();
            for s in ["%0d", "%0a", "%0D", "%0A"] {
                url = url.replace(s, "");
            }
            if before == url {
                break;
            }
        }
    }
    let mut url = url.replace(";//", "://");
    if !url.contains(':') && !url.starts_with(['/', '#', '?']) && !PHP_FILE_RE.is_match(&url) {
        url = format!("http://{url}");
    }
    if url.contains('[') || url.contains(']') {
        let parsed = wp_parse_url(&url).unwrap_or_default();
        let mut front = String::new();
        if let Some(scheme) = &parsed.scheme {
            front.push_str(scheme);
            front.push_str("://");
        } else if url.starts_with('/') {
            front.push_str("//");
        }
        if let Some(user) = &parsed.user {
            front.push_str(user);
        }
        if let Some(pass) = &parsed.pass {
            front.push(':');
            front.push_str(pass);
        }
        if parsed.user.is_some() || parsed.pass.is_some() {
            front.push('@');
        }
        if let Some(host) = &parsed.host {
            front.push_str(host);
        }
        if let Some(port) = parsed.port {
            front.push_str(&format!(":{port}"));
        }
        // str_replace() with an empty search string leaves the subject unchanged.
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
        let protocols = crate::kses::wp_allowed_protocols(ctx);
        let good = crate::kses::wp_kses_bad_protocol(&url, &protocols);
        if good.to_lowercase() != url.to_lowercase() {
            return String::new();
        }
        good
    };
    match ctx {
        Some(c) => rf_core::hooks::apply_filters_str(
            c,
            "clean_url",
            good,
            &[json!(original_url), json!("db")],
        ),
        None => good,
    }
}

/// The components of a URL as returned by PHP `parse_url()` (the subset used here).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UrlParts {
    pub scheme: Option<String>,
    pub user: Option<String>,
    pub pass: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
}

/// PHP `parse_url()` limited to scheme, user, pass, host and port (`None` = `false`).
pub fn php_parse_url(url: &str) -> Option<UrlParts> {
    let mut parts = UrlParts::default();
    let rest = if let Some(auth) = url.strip_prefix("//") {
        auth
    } else {
        let Some(colon) = url.find(':') else {
            return Some(parts);
        };
        let scheme = &url[..colon];
        let valid = !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.');
        if !valid {
            return Some(parts);
        }
        let after = &url[colon + 1..];
        match after.strip_prefix("//") {
            Some(auth) => {
                parts.scheme = Some(scheme.to_string());
                auth
            }
            None => {
                // "host:port" without a scheme (digits up to the path).
                let end = after.find(['/', '?', '#']).unwrap_or(after.len());
                let port = &after[..end];
                if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
                    let p: u32 = port.parse().ok()?;
                    if p > 65535 {
                        return None;
                    }
                    parts.host = Some(scheme.to_string());
                    parts.port = Some(p as u16);
                } else {
                    parts.scheme = Some(scheme.to_string());
                }
                return Some(parts);
            }
        }
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = &rest[..end];
    let hostport = match auth.rfind('@') {
        Some(at) => {
            let userinfo = &auth[..at];
            match userinfo.find(':') {
                Some(c) => {
                    parts.user = Some(userinfo[..c].to_string());
                    parts.pass = Some(userinfo[c + 1..].to_string());
                }
                None => parts.user = Some(userinfo.to_string()),
            }
            &auth[at + 1..]
        }
        None => auth,
    };
    let (host, port) = if hostport.starts_with('[') && hostport.contains(']') {
        let close = hostport.find(']').unwrap_or(0);
        let after = &hostport[close + 1..];
        (&hostport[..=close], after.strip_prefix(':'))
    } else {
        match hostport.rfind(':') {
            Some(c) => (&hostport[..c], Some(&hostport[c + 1..])),
            None => (hostport, None),
        }
    };
    if let Some(port) = port.filter(|p| !p.is_empty()) {
        if !port.bytes().all(|b| b.is_ascii_digit()) || port.len() > 5 {
            return None;
        }
        let p: u32 = port.parse().ok()?;
        if p > 65535 {
            return None;
        }
        parts.port = Some(p as u16);
    }
    if host.is_empty() {
        if parts.scheme.is_some() {
            return None;
        }
    } else {
        parts.host = Some(host.to_string());
    }
    Some(parts)
}

/// `wp_parse_url( $url )` (protocol-relative and root-relative URLs supported).
pub fn wp_parse_url(url: &str) -> Option<UrlParts> {
    if url.starts_with("//") {
        let mut p = php_parse_url(&format!("placeholder:{url}"))?;
        p.scheme = None;
        Some(p)
    } else if url.starts_with('/') {
        let mut p = php_parse_url(&format!("placeholder://placeholder{url}"))?;
        p.scheme = None;
        p.host = None;
        Some(p)
    } else {
        php_parse_url(url)
    }
}

/// `wp_get_mime_types()` before the `mime_types` filter (extension regex => mime type).
pub const MIME_TYPES: &[(&str, &str)] = &[
    ("jpg|jpeg|jpe", "image/jpeg"),
    ("gif", "image/gif"),
    ("png", "image/png"),
    ("bmp", "image/bmp"),
    ("tiff|tif", "image/tiff"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("ico", "image/x-icon"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("heics", "image/heic-sequence"),
    ("heifs", "image/heif-sequence"),
    ("asf|asx", "video/x-ms-asf"),
    ("wmv", "video/x-ms-wmv"),
    ("wmx", "video/x-ms-wmx"),
    ("wm", "video/x-ms-wm"),
    ("avi", "video/avi"),
    ("divx", "video/divx"),
    ("flv", "video/x-flv"),
    ("mov|qt", "video/quicktime"),
    ("mpeg|mpg|mpe", "video/mpeg"),
    ("mp4|m4v", "video/mp4"),
    ("ogv", "video/ogg"),
    ("webm", "video/webm"),
    ("mkv", "video/x-matroska"),
    ("3gp|3gpp", "video/3gpp"),
    ("3g2|3gp2", "video/3gpp2"),
    ("txt|asc|c|cc|h|srt", "text/plain"),
    ("csv", "text/csv"),
    ("tsv", "text/tab-separated-values"),
    ("ics", "text/calendar"),
    ("rtx", "text/richtext"),
    ("css", "text/css"),
    ("htm|html", "text/html"),
    ("vtt", "text/vtt"),
    ("dfxp", "application/ttaf+xml"),
    ("mp3|m4a|m4b", "audio/mpeg"),
    ("aac", "audio/aac"),
    ("ra|ram", "audio/x-realaudio"),
    ("wav|x-wav", "audio/wav"),
    ("ogg|oga", "audio/ogg"),
    ("flac", "audio/flac"),
    ("mid|midi", "audio/midi"),
    ("wma", "audio/x-ms-wma"),
    ("wax", "audio/x-ms-wax"),
    ("mka", "audio/x-matroska"),
    ("rtf", "application/rtf"),
    ("js", "application/javascript"),
    ("pdf", "application/pdf"),
    ("swf", "application/x-shockwave-flash"),
    ("class", "application/java"),
    ("tar", "application/x-tar"),
    ("zip", "application/zip"),
    ("gz|gzip", "application/x-gzip"),
    ("rar", "application/rar"),
    ("7z", "application/x-7z-compressed"),
    ("exe", "application/x-msdownload"),
    ("psd", "application/octet-stream"),
    ("xcf", "application/octet-stream"),
    ("doc", "application/msword"),
    ("pot|pps|ppt", "application/vnd.ms-powerpoint"),
    ("wri", "application/vnd.ms-write"),
    ("xla|xls|xlt|xlw", "application/vnd.ms-excel"),
    ("mdb", "application/vnd.ms-access"),
    ("mpp", "application/vnd.ms-project"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("docm", "application/vnd.ms-word.document.macroEnabled.12"),
    (
        "dotx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
    ),
    ("dotm", "application/vnd.ms-word.template.macroEnabled.12"),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    ("xlsm", "application/vnd.ms-excel.sheet.macroEnabled.12"),
    (
        "xlsb",
        "application/vnd.ms-excel.sheet.binary.macroEnabled.12",
    ),
    (
        "xltx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
    ),
    ("xltm", "application/vnd.ms-excel.template.macroEnabled.12"),
    ("xlam", "application/vnd.ms-excel.addin.macroEnabled.12"),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    (
        "pptm",
        "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
    ),
    (
        "ppsx",
        "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
    ),
    (
        "ppsm",
        "application/vnd.ms-powerpoint.slideshow.macroEnabled.12",
    ),
    (
        "potx",
        "application/vnd.openxmlformats-officedocument.presentationml.template",
    ),
    (
        "potm",
        "application/vnd.ms-powerpoint.template.macroEnabled.12",
    ),
    (
        "ppam",
        "application/vnd.ms-powerpoint.addin.macroEnabled.12",
    ),
    (
        "sldx",
        "application/vnd.openxmlformats-officedocument.presentationml.slide",
    ),
    (
        "sldm",
        "application/vnd.ms-powerpoint.slide.macroEnabled.12",
    ),
    ("onetoc|onetoc2|onetmp|onepkg", "application/onenote"),
    ("oxps", "application/oxps"),
    ("xps", "application/vnd.ms-xpsdocument"),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("odp", "application/vnd.oasis.opendocument.presentation"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ("odg", "application/vnd.oasis.opendocument.graphics"),
    ("odc", "application/vnd.oasis.opendocument.chart"),
    ("odb", "application/vnd.oasis.opendocument.database"),
    ("odf", "application/vnd.oasis.opendocument.formula"),
    ("wp|wpd", "application/wordperfect"),
    ("key", "application/vnd.apple.keynote"),
    ("numbers", "application/vnd.apple.numbers"),
    ("pages", "application/vnd.apple.pages"),
];

/// `get_allowed_mime_types()`: `wp_get_mime_types()` (with the `mime_types` filter) minus
/// `swf`/`exe`, minus `htm|html`/`js` unless the current user can `unfiltered_html`, then
/// the `upload_mimes` filter.
pub fn get_allowed_mime_types(ctx: Option<&Ctx>) -> Vec<(String, String)> {
    let base: rf_core::Map<String, Value> = MIME_TYPES
        .iter()
        .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
        .collect();
    let mut t = Value::Object(base);
    if let Some(ctx) = ctx {
        t = rf_core::hooks::apply_filters(ctx, "mime_types", t, &[]);
    }
    if let Value::Object(m) = &mut t {
        m.shift_remove("swf");
        m.shift_remove("exe");
        let unfiltered =
            ctx.is_some_and(|c| crate::theme_json::current_user_can(c, "unfiltered_html"));
        if !unfiltered {
            m.shift_remove("htm|html");
            m.shift_remove("js");
        }
    }
    if let Some(ctx) = ctx {
        t = rf_core::hooks::apply_filters(ctx, "upload_mimes", t, &[Value::Null]);
    }
    crate::arr::entries(&t)
        .into_iter()
        .map(|(k, v)| (k, crate::arr::to_str(v)))
        .collect()
}

/// `wp_check_filetype( $filename )['type']` (false when unknown) for the current user.
pub fn wp_check_filetype_type_ctx(ctx: Option<&Ctx>, filename: &str) -> Value {
    // `$` in the PHP pattern also matches before a final newline.
    let name = filename
        .strip_suffix('\n')
        .unwrap_or(filename)
        .to_ascii_lowercase();
    for (exts, mime) in get_allowed_mime_types(ctx) {
        if exts
            .split('|')
            .any(|ext| name.ends_with(&format!(".{}", ext.to_ascii_lowercase())))
        {
            return Value::String(mime);
        }
    }
    Value::Bool(false)
}

/// `wp_check_filetype( $filename )['type']` without a request context (a user without
/// `unfiltered_html`, no filters).
pub fn wp_check_filetype_type(filename: &str) -> Value {
    wp_check_filetype_type_ctx(None, filename)
}

/// Value as `&str` if it is a string.
pub fn vstr(v: &Value) -> Option<&str> {
    v.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kebab() {
        assert_eq!(wp_to_kebab_case("fontFamily"), "font-family");
        assert_eq!(wp_to_kebab_case("x-large"), "x-large");
        assert_eq!(wp_to_kebab_case("2XL"), "2-xl");
        assert_eq!(wp_to_kebab_case("accent-1"), "accent-1");
        assert_eq!(wp_to_kebab_case("Some Thing"), "some-thing");
        assert_eq!(wp_to_kebab_case("primaryColor2"), "primary-color-2");
        assert_eq!(wp_to_kebab_case("ascentOverride"), "ascent-override");
        assert_eq!(wp_to_kebab_case("50"), "50");
        assert_eq!(wp_to_kebab_case("h1"), "h-1");
        assert_eq!(wp_to_kebab_case("my_slug"), "my-slug");
    }

    #[test]
    fn sanitizers() {
        assert_eq!(sanitize_key(None, "Font-Size!"), "font-size");
        assert_eq!(sanitize_html_class(None, "a b%20c", ""), "abc");
        assert_eq!(sanitize_title("rem"), "rem");
        assert_eq!(sanitize_title("P X"), "p-x");
        assert_eq!(wp_strip_all_tags("a <b>c</b>\n d", true), "a c d");
    }
}
