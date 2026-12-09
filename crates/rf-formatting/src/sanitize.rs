//! Sanitization functions from `wp-includes/formatting.php`: `remove_accents()`,
//! `sanitize_title*()`, `sanitize_file_name()`, `sanitize_user()`, `sanitize_key()`,
//! e-mail validation/sanitization, text-field sanitizers, colors, and
//! `sanitize_option()`.

use crate::data::accents_data::REMOVE_ACCENTS_CHARS;
use crate::escape::{esc_html, sanitize_url};
use crate::kses::{wp_kses_data, wp_pre_kses_less_than};
use crate::phpfn::{self, StrTr};
use crate::preg;
use crate::text::wp_strip_all_tags;
use crate::util::{self, __, vstr};
use crate::{lazy_re, url};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::{Ctx, Value, json};

// --- UTF-8 / accents --------------------------------------------------------------------

/// `seems_utf8( $str )` (deprecated in WP 6.9): checks for a UTF-8-like byte pattern
/// (it also accepts the obsolete 5- and 6-byte forms, like WordPress).
pub fn seems_utf8(s: &[u8]) -> bool {
    let len = s.len();
    let mut i = 0;
    while i < len {
        let c = s[i];
        let n = if c < 0x80 {
            0
        } else if c & 0xE0 == 0xC0 {
            1
        } else if c & 0xF0 == 0xE0 {
            2
        } else if c & 0xF8 == 0xF0 {
            3
        } else if c & 0xFC == 0xF8 {
            4
        } else if c & 0xFE == 0xFC {
            5
        } else {
            return false;
        };
        for _ in 0..n {
            i += 1;
            if i == len || s[i] & 0xC0 != 0x80 {
                return false;
            }
        }
        i += 1;
    }
    true
}

/// Boot-time switch: whether `remove_accents()` NFC-normalizes its input first.
///
/// WordPress only does so when PHP's `intl` extension (`normalizer_normalize()`) is
/// available. The reference installation has no `intl`, so the default is off; install
/// `RemoveAccentsNormalize(true)` (`b.ext.insert(...)`) to mimic a server with `intl`.
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoveAccentsNormalize(pub bool);

static ACCENTS_BASE: Lazy<StrTr> = Lazy::new(|| StrTr::new(REMOVE_ACCENTS_CHARS.iter().copied()));

fn locale_overrides(locale: &str) -> &'static [(&'static str, &'static str)] {
    if locale.starts_with("de") {
        &[
            ("Ä", "Ae"),
            ("ä", "ae"),
            ("Ö", "Oe"),
            ("ö", "oe"),
            ("Ü", "Ue"),
            ("ü", "ue"),
            ("ẞ", "SS"),
            ("ß", "ss"),
        ]
    } else if locale == "da_DK" {
        &[
            ("Æ", "Ae"),
            ("æ", "ae"),
            ("Ø", "Oe"),
            ("ø", "oe"),
            ("Å", "Aa"),
            ("å", "aa"),
        ]
    } else if locale == "ca" {
        &[("l·l", "ll")]
    } else if locale == "sr_RS" || locale == "bs_BA" {
        &[("Đ", "DJ"), ("đ", "dj")]
    } else {
        &[]
    }
}

/// `remove_accents( $text, $locale )`: converts all accent characters to ASCII
/// characters. `locale` of `None`/`""` uses `get_locale()`.
pub fn remove_accents(ctx: &Ctx, text: &str, locale: Option<&str>) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let normalized;
    let text = if ctx.reg::<RemoveAccentsNormalize>().is_some_and(|n| n.0) {
        use unicode_normalization::UnicodeNormalization;
        normalized = text.nfc().collect::<String>();
        normalized.as_str()
    } else {
        text
    };
    let locale = match locale {
        Some(l) if !l.is_empty() => l.to_string(),
        _ => util::get_locale(ctx),
    };
    remove_accents_with_locale(text, &locale)
}

/// `remove_accents()` for valid UTF-8 with an explicit locale (no normalization).
pub fn remove_accents_with_locale(text: &str, locale: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let over = locale_overrides(locale);
    if over.is_empty() {
        return ACCENTS_BASE.apply(text);
    }
    let mut pairs: IndexMap<&str, &str> = REMOVE_ACCENTS_CHARS.iter().copied().collect();
    for (k, v) in over {
        pairs.insert(k, v);
    }
    let pairs: Vec<(&str, &str)> = pairs.into_iter().collect();
    StrTr::new(pairs).apply(text)
}

