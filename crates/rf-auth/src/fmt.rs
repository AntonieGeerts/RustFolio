//! Formatting helpers rf-auth needs (rf-formatting is a sibling crate and cannot be used).
//!
//! These are faithful-enough ports of the WordPress functions for the inputs the auth
//! layer handles (usernames, emails, application names, URLs built by WordPress). The
//! canonical, exhaustive implementations live in rf-formatting.

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::Ctx;
use rf_core::hooks::{apply_filters, apply_filters_str, has_filter};
use rf_core::json;

/// PHP `strip_tags( $s )` (no allowed tags) — a port of `php_strip_tags_ex()` (same
/// state machine as rf-formatting's copy).
pub fn strip_tags(s: &str) -> String {
    let buf = s.as_bytes();
    let end = buf.len();
    let at = |i: usize| -> u8 { if i < end { buf[i] } else { 0 } };
    let mut out: Vec<u8> = Vec::with_capacity(end);
    let mut p = 0usize;
    let mut depth: i32 = 0;
    let mut in_q: u8 = 0;
    let mut state = 0u8;
    let mut lc: u8 = 0;
    let mut br: i32 = 0;
    let mut is_xml = false;

    while p < end {
        let c = buf[p];
        match state {
            0 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_c_space(at(p + 1)) {
                        out.push(c);
                    } else {
                        lc = b'<';
                        state = 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        out.push(c);
                    }
                }
                _ => out.push(c),
            },
            1 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_c_space(at(p + 1)) {
                        // reg_char_1: nothing (no allowed tags)
                    } else {
                        depth += 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        lc = b'>';
                        if is_xml && p >= 1 && buf[p - 1] == b'-' {
                            // stay in state 1
                        } else {
                            in_q = 0;
                            state = 0;
                            is_xml = false;
                        }
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'!' => {
                    if p >= 1 && buf[p - 1] == b'<' {
                        state = 3;
                        lc = c;
                    }
                }
                b'?'
                    if p >= 1 && buf[p - 1] == b'<' => {
                        br = 0;
                        state = 2;
                    }
                _ => {}
            },
            2 => match c {
                b'(' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b'(';
                        br += 1;
                    }
                }
                b')' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b')';
                        br -= 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else if br == 0 && p >= 1 && lc != b'"' && buf[p - 1] == b'?' {
                        in_q = 0;
                        state = 0;
                    }
                }
                b'"' | b'\'' => {
                    if p >= 1 && buf[p - 1] != b'\\' {
                        if lc == c {
                            lc = 0;
                        } else if lc != b'\\' {
                            lc = c;
                        }
                    }
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'l' | b'L'
                    if p > 4
                        && (buf[p - 1] == b'm' || buf[p - 1] == b'M')
                        && (buf[p - 2] == b'x' || buf[p - 2] == b'X')
                        && buf[p - 3] == b'?'
                        && buf[p - 4] == b'<'
                    => {
                        state = 1;
                        is_xml = true;
                    }
                _ => {}
            },
            3 => match c {
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        in_q = 0;
                        state = 0;
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && buf[p - 1] != b'\\' && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'-' => {
                    if p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'!' {
                        state = 4;
                    }
                }
                b'E' | b'e'
                    if p > 6
                        && buf[p - 1].eq_ignore_ascii_case(&b'p')
                        && buf[p - 2].eq_ignore_ascii_case(&b'y')
                        && buf[p - 3].eq_ignore_ascii_case(&b't')
                        && buf[p - 4].eq_ignore_ascii_case(&b'c')
                        && buf[p - 5].eq_ignore_ascii_case(&b'o')
                        && buf[p - 6].eq_ignore_ascii_case(&b'd')
                    => {
                        state = 1;
                    }
                _ => {}
            },
            _ => {
                // state 4: inside <!-- -->
                if c == b'>' && in_q == 0 && p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'-' {
                    in_q = 0;
                    state = 0;
                }
            }
        }
        p += 1;
    }
    let _ = (lc, br);
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// C `isspace()`.
fn is_c_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

static SCRIPT_STYLE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)<script[^>]*?>.*?</script>|<style[^>]*?>.*?</style>").unwrap());
static BREAKS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").unwrap());

/// `wp_strip_all_tags( $text, $remove_breaks )`.
pub fn wp_strip_all_tags(text: &str, remove_breaks: bool) -> String {
    let t = SCRIPT_STYLE_RE.replace_all(text, "");
    let mut t = strip_tags(&t);
    if remove_breaks {
        t = BREAKS_RE.replace_all(&t, " ").into_owned();
    }
    crate::password::php_trim(&t).to_string()
}

/// `wp_pre_kses_less_than( $content )`: escapes `<` that do not start a complete tag.
pub fn wp_pre_kses_less_than(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        let seg = &rest[pos..];
        // scan for '>' (inclusive) or the next '<' (exclusive) or end
        let mut end = seg.len();
        let mut closed = false;
        for (i, ch) in seg.char_indices().skip(1) {
            if ch == '>' {
                end = i + 1;
                closed = true;
                break;
            }
            if ch == '<' {
                end = i;
                break;
            }
        }
        let m = &seg[..end];
        if closed {
            out.push_str(m);
        } else {
            out.push_str(&rf_core::escape::esc_html(m));
        }
        rest = &seg[end..];
    }
    out.push_str(rest);
    out
}

static PCT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)%[a-f0-9]{2}").unwrap());
static SPACES_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r" +").unwrap());

