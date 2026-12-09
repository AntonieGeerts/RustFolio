//! Small WordPress helpers shared by the people/taxonomy modules (terms, comments,
//! users, roles, capabilities).
//!
//! rf-models only depends on rf-core, so the few formatting functions these modules need
//! (`sanitize_title`, `sanitize_user`, `sanitize_key`, `remove_accents`, `esc_sql` ...) are
//! ported here locally. They follow WordPress 7.1.5 behaviour; where WordPress delegates
//! to a filter (`sanitize_title` → `sanitize_title_with_dashes`) the filter is applied and
//! the default implementation is used when no callback is registered.

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Value, json};

/// `esc_sql()` / `mysqli_real_escape_string()` for a single string.
pub fn esc_sql(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 4);
    for ch in s.chars() {
        match ch {
            '\0' => o.push_str("\\0"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\\' => o.push_str("\\\\"),
            '\'' => o.push_str("\\'"),
            '"' => o.push_str("\\\""),
            '\x1a' => o.push_str("\\Z"),
            c => o.push(c),
        }
    }
    o
}

/// `$wpdb->prepare( '%s', $s )` — a quoted, escaped SQL string literal.
pub fn q(s: &str) -> String {
    format!("'{}'", esc_sql(s))
}

/// PHP `empty()`.
pub fn empty(v: &Value) -> bool {
    !truthy(v)
}

/// PHP `(string) $v` for a [`Value`] (alias of `to_php_string`).
pub fn vs(v: &Value) -> String {
    to_php_string(v)
}

/// PHP `(int) $v`.
pub fn vi(v: &Value) -> i64 {
    rf_core::php::value_intval(v)
}

/// `$arr[$key]` as a string ("" when missing).
pub fn arg_s(args: &Value, key: &str) -> String {
    args.get(key).map(to_php_string).unwrap_or_default()
}

/// `$arr[$key]` as an integer (0 when missing).
pub fn arg_i(args: &Value, key: &str) -> i64 {
    args.get(key).map(vi).unwrap_or(0)
}

/// `! empty( $arr[$key] )`.
pub fn arg_true(args: &Value, key: &str) -> bool {
    args.get(key).map(truthy).unwrap_or(false)
}

/// `isset( $arr[$key] )` (present and not null).
pub fn isset(args: &Value, key: &str) -> bool {
    args.get(key).is_some_and(|v| !v.is_null())
}

/// `wp_parse_list()`: comma/space separated string or array → list of strings.
pub fn wp_parse_list(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        Value::Null | Value::Bool(false) => Vec::new(),
        other => {
            static SPLIT: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\s,]+").unwrap());
            SPLIT.split(&to_php_string(other)).filter(|s| !s.is_empty()).map(str::to_string).collect()
        }
    }
}