/// `remove_accents()` on raw bytes: invalid UTF-8 is treated as ISO-8859-1.
pub fn remove_accents_bytes(ctx: &Ctx, text: &[u8], locale: Option<&str>) -> Vec<u8> {
    if let Ok(s) = std::str::from_utf8(text) {
        return remove_accents(ctx, s, locale).into_bytes();
    }
    const IN: &[u8] = b"\x80\x83\x8a\x8e\x9a\x9e\x9f\xa2\xa5\xb5\xc0\xc1\xc2\xc3\xc4\xc5\xc7\xc8\xc9\xca\xcb\xcc\xcd\xce\xcf\xd1\xd2\xd3\xd4\xd5\xd6\xd8\xd9\xda\xdb\xdc\xdd\xe0\xe1\xe2\xe3\xe4\xe5\xe7\xe8\xe9\xea\xeb\xec\xed\xee\xef\xf1\xf2\xf3\xf4\xf5\xf6\xf8\xf9\xfa\xfb\xfc\xfd\xff";
    const OUT: &[u8] = b"EfSZszYcYuAAAAAACEEEEIIIINOOOOOOUUUUYaaaaaaceeeeiiiinoooooouuuuyy";
    let mut out = Vec::with_capacity(text.len());
    for &c in text {
        let mapped = IN.iter().position(|&x| x == c).map(|p| OUT[p]).unwrap_or(c);
        match mapped {
            0x8c => out.extend_from_slice(b"OE"),
            0x9c => out.extend_from_slice(b"oe"),
            0xc6 => out.extend_from_slice(b"AE"),
            0xd0 => out.extend_from_slice(b"DH"),
            0xde => out.extend_from_slice(b"TH"),
            0xdf => out.extend_from_slice(b"ss"),
            0xe6 => out.extend_from_slice(b"ae"),
            0xf0 => out.extend_from_slice(b"dh"),
            0xfe => out.extend_from_slice(b"th"),
            m => out.push(m),
        }
    }
    out
}

// --- mime types ------------------------------------------------------------------------

static MIME_TYPES: Lazy<IndexMap<String, String>> =
    Lazy::new(|| serde_json::from_str(include_str!("data/mimes.json")).expect("mimes.json"));

fn value_to_mime_map(v: &Value) -> IndexMap<String, String> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), vstr(v))).collect(),
        _ => IndexMap::new(),
    }
}

fn mime_map_value(m: &IndexMap<String, String>) -> Value {
    Value::Object(
        m.iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect(),
    )
}

/// `wp_get_mime_types()`: the extension-regex => mime-type map (filter `mime_types`).
pub fn wp_get_mime_types(ctx: &Ctx) -> IndexMap<String, String> {
    value_to_mime_map(&apply_filters(
        ctx,
        "mime_types",
        mime_map_value(&MIME_TYPES),
        &[],
    ))
}

/// `get_allowed_mime_types()` for the current user (filter `upload_mimes`).
pub fn get_allowed_mime_types(ctx: &Ctx) -> IndexMap<String, String> {
    let mut t = wp_get_mime_types(ctx);
    t.shift_remove("swf");
    t.shift_remove("exe");
    if !util::current_user_can(ctx, "unfiltered_html") {
        t.shift_remove("htm|html");
        t.shift_remove("js");
    }
    value_to_mime_map(&apply_filters(
        ctx,
        "upload_mimes",
        mime_map_value(&t),
        &[Value::Null],
    ))
}

/// `wp_check_filetype( $filename, $mimes )`: returns `(ext, type)` (`None` = false).
pub fn wp_check_filetype(
    filename: &str,
    mimes: &IndexMap<String, String>,
) -> (Option<String>, Option<String>) {
    for (ext_preg, mime) in mimes {
        // '!\.(' . $ext_preg . ')$!i' — the extension alternatives are plain words.
        for ext in ext_preg.split('|') {
            let n = ext.len();
            if filename.len() > n
                && filename.is_char_boundary(filename.len() - n)
                && filename[filename.len() - n..].eq_ignore_ascii_case(ext)
                && filename.as_bytes()[filename.len() - n - 1] == b'.'
            {
                return (
                    Some(filename[filename.len() - n..].to_string()),
                    Some(mime.clone()),
                );
            }
        }
    }
    (None, None)
}

lazy_re!(RE_DOTS, r"\.{2,}");
lazy_re!(RE_FILE_SPACES, r"[\r\n\t -]+");
lazy_re!(RE_PART_ALPHA, r"^[a-zA-Z]{2,5}[0-9]?\z");
static RE_ZS: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\p{Zs}").expect("Zs"));

const FILE_SPECIAL_CHARS: &[&str] = &[
    "?", "[", "]", "/", "\\", "=", "<", ">", ":", ";", ",", "'", "\"", "&", "$", "#", "*", "(",
    ")", "|", "~", "`", "!", "{", "}", "%", "+", "’", "«", "»", "”", "“", "\0",
];