/// `_sanitize_text_fields( $str, $keep_newlines )`.
pub fn _sanitize_text_fields(s: &str, keep_newlines: bool) -> String {
    let mut filtered = s.to_string();
    if filtered.contains('<') {
        filtered = wp_pre_kses_less_than(&filtered);
        filtered = wp_strip_all_tags(&filtered, false);
        filtered = filtered.replace("<\n", "&lt;\n");
    }
    if !keep_newlines {
        filtered = BREAKS_RE.replace_all(&filtered, " ").into_owned();
    }
    filtered = crate::password::php_trim(&filtered).to_string();
    let mut found = false;
    while let Some(m) = PCT_RE.find(&filtered) {
        let pat = m.as_str().to_string();
        filtered = filtered.replace(&pat, "");
        found = true;
    }
    if found {
        filtered = crate::password::php_trim(&SPACES_RE.replace_all(&filtered, " ")).to_string();
    }
    filtered
}

/// `sanitize_text_field( $str )` with the `sanitize_text_field` filter.
pub fn sanitize_text_field(ctx: &Ctx, s: &str) -> String {
    let f = _sanitize_text_fields(s, false);
    if !has_filter(ctx, "sanitize_text_field") {
        return f;
    }
    apply_filters_str(ctx, "sanitize_text_field", f, &[json!(s)])
}

/// `remove_accents( $text, $locale )` (UTF-8 path): NFC-normalizes the text, then
/// replaces characters with the WordPress 7.1.5 `$chars` table, including the
/// locale-specific overrides for `de*`, `da_DK`, `ca` and `sr_RS`/`bs_BA`. Other
/// characters (CJK, Greek, Arabic, ...) are left untouched, like in PHP.
pub fn remove_accents_locale(text: &str, locale: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    use unicode_normalization::UnicodeNormalization;
    let text: String = if unicode_normalization::is_nfc(text) {
        text.to_string()
    } else {
        text.nfc().collect()
    };
    let text = if locale == "ca" {
        text.replace("l\u{b7}l", "ll")
    } else {
        text
    };
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let over: Option<&str> = if locale.starts_with("de") {
            match ch {
                '\u{c4}' => Some("Ae"),
                '\u{e4}' => Some("ae"),
                '\u{d6}' => Some("Oe"),
                '\u{f6}' => Some("oe"),
                '\u{dc}' => Some("Ue"),
                '\u{fc}' => Some("ue"),
                '\u{1e9e}' => Some("SS"),
                '\u{df}' => Some("ss"),
                _ => None,
            }
        } else if locale == "da_DK" {
            match ch {
                '\u{c6}' => Some("Ae"),
                '\u{e6}' => Some("ae"),
                '\u{d8}' => Some("Oe"),
                '\u{f8}' => Some("oe"),
                '\u{c5}' => Some("Aa"),
                '\u{e5}' => Some("aa"),
                _ => None,
            }
        } else if locale == "sr_RS" || locale == "bs_BA" {
            match ch {
                '\u{110}' => Some("DJ"),
                '\u{111}' => Some("dj"),
                _ => None,
            }
        } else {
            None
        };
        match over.or_else(|| crate::fmt_data::accent_replacement(ch)) {
            Some(r) => out.push_str(r),
            None => out.push(ch),
        }
    }
    out
}

/// `remove_accents( $text )` with the current locale (`get_locale()`).
pub fn remove_accents(ctx: &Ctx, text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    remove_accents_locale(text, &crate::users::get_locale(ctx))
}

static PCT_ENC_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"%([a-fA-F0-9][a-fA-F0-9])").unwrap());
static ENTITY_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"&.+?;").unwrap());
static STRICT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[^a-z0-9 _.\-@]").unwrap());
// PCRE `\s` without the `u` modifier: ASCII whitespace only.
static WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\t\n\x0B\x0C\r ]+").unwrap());

/// `sanitize_user( $username, $strict )` with the `sanitize_user` filter.
pub fn sanitize_user(ctx: &Ctx, username: &str, strict: bool) -> String {
    let raw = username;
    let mut u = wp_strip_all_tags(username, false);
    u = remove_accents(ctx, &u);
    u = PCT_ENC_RE.replace_all(&u, "").into_owned();
    u = ENTITY_RE.replace_all(&u, "").into_owned();
    if strict {
        u = STRICT_RE.replace_all(&u, "").into_owned();
    }
    u = crate::password::php_trim(&u).to_string();
    u = WS_RE.replace_all(&u, " ").into_owned();
    if !has_filter(ctx, "sanitize_user") {
        return u;
    }
    apply_filters_str(ctx, "sanitize_user", u, &[json!(raw), json!(strict)])
}

static LOCAL_RE: Lazy<Regex> =
    // PCRE's `$` also matches before a final newline.
    Lazy::new(|| Regex::new(r"^[a-zA-Z0-9!#$%&'*+/=?^_`{|}~.\-]+\n?$").unwrap());
static SUB_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+$").unwrap());

/// `is_email( $email )` — returns the email when valid. Filter: `is_email`.
pub fn is_email(ctx: &Ctx, email: &str) -> Option<String> {
    let res = |ok: bool, ctxt: Option<&str>| -> Option<String> {
        let v = if ok { json!(email) } else { json!(false) };
        let v = if has_filter(ctx, "is_email") {
            apply_filters(ctx, "is_email", v, &[json!(email), json!(ctxt)])
        } else {
            v
        };
        match v {
            rf_core::Value::String(s) if !s.is_empty() => Some(s),
            _ => None,
        }
    };
    if email.len() < 6 {
        return res(false, Some("email_too_short"));
    }
    if email.get(1..).and_then(|r| r.find('@')).is_none() { return res(false, Some("email_no_at")) }
    let (local, domain) = email.split_once('@').unwrap_or((email, ""));
    if !LOCAL_RE.is_match(local) {
        return res(false, Some("local_invalid_chars"));
    }
    if domain.contains("..") {
        return res(false, Some("domain_period_sequence"));
    }
    if domain.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B', '.']) != domain {
        return res(false, Some("domain_period_limits"));
    }
    let subs: Vec<&str> = domain.split('.').collect();
    if subs.len() < 2 {
        return res(false, Some("domain_no_periods"));
    }
    for sub in subs {
        if sub.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B', '-']) != sub {
            return res(false, Some("sub_hyphen_limits"));
        }
        if !SUB_RE.is_match(sub) {
            return res(false, Some("sub_invalid_chars"));
        }
    }
    res(true, None)
}