/// `wp_parse_id_list()`: list of unique absolute integers.
pub fn wp_parse_id_list(v: &Value) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    let items: Vec<Value> = match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        _ => wp_parse_list(v).into_iter().map(Value::String).collect(),
    };
    for it in items {
        let n = rf_core::php::absint(&it);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// `wp_parse_slug_list()`.
pub fn wp_parse_slug_list(ctx: &Ctx, v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for s in wp_parse_list(v) {
        let s = sanitize_title(ctx, &s, "", "save");
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// `is_admin()`: true for requests to `/wp-admin/` (including admin-ajax.php).
pub fn is_admin(ctx: &Ctx) -> bool {
    let p = &ctx.req.path;
    p.contains("/wp-admin/") || p.ends_with("/wp-admin")
}

/// `wp_doing_ajax()`.
pub fn wp_doing_ajax(ctx: &Ctx) -> bool {
    ctx.req.path.ends_with("/wp-admin/admin-ajax.php")
}

/// `microtime()` string (`"0.12345600 1700000000"`).
fn microtime() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:.8} {}", now.subsec_nanos() as f64 / 1e9, now.as_secs())
}

/// `wp_cache_set_last_changed( $group )`.
pub fn wp_cache_set_last_changed(ctx: &Ctx, group: &str) -> String {
    let previous = ctx.cache.borrow_mut().get("last_changed", group).unwrap_or(Value::Bool(false));
    let mut time = microtime();
    // Guarantee a different value within the same microsecond.
    if previous.as_str() == Some(time.as_str()) {
        time.push('0');
    }
    ctx.cache.borrow_mut().set("last_changed", json!(time.clone()), group);
    do_action(ctx, "wp_cache_set_last_changed", &[json!(group), json!(time.clone()), previous]);
    time
}

/// `wp_cache_get_last_changed( $group )`.
pub fn wp_cache_get_last_changed(ctx: &Ctx, group: &str) -> String {
    let v = ctx.cache.borrow_mut().get("last_changed", group);
    match v {
        Some(Value::String(s)) if !s.is_empty() => s,
        _ => wp_cache_set_last_changed(ctx, group),
    }
}

/// `wp_cache_get_salted( $key, $group, $salt )`.
pub fn wp_cache_get_salted(ctx: &Ctx, key: &str, group: &str, salt: &[String]) -> Option<Value> {
    let salt = salt.join(":");
    let c = ctx.cache.borrow_mut().get(key, group)?;
    if c.get("salt").and_then(Value::as_str) != Some(salt.as_str()) {
        return None;
    }
    c.get("data").filter(|d| !d.is_null()).cloned()
}

/// `wp_cache_set_salted( $key, $data, $group, $salt )`.
pub fn wp_cache_set_salted(ctx: &Ctx, key: &str, data: Value, group: &str, salt: &[String]) {
    ctx.cache.borrow_mut().set(key, json!({"data": data, "salt": salt.join(":")}), group);
}

/// `sanitize_key()`.
pub fn sanitize_key(ctx: &Ctx, key: &str) -> String {
    let raw = key.to_string();
    let k: String = key.to_ascii_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-').collect();
    if has_filter(ctx, "sanitize_key") {
        return to_php_string(&apply_filters(ctx, "sanitize_key", json!(k), &[json!(raw)]));
    }
    k
}

/// `get_locale()` (site locale: `WPLANG` option, `en_US` default, `locale` filter).
pub fn get_locale(ctx: &Ctx) -> String {
    let mut l = if ctx.app.has_db() { rf_core::options::get_option_str(ctx, "WPLANG") } else { String::new() };
    if l.is_empty() {
        l = ctx.cfg().constant("WPLANG").unwrap_or("").to_string();
    }
    if l.is_empty() {
        l = "en_US".into();
    }
    rf_core::hooks::apply_filters_str(ctx, "locale", l, &[])
}

/// `remove_accents( $text, $locale )` (UTF-8 path, with the locale-specific rules).
pub fn remove_accents(ctx: &Ctx, text: &str, locale: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    use unicode_normalization::UnicodeNormalization;
    let text: String = if unicode_normalization::is_nfc(text) { text.to_string() } else { text.nfc().collect() };
    let locale = if locale.is_empty() { get_locale(ctx) } else { locale.to_string() };
    let mut extra: Vec<(&str, &str)> = Vec::new();
    if locale.starts_with("de") {
        extra = vec![("Ä", "Ae"), ("ä", "ae"), ("Ö", "Oe"), ("ö", "oe"), ("Ü", "Ue"), ("ü", "ue"), ("ẞ", "SS"), ("ß", "ss")];
    } else if locale == "da_DK" {
        extra = vec![("Æ", "Ae"), ("æ", "ae"), ("Ø", "Oe"), ("ø", "oe"), ("Å", "Aa"), ("å", "aa")];
    } else if locale == "ca" {
        extra = vec![("l·l", "ll")];
    } else if locale == "sr_RS" || locale == "bs_BA" {
        extra = vec![("Đ", "DJ"), ("đ", "dj")];
    }
    let table = &super::accents::ACCENT_CHARS;
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    'outer: while !rest.is_empty() {
        // strtr(): longest match first; locale overrides win.
        for (from, to) in &extra {
            if rest.starts_with(from) {
                out.push_str(to);
                rest = &rest[from.len()..];
                continue 'outer;
            }
        }
        let ch = rest.chars().next().unwrap();
        let cl = ch.len_utf8();
        if !ch.is_ascii()
            && let Some((_, to)) = table.iter().find(|(f, _)| rest.starts_with(f)) {
                out.push_str(to);
                rest = &rest[cl..];
                continue;
            }
        out.push(ch);
        rest = &rest[cl..];
    }
    out
}

/// PHP `strip_tags()` (simplified: removes `<...>` tags, HTML comments and PHP tags).
pub fn strip_tags(s: &str) -> String {
    static TAGS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<!--.*?-->|<\?.*?\?>|</?[a-zA-Z!/][^>]*>?").unwrap());
    TAGS.replace_all(s, "").into_owned()
}