/// `sanitize_file_name( $filename )`: sanitizes a filename, replacing whitespace with
/// dashes (filters `sanitize_file_name_chars`, `sanitize_file_name`).
pub fn sanitize_file_name(ctx: &Ctx, filename: &str) -> String {
    let filename_raw = filename;
    let filename = remove_accents(ctx, filename, None);
    let filename = RE_ZS.replace_all(&filename, " ").into_owned();
    let special = util::value_to_string_list(&apply_filters(
        ctx,
        "sanitize_file_name_chars",
        util::string_list_value(FILE_SPECIAL_CHARS),
        &[json!(filename_raw)],
    ));
    let special: Vec<&str> = special.iter().map(String::as_str).collect();
    let filename = phpfn::str_replace_all(&filename, &special, "");
    let filename = phpfn::str_replace_all(&filename, &["%20", "+"], "-");
    let filename = preg::replace(&RE_DOTS, &filename, ".");
    let filename = preg::replace(&RE_FILE_SPACES, &filename, "-");
    let mut filename = phpfn::trim_chars(&filename, b".-_").to_string();

    if !filename.contains('.') {
        let mimes = wp_get_mime_types(ctx);
        let (ext, _) = wp_check_filetype(&format!("test.{filename}"), &mimes);
        if ext.as_deref() == Some(filename.as_str()) {
            filename = format!("unnamed-file.{filename}");
        }
    }
    let parts: Vec<&str> = filename.split('.').collect();
    if parts.len() <= 2 {
        return apply_filters_str(
            ctx,
            "sanitize_file_name",
            filename.clone(),
            &[json!(filename_raw)],
        );
    }
    let mut out = parts[0].to_string();
    let extension = parts[parts.len() - 1];
    let mimes = get_allowed_mime_types(ctx);
    for part in &parts[1..parts.len() - 1] {
        out.push('.');
        out.push_str(part);
        if preg::is_match(&RE_PART_ALPHA, part) {
            let allowed = mimes
                .keys()
                .any(|k| k.split('|').any(|e| e.eq_ignore_ascii_case(part)));
            if !allowed {
                out.push('_');
            }
        }
    }
    out.push('.');
    out.push_str(extension);
    apply_filters_str(ctx, "sanitize_file_name", out, &[json!(filename_raw)])
}

// --- users, keys, titles -----------------------------------------------------------------

lazy_re!(RE_OCTET, r"%([a-fA-F0-9][a-fA-F0-9])");
lazy_re!(RE_ENTITY_LAZY, r"&.+?;");
lazy_re!(RE_USER_STRICT, r"(?i)[^a-z0-9 _.\-@]");
lazy_re!(RE_WS_RUN, r"\s+");

/// `sanitize_user( $username, $strict )`: strips tags, accents, octets, entities and
/// (when strict) anything but `[a-z0-9 _.\-@]` (filter `sanitize_user`).
pub fn sanitize_user(ctx: &Ctx, username: &str, strict: bool) -> String {
    let raw = username;
    let u = wp_strip_all_tags(username, false);
    let u = remove_accents(ctx, &u, None);
    let u = preg::replace(&RE_OCTET, &u, "");
    let u = preg::replace(&RE_ENTITY_LAZY, &u, "");
    let u = if strict {
        preg::replace(&RE_USER_STRICT, &u, "")
    } else {
        u
    };
    let u = phpfn::trim(&u).to_string();
    let u = preg::replace(&RE_WS_RUN, &u, " ");
    apply_filters_str(ctx, "sanitize_user", u, &[json!(raw), json!(strict)])
}

/// `sanitize_key( $key )`: lowercase alphanumerics, dashes and underscores
/// (filter `sanitize_key`).
pub fn sanitize_key(ctx: &Ctx, key: &str) -> String {
    let k: String = key
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
        .collect();
    apply_filters_str(ctx, "sanitize_key", k, &[json!(key)])
}

/// `sanitize_key()` for a non-string scalar/array value (`is_scalar()` check).
pub fn sanitize_key_value(ctx: &Ctx, key: &Value) -> String {
    let k = match key {
        Value::String(_) | Value::Number(_) | Value::Bool(_) => vstr(key)
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
            .collect(),
        _ => String::new(),
    };
    apply_filters_str(ctx, "sanitize_key", k, std::slice::from_ref(key))
}

/// `sanitize_title( $title, $fallback_title, $context )`: removes accents (in the
/// `save` context) and runs the `sanitize_title` filter (WordPress hooks
/// `sanitize_title_with_dashes()` there). An empty result yields the fallback.
pub fn sanitize_title(ctx: &Ctx, title: &str, fallback_title: &str, context: &str) -> String {
    let raw = title;
    let t = if context == "save" {
        remove_accents(ctx, title, None)
    } else {
        title.to_string()
    };
    let v = apply_filters(
        ctx,
        "sanitize_title",
        Value::String(t),
        &[json!(raw), json!(context)],
    );
    match v {
        Value::Bool(false) => fallback_title.to_string(),
        v => {
            let s = vstr(&v);
            if s.is_empty() {
                fallback_title.to_string()
            } else {
                s
            }
        }
    }
}

/// `sanitize_title_for_query( $title )`.
pub fn sanitize_title_for_query(ctx: &Ctx, title: &str) -> String {
    sanitize_title(ctx, title, "", "query")
}

lazy_re!(RE_OCTET_MARK, r"---([a-fA-F0-9][a-fA-F0-9])---");
lazy_re!(RE_TITLE_BAD, r"[^%a-z0-9 _-]");
lazy_re!(RE_DASH_RUN, r"-+");

const TITLE_STRIP: &[&str] = &[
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
];
const TITLE_WIDTH_SPACES: &[&str] = &[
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
];