/// PHP `htmlspecialchars( $s )` (PHP 8.1 defaults: ENT_QUOTES | ENT_SUBSTITUTE, double-encoding).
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

/// `wp_specialchars_decode()` quote styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteStyle {
    /// `ENT_NOQUOTES` (the default).
    NoQuotes,
    /// `ENT_COMPAT` (double quotes).
    Compat,
    /// `ENT_QUOTES` (single and double quotes).
    Quotes,
}

static SPC_SINGLE_DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#0*39;").unwrap());
static SPC_SINGLE_HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#x0*27;").unwrap());
static SPC_DOUBLE_DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#0*34;").unwrap());
static SPC_DOUBLE_HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#x0*22;").unwrap());
static SPC_LT: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#0*60;").unwrap());
static SPC_GT: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#0*62;").unwrap());
static SPC_AMP_DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#0*38;").unwrap());
static SPC_AMP_HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#x0*26;").unwrap());

/// `wp_specialchars_decode( $text, $quote_style )`: decodes `&lt; &gt; &amp;` (and their
/// numeric forms), plus quotes for `ENT_COMPAT`/`ENT_QUOTES`. Other entities stay.
pub fn wp_specialchars_decode(text: &str, quote_style: QuoteStyle) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let single = matches!(quote_style, QuoteStyle::Quotes);
    let double = matches!(quote_style, QuoteStyle::Quotes | QuoteStyle::Compat);
    // Remove zero padding on numeric entities (the `$translation_preg` step).
    let mut s = text.to_string();
    if single {
        s = SPC_SINGLE_DEC.replace_all(&s, "&#039;").into_owned();
        s = SPC_SINGLE_HEX.replace_all(&s, "&#x27;").into_owned();
    }
    if double {
        s = SPC_DOUBLE_DEC.replace_all(&s, "&#034;").into_owned();
        s = SPC_DOUBLE_HEX.replace_all(&s, "&#x22;").into_owned();
    }
    s = SPC_LT.replace_all(&s, "&#060;").into_owned();
    s = SPC_GT.replace_all(&s, "&#062;").into_owned();
    s = SPC_AMP_DEC.replace_all(&s, "&#038;").into_owned();
    s = SPC_AMP_HEX.replace_all(&s, "&#x26;").into_owned();
    // strtr() with the translation table (longest key first).
    let mut table: Vec<(&str, &str)> = Vec::new();
    if single {
        table.extend([("&#039;", "'"), ("&#x27;", "'")]);
    }
    if double {
        table.extend([("&quot;", "\""), ("&#034;", "\""), ("&#x22;", "\"")]);
    }
    table.extend([
        ("&lt;", "<"),
        ("&#060;", "<"),
        ("&gt;", ">"),
        ("&#062;", ">"),
        ("&amp;", "&"),
        ("&#038;", "&"),
        ("&#x26;", "&"),
    ]);
    table.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    'outer: while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let seg = &rest[pos..];
        for (from, to) in &table {
            if let Some(after) = seg.strip_prefix(from) {
                out.push_str(to);
                rest = after;
                continue 'outer;
            }
        }
        out.push('&');
        rest = &seg[1..];
    }
    out.push_str(rest);
    out
}

/// `wp_specialchars_decode( $text, ENT_QUOTES )`.
pub fn wp_specialchars_decode_quotes(text: &str) -> String {
    wp_specialchars_decode(text, QuoteStyle::Quotes)
}

/// Protocols allowed in URLs (`wp_allowed_protocols()` defaults).
pub const ALLOWED_PROTOCOLS: [&str; 22] = [
    "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp",
    "feed", "telnet", "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
];

static URL_STRIP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)[^a-z0-9\-~+_.?#=!&;,/:%@$|*'()\[\]\x{80}-\x{10FFFF}]").unwrap());
static PHP_FILE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+?\.php").unwrap());

fn deep_replace(search: &[&str], subject: &str) -> String {
    let mut s = subject.to_string();
    loop {
        let mut found = false;
        for n in search {
            if s.contains(n) {
                s = s.replace(n, "");
                found = true;
            }
        }
        if !found {
            return s;
        }
    }
}

static ENT_DEC_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"&amp;#(0*[1-9][0-9]{0,6});").unwrap());
static ENT_HEX_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"&amp;#[Xx](0*[1-9A-Fa-f][0-9A-Fa-f]{0,5});").unwrap());
static ENT_NAMED_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"&amp;([A-Za-z]{2,8}[0-9]{0,2});").unwrap());

/// `valid_unicode( $i )`.
pub fn valid_unicode(i: i64) -> bool {
    i == 0x9
        || i == 0xA
        || i == 0xD
        || (0x20..=0xD7FF).contains(&i)
        || (0xE000..=0xFFFD).contains(&i)
        || (0x10000..=0x10FFFF).contains(&i)
}