/// `wp_strip_all_tags( $text, $remove_breaks = false )`.
pub fn wp_strip_all_tags(s: &str, remove_breaks: bool) -> String {
    static SCRIPTS: Lazy<fancy_regex::Regex> =
        Lazy::new(|| fancy_regex::Regex::new(r"(?is)<(script|style)[^>]*?>.*?</\1>").unwrap());
    let s = SCRIPTS.replace_all(s, "").into_owned();
    let mut s = strip_tags(&s);
    if remove_breaks {
        static BR: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").unwrap());
        s = BR.replace_all(&s, " ").into_owned();
    }
    s.trim().to_string()
}

/// `utf8_uri_encode( $str, $length )`.
pub fn utf8_uri_encode(s: &str, length: usize) -> String {
    let mut out = String::new();
    let mut ulen = 0usize;
    for ch in s.chars() {
        if ch.is_ascii() {
            if length > 0 && ulen + 1 > length {
                break;
            }
            out.push(ch);
            ulen += 1;
        } else {
            let mut buf = [0u8; 4];
            let bytes = ch.encode_utf8(&mut buf).as_bytes();
            if length > 0 && ulen + bytes.len() * 3 > length {
                break;
            }
            for b in bytes {
                out.push_str(&format!("%{b:x}"));
            }
            ulen += bytes.len() * 3;
        }
    }
    out
}

/// `sanitize_title_with_dashes( $title, $raw_title, $context )`.
pub fn sanitize_title_with_dashes(title: &str, context: &str) -> String {
    static OCTET: Lazy<Regex> = Lazy::new(|| Regex::new(r"%([a-fA-F0-9][a-fA-F0-9])").unwrap());
    static OCTET_BACK: Lazy<Regex> = Lazy::new(|| Regex::new(r"---([a-fA-F0-9][a-fA-F0-9])---").unwrap());
    static ENT: Lazy<Regex> = Lazy::new(|| Regex::new(r"&.+?;").unwrap());
    static BAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^%a-z0-9 _-]").unwrap());
    static WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
    static DASHES: Lazy<Regex> = Lazy::new(|| Regex::new(r"-+").unwrap());
    let mut t = strip_tags(title);
    t = OCTET.replace_all(&t, "---$1---").into_owned();
    t = t.replace('%', "");
    t = OCTET_BACK.replace_all(&t, "%$1").into_owned();
    if !t.is_ascii() {
        t = utf8_uri_encode(&t.to_lowercase(), 200);
    }
    t = t.to_ascii_lowercase();
    if context == "save" {
        for s in ["%c2%a0", "%e2%80%91", "%e2%80%93", "%e2%80%94"] {
            t = t.replace(s, "-");
        }
        for s in ["&nbsp;", "&#8209;", "&#160;", "&ndash;", "&#8211;", "&mdash;", "&#8212;"] {
            t = t.replace(s, "-");
        }
        t = t.replace('/', "-");
        for s in [
            "%c2%ad", "%c2%a1", "%c2%bf", "%c2%ab", "%c2%bb", "%e2%80%b9", "%e2%80%ba", "%e2%80%98", "%e2%80%99",
            "%e2%80%9c", "%e2%80%9d", "%e2%80%9a", "%e2%80%9b", "%e2%80%9e", "%e2%80%9f", "%e2%80%a2", "%c2%a9",
            "%c2%ae", "%c2%b0", "%e2%80%a6", "%e2%84%a2", "%c2%b4", "%cb%8a", "%cc%81", "%cd%81", "%cc%80", "%cc%84",
            "%cc%8c", "%e2%80%8b", "%e2%80%8c", "%e2%80%8d", "%e2%80%8e", "%e2%80%8f", "%e2%80%aa", "%e2%80%ab",
            "%e2%80%ac", "%e2%80%ad", "%e2%80%ae", "%ef%bb%bf", "%ef%bf%bc",
        ] {
            t = t.replace(s, "");
        }
        for s in [
            "%e2%80%80", "%e2%80%81", "%e2%80%82", "%e2%80%83", "%e2%80%84", "%e2%80%85", "%e2%80%86", "%e2%80%87",
            "%e2%80%88", "%e2%80%89", "%e2%80%8a", "%e2%80%a8", "%e2%80%a9", "%e2%80%af",
        ] {
            t = t.replace(s, "-");
        }
        t = t.replace("%c3%97", "x");
    }
    t = ENT.replace_all(&t, "").into_owned();
    t = t.replace('.', "-");
    t = BAD.replace_all(&t, "").into_owned();
    t = WS.replace_all(&t, "-").into_owned();
    t = DASHES.replace_all(&t, "-").into_owned();
    t.trim_matches('-').to_string()
}