/// `sanitize_title_with_dashes( $title, $raw_title, $context )`: limits the output to
/// lowercase alphanumerics, `_`, `-` and percent-encoded octets.
pub fn sanitize_title_with_dashes(title: &str, _raw_title: &str, context: &str) -> String {
    let t = phpfn::strip_tags(title);
    let t = preg::replace(&RE_OCTET, &t, "---$1---");
    let t = t.replace('%', "");
    let t = preg::replace(&RE_OCTET_MARK, &t, "%$1");
    // Always valid UTF-8 here: mb_strtolower() + utf8_uri_encode( $title, 200 ).
    let t = url::utf8_uri_encode(&t.to_lowercase(), 200, false);
    let mut t = t.to_ascii_lowercase();
    if context == "save" {
        t = phpfn::str_replace_all(&t, &["%c2%a0", "%e2%80%91", "%e2%80%93", "%e2%80%94"], "-");
        t = phpfn::str_replace_all(
            &t,
            &[
                "&nbsp;", "&#8209;", "&#160;", "&ndash;", "&#8211;", "&mdash;", "&#8212;",
            ],
            "-",
        );
        t = t.replace('/', "-");
        t = phpfn::str_replace_all(&t, TITLE_STRIP, "");
        t = phpfn::str_replace_all(&t, TITLE_WIDTH_SPACES, "-");
        t = t.replace("%c3%97", "x");
    }
    let t = preg::replace(&RE_ENTITY_LAZY, &t, "");
    let t = t.replace('.', "-");
    let t = preg::replace(&RE_TITLE_BAD, &t, "");
    let t = preg::replace(&RE_WS_RUN, &t, "-");
    let t = preg::replace(&RE_DASH_RUN, &t, "-");
    phpfn::trim_chars(&t, b"-").to_string()
}

lazy_re!(
    RE_ORDERBY,
    r"(?i)^\s*(?:(?:[a-z0-9_]+|`[a-z0-9_]+`)(?:\s+(?:ASC|DESC))?\s*,\s*)*(?:[a-z0-9_]+|`[a-z0-9_]+`)(?:\s+(?:ASC|DESC))?\s*\z"
);
lazy_re!(RE_ORDERBY_RAND, r"(?i)^\s*RAND\(\s*\)\s*\z");

/// `sanitize_sql_orderby( $orderby )`: `Some(orderby)` when it is a valid
/// comma-separated list of columns with optional ASC/DESC (or `RAND()`), else `None`.
pub fn sanitize_sql_orderby(orderby: &str) -> Option<String> {
    if preg::is_match(&RE_ORDERBY, orderby) || preg::is_match(&RE_ORDERBY_RAND, orderby) {
        Some(orderby.to_string())
    } else {
        None
    }
}

lazy_re!(RE_PCT_OCTET, r"%[a-fA-F0-9][a-fA-F0-9]");
lazy_re!(RE_NOT_CLASS, r"[^A-Za-z0-9_-]");

/// `sanitize_html_class( $classname, $fallback )` (filter `sanitize_html_class`).
pub fn sanitize_html_class(ctx: &Ctx, classname: &str, fallback: &str) -> String {
    let s = preg::replace(&RE_PCT_OCTET, classname, "");
    let s = preg::replace(&RE_NOT_CLASS, &s, "");
    if s.is_empty() && !fallback.is_empty() && fallback != "0" {
        return sanitize_html_class(ctx, fallback, "");
    }
    apply_filters_str(
        ctx,
        "sanitize_html_class",
        s,
        &[json!(classname), json!(fallback)],
    )
}

/// `sanitize_locale_name( $locale_name )` (filter `sanitize_locale_name`).
pub fn sanitize_locale_name(ctx: &Ctx, locale_name: &str) -> String {
    let s = preg::replace(&RE_NOT_CLASS, locale_name, "");
    apply_filters_str(ctx, "sanitize_locale_name", s, &[json!(locale_name)])
}

// --- e-mail -----------------------------------------------------------------------------

lazy_re!(RE_LOCAL_OK, r"^[a-zA-Z0-9!#$%&'*+/=?^_`{|}~.\-]+\n?\z");
lazy_re!(RE_LOCAL_BAD, r"[^a-zA-Z0-9!#$%&'*+/=?^_`{|}~.\-]");
lazy_re!(RE_SUB_OK, r"(?i)^[a-z0-9-]+\n?\z");
lazy_re!(RE_SUB_BAD, r"(?i)[^a-z0-9-]+");

fn is_email_result(ctx: &Ctx, value: Value, email: &str, reason: Option<&str>) -> Option<String> {
    match apply_filters(ctx, "is_email", value, &[json!(email), json!(reason)]) {
        v if rf_core::php::truthy(&v) => Some(vstr(&v)),
        _ => None,
    }
}

/// `is_email( $email )`: `Some(email)` when it looks like a valid address (filter
/// `is_email`), `None` otherwise. This is not RFC-compliant, exactly like WordPress.
pub fn is_email(ctx: &Ctx, email: &str) -> Option<String> {
    let fail = |reason: &str| is_email_result(ctx, Value::Bool(false), email, Some(reason));
    if email.len() < 6 {
        return fail("email_too_short");
    }
    if !email.as_bytes().iter().skip(1).any(|&c| c == b'@') {
        return fail("email_no_at");
    }
    // explode( '@', $email, 2 ) splits at the first '@' (which may be at offset 0).
    let (local, domain) = email.split_once('@').unwrap_or((email, ""));
    if !preg::is_match(&RE_LOCAL_OK, local) {
        return fail("local_invalid_chars");
    }
    if domain.contains("..") {
        return fail("domain_period_sequence");
    }
    if phpfn::trim_chars(domain, b" \t\n\r\0\x0B.") != domain {
        return fail("domain_period_limits");
    }
    let subs: Vec<&str> = domain.split('.').collect();
    if subs.len() < 2 {
        return fail("domain_no_periods");
    }
    for sub in subs {
        if phpfn::trim_chars(sub, b" \t\n\r\0\x0B-") != sub {
            return fail("sub_hyphen_limits");
        }
        if !preg::is_match(&RE_SUB_OK, sub) {
            return fail("sub_invalid_chars");
        }
    }
    is_email_result(ctx, json!(email), email, None)
}