/// `wp_kses_normalize_entities( $content )` (HTML context): `&` → `&amp;` except for
/// valid numeric entities and the named entities in `$allowedentitynames`.
pub fn wp_kses_normalize_entities(content: &str) -> String {
    let s = content.replace('&', "&amp;");
    let s = ENT_DEC_RE.replace_all(&s, |c: &regex::Captures| {
        let i = &c[1];
        if valid_unicode(i.parse::<i64>().unwrap_or(0)) {
            format!("&#{:0>3};", i.trim_start_matches('0'))
        } else {
            format!("&amp;#{i};")
        }
    });
    let s = ENT_HEX_RE.replace_all(&s, |c: &regex::Captures| {
        let h = &c[1];
        if valid_unicode(i64::from_str_radix(h, 16).unwrap_or(0)) {
            format!("&#x{};", h.trim_start_matches('0'))
        } else {
            format!("&amp;#x{h};")
        }
    });
    ENT_NAMED_RE
        .replace_all(&s, |c: &regex::Captures| {
            let n = &c[1];
            if crate::fmt_data::ALLOWED_ENTITY_NAMES.contains(&n) {
                format!("&{n};")
            } else {
                format!("&amp;{n};")
            }
        })
        .into_owned()
}

static NO_NULL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\x00-\x08\x0B\x0C\x0E-\x1F]").unwrap());
static SLASH_ZERO_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\\+0+").unwrap());

/// `wp_kses_no_null( $content )` (`slash_zero` = remove).
pub fn wp_kses_no_null(content: &str) -> String {
    let s = NO_NULL_RE.replace_all(content, "");
    SLASH_ZERO_RE.replace_all(&s, "").into_owned()
}

/// Length of `&#0*<dec>` / `&#x0*<hex>` (case-insensitive) at the start of `s`, if present.
fn colon_entity_prefix(s: &[u8], semicolon: bool) -> Option<usize> {
    if s.len() < 3 || s[0] != b'&' || s[1] != b'#' {
        return None;
    }
    let (hex, mut i) = if s[2] == b'x' || s[2] == b'X' {
        (true, 3)
    } else {
        (false, 2)
    };
    while s.get(i) == Some(&b'0') {
        i += 1;
    }
    let digits: &[u8] = if hex { b"3a" } else { b"58" };
    let tail = s.get(i..i + 2)?;
    if !tail.eq_ignore_ascii_case(digits) {
        return None;
    }
    i += 2;
    if semicolon {
        return (s.get(i) == Some(&b';')).then_some(i + 1);
    }
    Some(i)
}