/// `sanitize_title( $title, $fallback_title, $context )`.
///
/// Applies the `sanitize_title` filter; when nothing is hooked there (e.g. rf-formatting
/// isn't registered) the default callback `sanitize_title_with_dashes` is applied.
pub fn sanitize_title(ctx: &Ctx, title: &str, fallback: &str, context: &str) -> String {
    let raw = title.to_string();
    let mut t = title.to_string();
    if context == "save" {
        t = remove_accents(ctx, &t, "");
    }
    let out = if has_filter(ctx, "sanitize_title") {
        to_php_string(&apply_filters(ctx, "sanitize_title", json!(t), &[json!(raw), json!(context)]))
    } else {
        sanitize_title_with_dashes(&t, context)
    };
    if out.is_empty() { fallback.to_string() } else { out }
}

/// `sanitize_title_for_query()`.
pub fn sanitize_title_for_query(ctx: &Ctx, title: &str) -> String {
    sanitize_title(ctx, title, "", "query")
}

/// `sanitize_user( $username, $strict )`.
pub fn sanitize_user(ctx: &Ctx, username: &str, strict: bool) -> String {
    static OCTETS: Lazy<Regex> = Lazy::new(|| Regex::new(r"%([a-fA-F0-9][a-fA-F0-9])").unwrap());
    static ENTS: Lazy<Regex> = Lazy::new(|| Regex::new(r"&.+?;").unwrap());
    static STRICT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[^a-z0-9 _.\-@]").unwrap());
    static WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
    let raw = username.to_string();
    let mut u = wp_strip_all_tags(username, false);
    u = remove_accents(ctx, &u, "");
    u = OCTETS.replace_all(&u, "").into_owned();
    u = ENTS.replace_all(&u, "").into_owned();
    if strict {
        u = STRICT.replace_all(&u, "").into_owned();
    }
    u = u.trim().to_string();
    u = WS.replace_all(&u, " ").into_owned();
    rf_core::hooks::apply_filters_str(ctx, "sanitize_user", u, &[json!(raw), json!(strict)])
}

/// `esc_html( $text )` (with the `esc_html` filter).
pub fn esc_html(ctx: &Ctx, s: &str) -> String {
    rf_core::hooks::apply_filters_str(ctx, "esc_html", rf_core::escape::esc_html(s), &[json!(s)])
}

/// `esc_attr( $text )` (with the `attribute_escape` filter).
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    crate::posts::formatting::esc_attr(ctx, s)
}

/// `esc_js( $text )` (with the `js_escape` filter).
pub fn esc_js(ctx: &Ctx, s: &str) -> String {
    crate::posts::formatting::esc_js(ctx, s)
}