/// `sanitize_email( $email )`: strips characters that are not allowed in an e-mail
/// address (filter `sanitize_email`).
pub fn sanitize_email(ctx: &Ctx, email: &str) -> String {
    let fail =
        |reason: &str| apply_filters_str(ctx, "sanitize_email", "", &[json!(email), json!(reason)]);
    if email.len() < 6 {
        return fail("email_too_short");
    }
    if !email.as_bytes().iter().skip(1).any(|&c| c == b'@') {
        return fail("email_no_at");
    }
    // explode( '@', $email, 2 ) splits at the first '@' (which may be at offset 0).
    let (local, domain) = email.split_once('@').unwrap_or((email, ""));
    let local = preg::replace(&RE_LOCAL_BAD, local, "");
    if local.is_empty() {
        return fail("local_invalid_chars");
    }
    let domain = preg::replace(&RE_DOTS, domain, "");
    if domain.is_empty() {
        return fail("domain_period_sequence");
    }
    let domain = phpfn::trim_chars(&domain, b" \t\n\r\0\x0B.");
    if domain.is_empty() {
        return fail("domain_period_limits");
    }
    let subs: Vec<&str> = domain.split('.').collect();
    if subs.len() < 2 {
        return fail("domain_no_periods");
    }
    let new_subs: Vec<String> = subs
        .into_iter()
        .map(|sub| preg::replace(&RE_SUB_BAD, phpfn::trim_chars(sub, b" \t\n\r\0\x0B-"), ""))
        .filter(|s| !s.is_empty())
        .collect();
    if new_subs.len() < 2 {
        return fail("domain_no_valid_subs");
    }
    let sanitized = format!("{local}@{}", new_subs.join("."));
    apply_filters_str(
        ctx,
        "sanitize_email",
        sanitized,
        &[json!(email), Value::Null],
    )
}

// --- text fields ------------------------------------------------------------------------

lazy_re!(RE_SPACES_RUN, r"[\r\n\t ]+");
lazy_re!(RE_PCT_HEX, r"(?i)%[a-f0-9]{2}");
lazy_re!(RE_SPACE_RUN, r" +");

/// `_sanitize_text_fields( $str, $keep_newlines )`.
pub fn _sanitize_text_fields(ctx: &Ctx, s: &str, keep_newlines: bool) -> String {
    let mut filtered = s.to_string();
    if filtered.contains('<') {
        filtered = wp_pre_kses_less_than(ctx, &filtered);
        filtered = wp_strip_all_tags(&filtered, false);
        filtered = filtered.replace("<\n", "&lt;\n");
    }
    if !keep_newlines {
        filtered = preg::replace(&RE_SPACES_RUN, &filtered, " ");
    }
    filtered = phpfn::trim(&filtered).to_string();
    let mut found = false;
    while let Some(m) = RE_PCT_HEX.find(filtered.as_bytes()) {
        let needle = String::from_utf8_lossy(m.as_bytes()).into_owned();
        filtered = filtered.replace(&needle, "");
        found = true;
    }
    if found {
        filtered = phpfn::trim(&preg::replace(&RE_SPACE_RUN, &filtered, " ")).to_string();
    }
    filtered
}

/// `_sanitize_text_fields()` for an arbitrary value (arrays/objects give `""`).
pub fn _sanitize_text_fields_value(ctx: &Ctx, v: &Value, keep_newlines: bool) -> String {
    match v {
        Value::Array(_) | Value::Object(_) => String::new(),
        other => _sanitize_text_fields(ctx, &vstr(other), keep_newlines),
    }
}

/// `sanitize_text_field( $str )`: checks for invalid UTF-8, converts lone `<`, strips
/// all tags, removes line breaks, tabs, extra whitespace and octets.
pub fn sanitize_text_field(ctx: &Ctx, s: &str) -> String {
    let f = _sanitize_text_fields(ctx, s, false);
    apply_filters_str(ctx, "sanitize_text_field", f, &[json!(s)])
}

/// `sanitize_textarea_field( $str )`: like [`sanitize_text_field`] but keeps newlines.
pub fn sanitize_textarea_field(ctx: &Ctx, s: &str) -> String {
    let f = _sanitize_text_fields(ctx, s, true);
    apply_filters_str(ctx, "sanitize_textarea_field", f, &[json!(s)])
}

lazy_re!(RE_MIME_BAD, r"[^-+*.a-zA-Z0-9/]");