/// `wp_kses_bad_protocol_once()`'s preparation: add the missing `;` to `&#58` / `&#x3a`.
fn add_colon_entity_semicolons(content: &str) -> String {
    let b = content.as_bytes();
    let mut out = Vec::with_capacity(b.len() + 4);
    let mut i = 0;
    while i < b.len() {
        if let Some(len) = colon_entity_prefix(&b[i..], false) {
            let hex = matches!(b[i + 2], b'x' | b'X');
            let next = b.get(i + len).copied();
            let blocks = match next {
                Some(c) if hex => c == b';' || c.is_ascii_hexdigit(),
                Some(c) => c == b';' || c.is_ascii_digit(),
                None => false,
            };
            out.extend_from_slice(&b[i..i + len]);
            if !blocks {
                out.push(b';');
            }
            i += len;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// `preg_split( '/:|&#0*58;|&#x0*3a;|&colon;/i', $content, 2 )`.
fn split_protocol(content: &str) -> Option<(&str, &str)> {
    let b = content.as_bytes();
    for i in 0..b.len() {
        if b[i] == b':' {
            return Some((&content[..i], &content[i + 1..]));
        }
        if b[i] == b'&' {
            if let Some(len) = colon_entity_prefix(&b[i..], true) {
                return Some((&content[..i], &content[i + len..]));
            }
            if b.get(i..i + 7).is_some_and(|t| t.eq_ignore_ascii_case(b"&colon;")) {
                return Some((&content[..i], &content[i + 7..]));
            }
        }
    }
    None
}

/// `wp_kses_decode_entities()` (numeric entities only; non-ASCII code points become a
/// placeholder byte like PHP's `chr()` would produce garbage).
fn kses_decode_numeric(s: &str) -> String {
    static DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#([0-9]+);").unwrap());
    static HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#[Xx]([0-9A-Fa-f]+);").unwrap());
    let chr = |n: u64| -> String {
        let b = (n % 256) as u8;
        if b.is_ascii() {
            (b as char).to_string()
        } else {
            "\u{FFFD}".into()
        }
    };
    let s = DEC.replace_all(s, |c: &regex::Captures| chr(c[1].parse::<u64>().unwrap_or(0)));
    HEX.replace_all(&s, |c: &regex::Captures| {
        chr(u64::from_str_radix(&c[1], 16).unwrap_or(0))
    })
    .into_owned()
}

/// `wp_kses_bad_protocol_once2( $scheme, $allowed_protocols )`.
fn bad_protocol_once2(scheme: &str, allowed: &[&str]) -> String {
    let s = kses_decode_numeric(scheme);
    let s: String = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r'))
        .collect();
    let s = wp_kses_no_null(&s).to_ascii_lowercase();
    if allowed.iter().any(|p| p.to_ascii_lowercase() == s) {
        format!("{s}:")
    } else {
        String::new()
    }
}

/// `wp_kses_bad_protocol_once( $content, $allowed_protocols, $count )`.
fn bad_protocol_once(content: &str, allowed: &[&str], count: u32) -> String {
    let content = add_colon_entity_semicolons(content);
    let Some((scheme, rest)) = split_protocol(&content) else {
        return content;
    };
    if scheme.contains("/?") {
        return content;
    }
    let mut rest = crate::password::php_trim(rest).to_string();
    let protocol = bad_protocol_once2(scheme, allowed);
    if protocol == "feed:" {
        if count > 2 {
            return String::new();
        }
        rest = bad_protocol_once(&rest, allowed, count + 1);
        if rest.is_empty() || rest == "0" {
            return rest;
        }
    }
    format!("{protocol}{rest}")
}

/// `wp_kses_bad_protocol( $content, $allowed_protocols )`.
pub fn wp_kses_bad_protocol(content: &str, allowed: &[&str]) -> String {
    let mut content = wp_kses_no_null(content);
    if (content.starts_with("https://") && allowed.contains(&"https"))
        || (content.starts_with("http://") && allowed.contains(&"http"))
    {
        return content;
    }
    let mut iterations = 0;
    loop {
        let original = content.clone();
        content = bad_protocol_once(&content, allowed, 1);
        iterations += 1;
        if original == content {
            return content;
        }
        if iterations >= 6 {
            return String::new();
        }
    }
}

/// `wp_allowed_protocols()` (with the `kses_allowed_protocols` filter).
pub fn wp_allowed_protocols(ctx: &Ctx) -> Vec<String> {
    let defaults: Vec<String> = ALLOWED_PROTOCOLS.iter().map(|s| s.to_string()).collect();
    if !has_filter(ctx, "kses_allowed_protocols") {
        return defaults;
    }
    let v = apply_filters(ctx, "kses_allowed_protocols", json!(defaults), &[]);
    let mut out: Vec<String> = Vec::new();
    let items: Vec<rf_core::Value> = match v {
        rf_core::Value::Array(a) => a,
        rf_core::Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        other => vec![other],
    };
    for p in items.iter().map(rf_core::php::to_php_string) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// `esc_url( $url, null, $context )`: `display = true` is esc_url(), false is
/// `sanitize_url()`/`esc_url_raw()`. Filter `clean_url`.
pub fn esc_url_ctx(ctx: &Ctx, url: &str, display: bool) -> String {
    let original = url;
    if url.is_empty() {
        return String::new();
    }
    let mut u = url
        .trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
        .replace(' ', "%20");
    u = URL_STRIP_RE.replace_all(&u, "").into_owned();
    if u.is_empty() {
        return u;
    }
    if !u
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("mailto:"))
    {
        u = deep_replace(&["%0d", "%0a", "%0D", "%0A"], &u);
    }
    u = u.replace(";//", "://");
    if !u.contains(':') && !u.starts_with(['/', '#', '?']) && !PHP_FILE_RE.is_match(&u) {
        u = format!("http://{u}");
    }
    if display {
        u = wp_kses_normalize_entities(&u);
        u = u.replace("&amp;", "&#038;").replace('\'', "&#039;");
    }
    if u.contains(['[', ']']) {
        let parsed = parse_url(&u).unwrap_or_default();
        let mut front = String::new();
        if let Some(s) = &parsed.scheme {
            front.push_str(s);
            front.push_str("://");
        } else if u.starts_with('/') {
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
        if let Some(h) = &parsed.host {
            front.push_str(h);
        }
        if let Some(p) = &parsed.port {
            front.push(':');
            front.push_str(p);
        }
        // PHP's str_replace() with an empty search string returns the subject unchanged.
        let end_dirty = if front.is_empty() {
            u.clone()
        } else {
            u.replace(&front, "")
        };
        let end_clean = end_dirty.replace('[', "%5B").replace(']', "%5D");
        if !end_dirty.is_empty() {
            u = u.replace(&end_dirty, &end_clean);
        }
    }
    let good = if u.starts_with('/') {
        u
    } else {
        let protocols = wp_allowed_protocols(ctx);
        let list: Vec<&str> = protocols.iter().map(String::as_str).collect();
        let good = wp_kses_bad_protocol(&u, &list);
        if !good.eq_ignore_ascii_case(&u) {
            return String::new();
        }
        good
    };
    if !has_filter(ctx, "clean_url") {
        return good;
    }
    apply_filters_str(
        ctx,
        "clean_url",
        good,
        &[
            json!(original),
            json!(if display { "display" } else { "db" }),
        ],
    )
}

/// `esc_url( $url )`.
pub fn esc_url(ctx: &Ctx, url: &str) -> String {
    esc_url_ctx(ctx, url, true)
}

/// `sanitize_url( $url )` / `esc_url_raw()`.
pub fn sanitize_url(ctx: &Ctx, url: &str) -> String {
    esc_url_ctx(ctx, url, false)
}

/// `urlencode_deep()` for parsed query values.
fn urlencode_deep(v: &rf_core::Value) -> rf_core::Value {
    use rf_core::Value;
    match v {
        Value::Array(a) => Value::Array(a.iter().map(urlencode_deep).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), urlencode_deep(v)))
                .collect(),
        ),
        other => Value::String(rf_core::util::urlencode(&rf_core::php::to_php_string(other))),
    }
}

/// `_http_build_query( $data, null, '&', '', false )` (no encoding; nested keys become
/// `key%5Bsub%5D`; null values skipped, false → `0`).
fn http_build_query_raw(pairs: &[(String, rf_core::Value)], key: &str, out: &mut Vec<String>) {
    use rf_core::Value;
    for (k, v) in pairs {
        let k = if key.is_empty() {
            k.clone()
        } else {
            format!("{key}%5B{k}%5D")
        };
        match v {
            Value::Null => {}
            Value::Bool(false) => out.push(format!("{k}=0")),
            Value::Array(a) => {
                let sub: Vec<(String, Value)> = a
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i.to_string(), v.clone()))
                    .collect();
                http_build_query_raw(&sub, &k, out);
            }
            Value::Object(m) => {
                let sub: Vec<(String, Value)> =
                    m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                http_build_query_raw(&sub, &k, out);
            }
            other => out.push(format!("{k}={}", rf_core::php::to_php_string(other))),
        }
    }
}

static EMPTY_VALUE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"=(&|$)").unwrap());