/// `wp_hash()` is pluggable (rf-auth); local HMAC-MD5 with the nonce salt.
pub fn wp_hash(ctx: &Ctx, data: &str, scheme: &str) -> String {
    use hmac::{Hmac, Mac};
    let (key_c, salt_c) = match scheme {
        "auth" => ("AUTH_KEY", "AUTH_SALT"),
        "secure_auth" => ("SECURE_AUTH_KEY", "SECURE_AUTH_SALT"),
        "logged_in" => ("LOGGED_IN_KEY", "LOGGED_IN_SALT"),
        _ => ("NONCE_KEY", "NONCE_SALT"),
    };
    let salt = format!("{}{}", ctx.cfg().salt_constant(key_c), ctx.cfg().salt_constant(salt_c));
    let salt = rf_core::hooks::apply_filters_str(ctx, "salt", salt, &[json!(scheme)]);
    type HmacMd5 = Hmac<md5::Md5>;
    let mut mac = <HmacMd5 as Mac>::new_from_slice(salt.as_bytes()).expect("hmac key");
    mac.update(data.as_bytes());
    let out = mac.finalize().into_bytes();
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// The site timezone: either a named zone or a fixed offset in seconds (the date-query
/// view of [`crate::posts::time::SiteTz`]).
pub enum SiteTz {
    Named(chrono_tz::Tz),
    Offset(i32),
}

/// `wp_timezone()` — delegates to [`crate::posts::time::wp_timezone`] (one implementation
/// for the crate).
pub fn wp_timezone(ctx: &Ctx) -> SiteTz {
    use chrono::Offset;
    match crate::posts::time::wp_timezone(ctx) {
        crate::posts::time::SiteTz::Named(tz) => SiteTz::Named(tz),
        crate::posts::time::SiteTz::Fixed(off) => SiteTz::Offset(off.fix().local_minus_utc()),
    }
}

/// `current_time( 'mysql', $gmt )` at the request time (`ctx.time()`), so rows written in
/// one request (e.g. `user_registered`) share one timestamp.
pub fn current_time_mysql(ctx: &Ctx, gmt: bool) -> String {
    let now = chrono::DateTime::from_timestamp(ctx.time(), 0).unwrap_or_default();
    if gmt {
        return fmt_mysql(&now.naive_utc());
    }
    match wp_timezone(ctx) {
        SiteTz::Named(tz) => fmt_mysql(&now.with_timezone(&tz).naive_local()),
        SiteTz::Offset(s) => fmt_mysql(&(now.naive_utc() + chrono::Duration::seconds(s as i64))),
    }
}

fn fmt_mysql(dt: &chrono::NaiveDateTime) -> String {
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Parse a MySQL `Y-m-d H:i:s` (or `Y-m-d`) date.
pub fn parse_mysql_date(s: &str) -> Option<chrono::NaiveDateTime> {
    let s = s.trim();
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M"))
        .ok()
        .or_else(|| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)))
}

/// `get_gmt_from_date( $date )`.
pub fn get_gmt_from_date(ctx: &Ctx, date: &str) -> String {
    let Some(local) = parse_mysql_date(date) else {
        return "1970-01-01 00:00:00".into();
    };
    match wp_timezone(ctx) {
        SiteTz::Named(tz) => {
            use chrono::TimeZone;
            match tz.from_local_datetime(&local).earliest() {
                Some(dt) => fmt_mysql(&dt.naive_utc()),
                None => fmt_mysql(&local),
            }
        }
        SiteTz::Offset(s) => fmt_mysql(&(local - chrono::Duration::seconds(s as i64))),
    }
}

/// `strtotime()` for a GMT MySQL datetime (`mysql2date('U', ...)`).
pub fn mysql_to_timestamp(s: &str) -> Option<i64> {
    parse_mysql_date(s).map(|d| d.and_utc().timestamp())
}

/// `COOKIEHASH` (`md5( siteurl )`), unless defined in wp-config.
pub fn cookiehash(ctx: &Ctx) -> String {
    if let Some(h) = ctx.cfg().constant("COOKIEHASH") {
        return h.to_string();
    }
    let siteurl = rf_core::options::get_option_str(ctx, "siteurl");
    rf_core::util::md5_hex(siteurl.as_bytes())
}

/// `EMPTY_TRASH_DAYS` (default 30).
pub fn empty_trash_days(ctx: &Ctx) -> i64 {
    ctx.cfg().constant("EMPTY_TRASH_DAYS").map(rf_core::php::intval).unwrap_or(30)
}

/// PHP `mb_strlen()`.
pub fn mb_strlen(s: &str) -> usize {
    s.chars().count()
}

/// PHP `mb_substr( $s, 0, $n )`.
pub fn mb_substr(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `wp_is_numeric_array()`.
pub fn is_list(v: &Value) -> bool {
    matches!(v, Value::Array(_))
}

/// Value → list of values (`(array) $v`).
pub fn as_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    }
}

/// Value → list of strings (`(array) $v`, stringified).
pub fn as_str_list(v: &Value) -> Vec<String> {
    as_list(v).iter().map(to_php_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(sanitize_title_with_dashes("Hello World!", "save"), "hello-world");
        assert_eq!(sanitize_title_with_dashes("Ünïcödé Tést", "save"), "%c3%bcn%c3%afc%c3%b6d%c3%a9-t%c3%a9st");
        assert_eq!(sanitize_title_with_dashes("a.b/c  d--e", "save"), "a-b-c-d-e");
        assert_eq!(esc_sql("it's \"x\"\\"), "it\\'s \\\"x\\\"\\\\");
        assert_eq!(wp_parse_id_list(&json!("1, 2,,3 2")), vec![1, 2, 3]);
        assert_eq!(utf8_uri_encode("é", 0), "%c3%a9");
    }
}