/// `sanitize_mime_type( $mime_type )` (filter `sanitize_mime_type`).
pub fn sanitize_mime_type(ctx: &Ctx, mime_type: &str) -> String {
    let s = preg::replace(&RE_MIME_BAD, mime_type, "");
    apply_filters_str(ctx, "sanitize_mime_type", s, &[json!(mime_type)])
}

lazy_re!(RE_TB_SPLIT, r"[\r\n\t ]");
lazy_re!(RE_TB_HTTP, r"(?i)^https?://.");

/// `sanitize_trackback_urls( $to_ping )` (filter `sanitize_trackback_urls`).
pub fn sanitize_trackback_urls(ctx: &Ctx, to_ping: &str) -> String {
    let urls: Vec<String> = preg::split(&RE_TB_SPLIT, phpfn::trim(to_ping), -1, false, true)
        .into_iter()
        .filter(|u| preg::is_match(&RE_TB_HTTP, u))
        .map(|u| sanitize_url(ctx, &u, None))
        .collect();
    apply_filters_str(
        ctx,
        "sanitize_trackback_urls",
        urls.join("\n"),
        &[json!(to_ping)],
    )
}

// --- colors -----------------------------------------------------------------------------

lazy_re!(RE_HEX_COLOR, r"^#(?:[A-Fa-f0-9]{3}){1,2}\n?\z");

/// `sanitize_hex_color( $color )`: `Some("")` for `""`, `Some(color)` for 3/6-digit
/// hex colors with `#`, `None` (PHP `null`) otherwise.
pub fn sanitize_hex_color(color: &str) -> Option<String> {
    if color.is_empty() {
        return Some(String::new());
    }
    if preg::is_match(&RE_HEX_COLOR, color) {
        Some(color.to_string())
    } else {
        None
    }
}

/// `sanitize_hex_color_no_hash( $color )`.
pub fn sanitize_hex_color_no_hash(color: &str) -> Option<String> {
    let c = phpfn::ltrim_chars(color, b"#");
    if c.is_empty() {
        return Some(String::new());
    }
    match sanitize_hex_color(&format!("#{c}")) {
        Some(s) if !s.is_empty() && s != "0" => Some(c.to_string()),
        _ => None,
    }
}

/// `maybe_hash_hex_color( $color )`.
pub fn maybe_hash_hex_color(color: &str) -> String {
    match sanitize_hex_color_no_hash(color) {
        Some(u) if !u.is_empty() && u != "0" => format!("#{u}"),
        _ => color.to_string(),
    }
}

// --- sanitize_option ----------------------------------------------------------------------

/// One `add_settings_error()` record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsError {
    pub setting: String,
    pub code: String,
    pub message: String,
    pub kind: String,
}

/// Per-request `$wp_settings_errors` (filled by [`add_settings_error`]).
#[derive(Clone, Debug, Default)]
pub struct SettingsErrors(pub Vec<SettingsError>);

/// `add_settings_error( $setting, $code, $message, $type = 'error' )`.
pub fn add_settings_error(ctx: &Ctx, setting: &str, code: &str, message: &str, kind: &str) {
    ctx.st::<SettingsErrors>()
        .borrow_mut()
        .0
        .push(SettingsError {
            setting: setting.to_string(),
            code: code.to_string(),
            message: message.to_string(),
            kind: kind.to_string(),
        });
}

/// `get_available_languages()`: locale names of the `.mo` / `.l10n.php` files in
/// `WP_LANG_DIR` (filter `get_available_languages`).
pub fn get_available_languages(ctx: &Ctx) -> Vec<String> {
    let dir = ctx
        .cfg()
        .constant("WP_LANG_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| ctx.cfg().content_dir().join("languages"));
    let mut files: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".mo") || name.ends_with(".l10n.php") {
                files.push(name);
            }
        }
    }
    files.sort();
    let mut langs: Vec<String> = Vec::new();
    for f in files {
        let f = phpfn::basename(&f, ".mo");
        let f = phpfn::basename(&f, ".l10n.php");
        if !f.starts_with("continents-cities")
            && !f.starts_with("ms-")
            && !f.starts_with("admin-")
            && !langs.contains(&f)
        {
            langs.push(f);
        }
    }
    util::value_to_string_list(&apply_filters(
        ctx,
        "get_available_languages",
        util::string_list_value(&langs),
        &[Value::Null],
    ))
}

fn absint(v: &Value) -> i64 {
    rf_core::php::value_intval(v).abs()
}

fn trimmed_nonempty_lines(s: &str, sep: char) -> Vec<String> {
    // array_filter( array_map( 'trim', explode( ... ) ) ): drops "" and "0".
    s.split(sep)
        .map(|l| phpfn::trim(l).to_string())
        .filter(|l| !l.is_empty() && l != "0")
        .collect()
}

lazy_re!(RE_CHARSET_BAD, r"[^a-zA-Z0-9_-]");
lazy_re!(RE_GMT_BAD, r"[^0-9:.-]");
lazy_re!(RE_HTTP_URL, r"(?i)http(s?)://(.+)");
lazy_re!(RE_DOMAIN_BAD, r"(--|\.\.)");
lazy_re!(RE_DOMAIN_OK, r"^[a-zA-Z0-9\-.]+\n?\z");
lazy_re!(RE_STRUCTURE_TAG, r"%[^/%]+%");