/// `add_query_arg( $args, $uri )`, a faithful port: the existing query is parsed with
/// `parse_str()` and re-encoded with `urlencode_deep()` (so `s[x]=1` becomes `s%5Bx%5D=1` and
/// `%20` becomes `+`), new values are inserted verbatim, `None` (PHP `false`) removes a key,
/// and `key=` collapses to `key`.
pub fn add_query_arg(args: &[(&str, Option<&str>)], uri: &str) -> String {
    use rf_core::Value;
    let (uri, frag) = match uri.find('#') {
        Some(i) => (&uri[..i], &uri[i..]),
        None => (uri, ""),
    };
    // The protocol is re-added as the lowercase literal, like PHP.
    let (protocol, uri) = if uri.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        ("http://", &uri[7..])
    } else if uri.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        ("https://", &uri[8..])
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
    let mut qs: Vec<(String, Value)> = match rf_core::http::parse_str(query) {
        Value::Object(m) => m.into_iter().collect(),
        Value::Array(a) => a
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Vec::new(),
    };
    for (_, v) in qs.iter_mut() {
        *v = urlencode_deep(v);
    }
    for (k, v) in args {
        let v = match v {
            Some(v) => Value::String((*v).to_string()),
            None => Value::Bool(false),
        };
        match qs.iter_mut().find(|(ek, _)| ek == k) {
            Some(slot) => slot.1 = v,
            None => qs.push((k.to_string(), v)),
        }
    }
    qs.retain(|(_, v)| *v != Value::Bool(false));
    let mut parts = Vec::new();
    http_build_query_raw(&qs, "", &mut parts);
    let ret = parts.join("&");
    let ret = ret.trim_matches('?');
    let ret = EMPTY_VALUE_RE.replace_all(ret, "${1}");
    let ret = format!("{protocol}{base}{ret}{frag}");
    ret.trim_end_matches('?').replace("?#", "#")
}

/// `remove_query_arg( $keys, $uri )`.
pub fn remove_query_arg(keys: &[&str], uri: &str) -> String {
    let args: Vec<(&str, Option<&str>)> = keys.iter().map(|k| (*k, None)).collect();
    add_query_arg(&args, uri)
}

/// PHP `chunk_split( $s, $len, $end )`.
pub fn chunk_split(s: &str, len: usize, end: &str) -> String {
    let mut out = String::new();
    let b: Vec<char> = s.chars().collect();
    for chunk in b.chunks(len.max(1)) {
        out.extend(chunk);
        out.push_str(end);
    }
    out
}

/// PHP `parse_url()` components (subset sufficient for redirect validation).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ParsedUrl {
    pub scheme: Option<String>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub user: Option<String>,
    pub pass: Option<String>,
    pub path: Option<String>,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