/// `sanitize_option( $option, $value )`: sanitizes various option values based on
/// the nature of the option (filter `sanitize_option_{$option}`). Validation errors are
/// recorded with [`add_settings_error`] and the stored option value is returned.
///
/// `$wpdb->strip_invalid_text_for_column()` is the identity here: Rust strings are
/// always valid UTF-8 and the options table is utf8mb4.
pub fn sanitize_option(ctx: &Ctx, option: &str, value: &Value) -> Value {
    let original = value.clone();
    let mut value = value.clone();
    let mut error: Option<String> = None;
    let s = || vstr(&original);
    match option {
        "admin_email" | "new_admin_email" => {
            let v = sanitize_email(ctx, &s());
            if is_email(ctx, &v).is_none() {
                error = Some(__(
                    ctx,
                    "The email address entered did not appear to be a valid email address. Please enter a valid email address.",
                ));
            }
            value = json!(v);
        }
        "thumbnail_size_w"
        | "thumbnail_size_h"
        | "medium_size_w"
        | "medium_size_h"
        | "medium_large_size_w"
        | "medium_large_size_h"
        | "large_size_w"
        | "large_size_h"
        | "mailserver_port"
        | "comment_max_links"
        | "page_on_front"
        | "page_for_posts"
        | "rss_excerpt_length"
        | "default_category"
        | "default_email_category"
        | "default_link_category"
        | "close_comments_days_old"
        | "comments_per_page"
        | "thread_comments_depth"
        | "users_can_register"
        | "start_of_week"
        | "site_icon"
        | "fileupload_maxk" => {
            value = json!(absint(&value));
        }
        "posts_per_page" | "posts_per_rss" => {
            let mut v = rf_core::php::value_intval(&value);
            if v == 0 {
                v = 1;
            }
            if v < -1 {
                v = v.abs();
            }
            value = json!(v);
        }
        "default_ping_status" | "default_comment_status" => {
            if vstr(&value) == "0" || value == json!("") {
                value = json!("closed");
            }
        }
        "blogdescription" | "blogname" => {
            value = json!(esc_html(ctx, &s()));
        }
        "blog_charset" => {
            value = match &value {
                Value::String(v) => json!(preg::replace(&RE_CHARSET_BAD, v, "")),
                _ => json!(""),
            };
        }
        "blog_public" => {
            value = if value.is_null() {
                json!(1)
            } else {
                json!(rf_core::php::value_intval(&value))
            };
        }
        "date_format" | "time_format" | "mailserver_url" | "mailserver_login"
        | "mailserver_pass" | "upload_path" => {
            value = json!(wp_kses_data(ctx, &phpfn::strip_tags(&s())));
        }
        "ping_sites" => {
            let urls: Vec<String> = trimmed_nonempty_lines(&s(), '\n')
                .into_iter()
                .map(|u| sanitize_url(ctx, &u, None))
                .filter(|u| !u.is_empty() && u != "0")
                .collect();
            value = json!(urls.join("\n"));
        }
        "gmt_offset" => {
            let numeric = match &value {
                Value::Number(_) => true,
                Value::String(v) => rf_core::php::is_numeric(v),
                _ => false,
            };
            value = if numeric {
                json!(preg::replace(&RE_GMT_BAD, &s(), ""))
            } else {
                json!("")
            };
        }
        "siteurl" | "home" => {
            if preg::is_match(&RE_HTTP_URL, &s()) {
                value = json!(sanitize_url(ctx, &s(), None));
            } else {
                error = Some(if option == "siteurl" {
                    __(
                        ctx,
                        "The WordPress address you entered did not appear to be a valid URL. Please enter a valid URL.",
                    )
                } else {
                    __(
                        ctx,
                        "The Site address you entered did not appear to be a valid URL. Please enter a valid URL.",
                    )
                });
            }
        }
        "WPLANG" => {
            let mut allowed = get_available_languages(ctx);
            if let Some(c) = ctx.cfg().constant("WPLANG")
                && !c.is_empty()
                && c != "en_US"
            {
                allowed.push(c.to_string());
            }
            let in_allowed = matches!(&value, Value::String(v) if allowed.contains(v));
            if !in_allowed && rf_core::php::truthy(&value) {
                value = util::opt(ctx, option);
            }
        }
        "illegal_names" => {
            let items: Vec<String> = match &value {
                Value::Array(a) => a
                    .iter()
                    .map(|v| phpfn::trim(&vstr(v)).to_string())
                    .collect(),
                Value::Object(m) => m
                    .values()
                    .map(|v| phpfn::trim(&vstr(v)).to_string())
                    .collect(),
                _ => s().split(' ').map(|l| phpfn::trim(l).to_string()).collect(),
            };
            let items: Vec<String> = items
                .into_iter()
                .filter(|l| !l.is_empty() && l != "0")
                .collect();
            value = if items.is_empty() {
                json!("")
            } else {
                util::string_list_value(&items)
            };
        }
        "limited_email_domains" | "banned_email_domains" => {
            let items: Vec<String> = match &value {
                Value::Array(a) => a
                    .iter()
                    .map(|v| phpfn::trim(&vstr(v)).to_string())
                    .collect(),
                Value::Object(m) => m
                    .values()
                    .map(|v| phpfn::trim(&vstr(v)).to_string())
                    .collect(),
                _ => s()
                    .split('\n')
                    .map(|l| phpfn::trim(l).to_string())
                    .collect(),
            };
            let domains: Vec<String> = items
                .into_iter()
                .filter(|l| !l.is_empty() && l != "0")
                .filter(|d| !preg::is_match(&RE_DOMAIN_BAD, d) && preg::is_match(&RE_DOMAIN_OK, d))
                .collect();
            value = if domains.is_empty() {
                json!("")
            } else {
                util::string_list_value(&domains)
            };
        }
        "timezone_string" => {
            let valid = match &value {
                Value::String(v) => is_timezone_identifier(v),
                _ => false,
            };
            if !valid && rf_core::php::truthy(&value) {
                error = Some(__(
                    ctx,
                    "The timezone you have entered is not valid. Please select a valid timezone.",
                ));
            }
        }
        "permalink_structure" | "category_base" | "tag_base" => {
            let v = sanitize_url(ctx, &s(), None).replace("http://", "");
            if option == "permalink_structure"
                && !v.is_empty()
                && !preg::is_match(&RE_STRUCTURE_TAG, &v)
            {
                error = Some(phpfn::sprintf1(
                    &__(
                        ctx,
                        "A structure tag is required when using custom permalinks. <a href=\"%s\">Learn more</a>",
                    ),
                    &__(
                        ctx,
                        "https://wordpress.org/documentation/article/customize-permalinks/#choosing-your-permalink-structure",
                    ),
                ));
            }
            value = json!(v);
        }
        "show_on_front" => {
            if value != json!("page") {
                value = json!("posts");
            }
        }
        "default_role" => {
            let roles = util::opt(ctx, &format!("{}user_roles", ctx.cfg().table_prefix));
            let has = |r: &str| roles.get(r).is_some();
            let exists = matches!(&value, Value::String(v) if has(v));
            if !exists && has("subscriber") {
                value = json!("subscriber");
            }
        }
        "moderation_keys" | "disallowed_keys" => {
            let mut out: Vec<String> = Vec::new();
            for l in trimmed_nonempty_lines(&s(), '\n') {
                if !out.contains(&l) {
                    out.push(l);
                }
            }
            value = json!(out.join("\n"));
        }
        _ => {}
    }
    if let Some(err) = error {
        value = util::opt(ctx, option);
        add_settings_error(ctx, option, &format!("invalid_{option}"), &err, "error");
    }
    apply_filters(
        ctx,
        &format!("sanitize_option_{option}"),
        value,
        &[json!(option), original],
    )
}

/// Whether `tz` is in `timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )`.
pub fn is_timezone_identifier(tz: &str) -> bool {
    chrono_tz::TZ_VARIANTS.iter().any(|t| t.name() == tz)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_checks() {
        assert!(seems_utf8("héllo".as_bytes()));
        assert!(!seems_utf8(b"h\xe9llo"));
        assert!(seems_utf8(b"\xf8\x80\x80\x80\x80"));
    }

    #[test]
    fn accents() {
        assert_eq!(
            remove_accents_with_locale("Ærø ß l·l Đ", "en_US"),
            "AEro s l·l D"
        );
        assert_eq!(
            remove_accents_with_locale("Ærø ß Äö l·l Đđ", "de_DE"),
            "AEro ss Aeoe l·l Dd"
        );
        assert_eq!(remove_accents_with_locale("Ærø", "da_DK"), "Aeroe");
        assert_eq!(remove_accents_with_locale("l·l", "ca"), "ll");
        assert_eq!(remove_accents_with_locale("Đđ", "sr_RS"), "DJdj");
    }

    #[test]
    fn titles() {
        assert_eq!(
            sanitize_title_with_dashes("a%2fb%zz c.d/e", "", "save"),
            "a%2fbzz-c-d-e"
        );
        assert_eq!(
            sanitize_title_with_dashes("<b>Hello</b> World&nbsp;x", "", "display"),
            "hello-worldx"
        );
    }

    #[test]
    fn colors_and_orderby() {
        assert_eq!(sanitize_hex_color("#fff"), Some("#fff".into()));
        assert_eq!(sanitize_hex_color("#ffff"), None);
        assert_eq!(sanitize_hex_color(""), Some(String::new()));
        assert_eq!(
            sanitize_hex_color_no_hash("##abcdef"),
            Some("abcdef".into())
        );
        assert_eq!(maybe_hash_hex_color("abc"), "#abc");
        assert_eq!(maybe_hash_hex_color("xyz"), "xyz");
        assert_eq!(
            sanitize_sql_orderby("post_date DESC, `ID` asc"),
            Some("post_date DESC, `ID` asc".into())
        );
        assert_eq!(sanitize_sql_orderby("a,"), None);
        assert_eq!(sanitize_sql_orderby(" rand( ) "), Some(" rand( ) ".into()));
        assert_eq!(sanitize_sql_orderby("a; DROP"), None);
    }
}