/// PHP `parse_url( $url )` (returns None where PHP returns false).
pub fn parse_url(url: &str) -> Option<ParsedUrl> {
    let mut p = ParsedUrl::default();
    let mut rest = url;
    if let Some(i) = rest.find('#') {
        p.fragment = Some(rest[i + 1..].to_string());
        rest = &rest[..i];
    }
    if let Some(i) = rest.find('?') {
        p.query = Some(rest[i + 1..].to_string());
        rest = &rest[..i];
    }
    // scheme
    if let Some(i) = rest.find(':') {
        let sch = &rest[..i];
        if !sch.is_empty()
            && sch
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            let after = &rest[i + 1..];
            // "host:port" without scheme: PHP treats digits-only after ':' as port
            if !after.starts_with("//")
                && !after.is_empty()
                && after.chars().all(|c| c.is_ascii_digit())
            {
                p.host = Some(sch.to_string());
                p.port = Some(after.to_string());
                return Some(p);
            }
            p.scheme = Some(sch.to_string());
            rest = after;
        }
    }
    if let Some(auth_rest) = rest.strip_prefix("//") {
        let (authority, path) = match auth_rest.find('/') {
            Some(j) => (&auth_rest[..j], &auth_rest[j..]),
            None => (auth_rest, ""),
        };
        let mut hostport = authority;
        if let Some(at) = authority.rfind('@') {
            let userinfo = &authority[..at];
            hostport = &authority[at + 1..];
            match userinfo.split_once(':') {
                Some((u, pw)) => {
                    p.user = Some(u.to_string());
                    p.pass = Some(pw.to_string());
                }
                None => p.user = Some(userinfo.to_string()),
            }
        }
        if let Some(stripped) = hostport.strip_prefix('[') {
            {
                let end = stripped.find(']')?;
                p.host = Some(format!("[{}]", &stripped[..end]));
                if let Some(port) = stripped[end + 1..].strip_prefix(':')
                    && !port.is_empty() {
                        p.port = Some(port.to_string());
                    }
            }
        } else if let Some((h, port)) = hostport.rsplit_once(':') {
            if !port.is_empty() {
                if !port.chars().all(|c| c.is_ascii_digit()) || port.len() > 5 {
                    return None;
                }
                p.port = Some(port.to_string());
            }
            p.host = Some(h.to_string());
        } else if !hostport.is_empty() {
            p.host = Some(hostport.to_string());
        } else if p.scheme.is_some() && p.scheme.as_deref() != Some("file") {
            return None;
        }
        if !path.is_empty() {
            p.path = Some(path.to_string());
        }
    } else if !rest.is_empty() {
        p.path = Some(rest.to_string());
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx::cli(rf_core::testing::offline_app())
    }

    #[test]
    fn sanitize_matches_wp_php() {
        let c = ctx();
        // wp-php: sanitize_text_field(" a\tb  <b>c</b> %41x \n") → "a b c x"
        assert_eq!(
            sanitize_text_field(&c, " a\tb  <b>c</b> %41x \n"),
            "a b c x"
        );
        assert_eq!(sanitize_text_field(&c, " My <b>App</b>\n x "), "My App x");
        // wp-php: sanitize_user(" <b>Jöhn</b>  Doe%20 &amp; ") → "John Doe"
        assert_eq!(
            sanitize_user(&c, " <b>Jöhn</b>  Doe%20 &amp; ", false),
            "John Doe"
        );
        assert_eq!(sanitize_user(&c, "admin", false), "admin");
        assert_eq!(
            wp_strip_all_tags("a<script>x</script>b <i>c</i>", false),
            "ab c"
        );
        assert_eq!(wp_pre_kses_less_than("a < b <i>c</i>"), "a &lt; b <i>c</i>");
    }

    #[test]
    fn email_validation() {
        let c = ctx();
        assert_eq!(
            is_email(&c, "admin@example.com").as_deref(),
            Some("admin@example.com")
        );
        assert!(is_email(&c, "admin").is_none());
        assert!(is_email(&c, "@example.com").is_none());
        assert!(is_email(&c, "a@b").is_none());
        assert!(is_email(&c, "a@-b.com").is_none());
    }

    #[test]
    fn urls() {
        let c = ctx();
        assert_eq!(
            esc_url(&c, "http://x.com/a b?c=1&d=2"),
            "http://x.com/a%20b?c=1&#038;d=2"
        );
        assert_eq!(
            esc_url(&c, "/wp-admin/post.php?post=1&action=edit"),
            "/wp-admin/post.php?post=1&#038;action=edit"
        );
        assert_eq!(esc_url(&c, "javascript:alert(1)"), "");
        assert_eq!(
            sanitize_url(&c, "http://x.com/?a=1&b=2"),
            "http://x.com/?a=1&b=2"
        );
        assert_eq!(esc_url(&c, "example.com/x"), "http://example.com/x");
        let p = parse_url("http://u:p@Host.com:8080/a/b?q=1#f").unwrap();
        assert_eq!(p.scheme.as_deref(), Some("http"));
        assert_eq!(p.host.as_deref(), Some("Host.com"));
        assert_eq!(p.port.as_deref(), Some("8080"));
        assert_eq!(p.user.as_deref(), Some("u"));
        assert_eq!(p.path.as_deref(), Some("/a/b"));
        assert_eq!(parse_url("/x/y").unwrap().path.as_deref(), Some("/x/y"));
        assert_eq!(
            chunk_split("WR8KCiI7PApQv9fnqKf62Jl0", 4, " ").trim(),
            "WR8K CiI7 PApQ v9fn qKf6 2Jl0"
        );
        assert_eq!(
            wp_specialchars_decode_quotes("A &amp; B &#039;C&#039; &lt;"),
            "A & B 'C' <"
        );
    }

    #[test]
    fn esc_url_matches_wp_php() {
        let c = ctx();
        // wp-php: json_encode(array($c, esc_url($c), esc_url_raw($c)))
        let cases: &[(&str, &str, &str)] = &[
            (
                "HTTP://Example.com/a[b]?c[]=1&d=2",
                "http://Example.com/a%5Bb%5D?c%5B%5D=1&#038;d=2",
                "http://Example.com/a%5Bb%5D?c%5B%5D=1&d=2",
            ),
            (
                "/wp-admin/edit.php?s[x]=1&a=b'c",
                "/wp-admin/edit.php?s%5Bx%5D=1&#038;a=b&#039;c",
                "/wp-admin/edit.php?s%5Bx%5D=1&a=b'c",
            ),
            ("a.b:c/x", "", ""),
            (
                "?x=&copy;&foo;&#39;&#x27;&#0;&#65;&amp;",
                "?x=&copy;&#038;foo;&#039;&#x27;&#038;#0;&#065;&#038;",
                "?x=&copy;&foo;&#39;&#x27;&#0;&#65;&amp;",
            ),
            (
                "http://[::1]:8080/a[1]",
                "http://[::1]:8080/a%5B1%5D",
                "http://[::1]:8080/a%5B1%5D",
            ),
            ("Javascript:alert(1)", "", ""),
            ("mailto:a@b.c?x=%0d", "mailto:a@b.c?x=%0d", "mailto:a@b.c?x=%0d"),
            ("foo.php?a=1", "foo.php?a=1", "foo.php?a=1"),
            ("//x.com/[a]", "//x.com/%5Ba%5D", "//x.com/%5Ba%5D"),
            (
                "http://u:p@h.com/[x]",
                "http://u:p@h.com/%5Bx%5D",
                "http://u:p@h.com/%5Bx%5D",
            ),
            ("tel:+123", "tel:+123", "tel:+123"),
            ("test", "http://test", "http://test"),
            ("#a[b]", "#a%5Bb%5D", "#a%5Bb%5D"),
            ("http://x.com/?a=%0%0dd", "http://x.com/?a=", "http://x.com/?a="),
            ("?a=b:c", "", ""),
            (
                "feed:feed:http://x.com",
                "feed:feed:http://x.com",
                "feed:feed:http://x.com",
            ),
            ("feed:javascript:x", "", ""),
            ("jav&#x3a;ascript:x", "", ""),
            ("jav&#58ascript:x", "", ""),
            ("&colon;x", "http://&#038;colon;x", "http://&colon;x"),
            (
                "http://x.com/?q=a&amp;b&#60;&#x3C;",
                "http://x.com/?q=a&#038;b&#060;&#x3C;",
                "http://x.com/?q=a&amp;b&#60;&#x3C;",
            ),
        ];
        for (input, display, raw) in cases {
            assert_eq!(esc_url(&c, input), *display, "esc_url({input:?})");
            assert_eq!(sanitize_url(&c, input), *raw, "esc_url_raw({input:?})");
        }
    }

    #[test]
    fn remove_accents_and_sanitize_user_match_wp_php() {
        let c = ctx();
        // wp-php: sanitize_user(...), remove_accents(...)
        assert_eq!(sanitize_user(&c, "한국어 user", false), "한국어 user");
        assert_eq!(sanitize_user(&c, "a\u{a0}b  c", false), "a\u{a0}b c");
        assert_eq!(
            sanitize_user(&c, "Ærøskøbing Straße ĳ ﬁ ǅ Ǆ", false),
            "AEroskobing Strase ij ﬁ ǅ Ǆ"
        );
        assert_eq!(
            remove_accents_locale(
                "Ärger über Öl ß ẞ ŉ Ŀ ș ț Ș Ț ơ Ư ǎ Ǘ ā ē ğ İ ı ſ € £ ª º ¿",
                "en_US"
            ),
            "Arger uber Ol s ẞ n L s t S T o U a U a e g I i s E  a o ¿"
        );
        assert_eq!(
            remove_accents_locale("Ήλιος ﺂ دى हिं", "en_US"),
            "Ήλιος ﺂ دى हिं"
        );
        assert_eq!(
            remove_accents_locale("Ärger über Öl ß ẞ", "de_DE"),
            "Aerger ueber Oel ss SS"
        );
        assert_eq!(remove_accents_locale("Æøå Ł", "da_DK"), "Aeoeaa L");
        assert_eq!(remove_accents_locale("col·legi", "ca"), "collegi");
        assert_eq!(remove_accents_locale("Đorđe", "sr_RS"), "DJordje");
    }

    #[test]
    fn specialchars_decode_matches_wp_php() {
        let s = "&#60; &#x3c; &#0038; &#x26; &quot; &#39; &lt;b&gt; &amp;amp; &copy;";
        assert_eq!(
            wp_specialchars_decode(s, QuoteStyle::NoQuotes),
            "< &#x3c; & & &quot; &#39; <b> &amp; &copy;"
        );
        let s = "&#60; &#x3c; &#0038; &#x26; &quot; &#39; &#x22; &#34; &lt;b&gt; &amp;amp; &copy;";
        assert_eq!(
            wp_specialchars_decode(s, QuoteStyle::Quotes),
            "< &#x3c; & & \" ' \" \" <b> &amp; &copy;"
        );
    }

    #[test]
    fn sanitizers_match_wp_php_table() {
        let c = ctx();
        // wp-php: array( $x, sanitize_text_field( $x ), sanitize_user( $x ), sanitize_user( $x, true ) )
        let cases: &[(&str, &str, &str, &str)] = &[
            ("a < b", "a &lt; b", "a < b", "a b"),
            ("<3 love", "&lt;3 love", "", ""),
            ("x%zz y%AB", "x%zz y", "x%zz y", "xzz y"),
            ("tab\tsep", "tab sep", "tab sep", "tabsep"),
            ("  multiple   spaces  ", "multiple spaces", "multiple spaces", "multiple spaces"),
            ("line\nbreak", "line break", "line break", "linebreak"),
            ("<!-- c -->x", "x", "x", "x"),
            ("a<b>b</b>c<", "abc&lt;", "abc", "abc"),
            ("Ünïcode ✓", "Ünïcode ✓", "Unicode ✓", "Unicode"),
            ("&amp; &lt; <", "&amp; &lt; &lt;", "", ""),
            ("<script>alert(1)</script>ok", "ok", "ok", "ok"),
            ("<style>x</style>y", "y", "y", "y"),
            ("a<br/>b", "ab", "ab", "ab"),
            ("50%off %2f", "50%off", "50%off", "50off"),
            ("x <a href=\"y\">z</a>", "x z", "x z", "x z"),
            ("a\0b", "a\0b", "ab", "ab"),
            (" nbsp ", " nbsp ", " nbsp ", "nbsp"),
        ];
        for (x, text, user, strict) in cases {
            assert_eq!(sanitize_text_field(&c, x), *text, "sanitize_text_field({x:?})");
            assert_eq!(sanitize_user(&c, x, false), *user, "sanitize_user({x:?})");
            assert_eq!(sanitize_user(&c, x, true), *strict, "sanitize_user({x:?}, true)");
        }
    }

    #[test]
    fn add_query_arg_matches_wp_php() {
        // wp-php: add_query_arg( $args, $uri )
        let cases: &[(&str, Option<&str>, &str, &str)] = &[
            ("a", Some("1"), "http://x.com/p", "http://x.com/p?a=1"),
            ("a", Some("1"), "http://x.com/p?b=2&a=0#f", "http://x.com/p?b=2&a=1#f"),
            ("a", None, "/w?a=1&b=&c=3", "/w?b&c=3"),
            (
                "n",
                Some("x y"),
                "/w?q=a%20b+c&arr[]=1&arr[]=2&m[k][j]=v",
                "/w?q=a+b+c&arr%5B0%5D=1&arr%5B1%5D=2&m%5Bk%5D%5Bj%5D=v&n=x y",
            ),
            ("z", Some("1"), "a=1&b=2", "a=1&b=2&z=1"),
            ("z", Some("1"), "page.php", "page.php?z=1"),
            ("z", Some("1"), "HTTPS://X.com", "https://X.com?z=1"),
            (
                "redirect_to",
                Some("http%3A%2F%2Fx.com%2Fa%3Fb%3Dc"),
                "http://h/wp-login.php?action=logout",
                "http://h/wp-login.php?action=logout&redirect_to=http%3A%2F%2Fx.com%2Fa%3Fb%3Dc",
            ),
            ("k.e y", Some("v"), "/x?a.b=1&c d=2", "/x?a_b=1&c_d=2&k.e y=v"),
            ("_wpnonce", Some("abc"), "/x?#frag", "/x?_wpnonce=abc#frag"),
        ];
        for (k, v, uri, expected) in cases {
            assert_eq!(add_query_arg(&[(k, *v)], uri), *expected, "add_query_arg({k}, {uri})");
        }
    }
}
