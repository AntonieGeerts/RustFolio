//! Counting and mime-type helpers — ports of `_count_posts_cache_key()`,
//! `wp_count_posts()`, `wp_count_attachments()`, `get_post_mime_types()`,
//! `wp_match_mime_types()`, `wp_post_mime_type_where()`, `get_lastpostdate()`,
//! `get_lastpostmodified()`, `_get_last_post_time()`, and from functions.php
//! `wp_get_mime_types()`, `wp_get_ext_types()`, `get_allowed_mime_types()`,
//! `wp_check_filetype()`, `wp_ext2type()`.

use super::formatting::sanitize_key;
use crate::post_types::{get_post_stati, get_post_type_object, get_post_types, post_type_exists};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, RfResult, Value, json};

static MIME_TYPES: Lazy<IndexMap<String, String>> =
    Lazy::new(|| serde_json::from_str(include_str!("data/mime_types.json")).expect("mime_types.json"));
static EXT_TYPES: Lazy<IndexMap<String, Vec<String>>> =
    Lazy::new(|| serde_json::from_str(include_str!("data/ext_types.json")).expect("ext_types.json"));

fn value_to_string_map(v: Value) -> IndexMap<String, String> {
    v.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect()).unwrap_or_default()
}

/// `wp_get_mime_types()` — extension regex (`jpg|jpeg|jpe`) → mime type, after the
/// `mime_types` filter.
pub fn wp_get_mime_types(ctx: &Ctx) -> IndexMap<String, String> {
    if !rf_core::hooks::has_filter(ctx, "mime_types") {
        return MIME_TYPES.clone();
    }
    value_to_string_map(apply_filters(ctx, "mime_types", json!(*MIME_TYPES), &[]))
}

/// `wp_get_ext_types()` — file type group → extensions, after the `ext2type` filter.
pub fn wp_get_ext_types(ctx: &Ctx) -> IndexMap<String, Vec<String>> {
    if !rf_core::hooks::has_filter(ctx, "ext2type") {
        return EXT_TYPES.clone();
    }
    let v = apply_filters(ctx, "ext2type", json!(*EXT_TYPES), &[]);
    v.as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default()))
                .collect()
        })
        .unwrap_or_default()
}

/// `wp_ext2type( $ext )`.
pub fn wp_ext2type(ctx: &Ctx, ext: &str) -> Option<String> {
    let ext = ext.to_lowercase();
    wp_get_ext_types(ctx).into_iter().find(|(_, exts)| exts.contains(&ext)).map(|(t, _)| t)
}

/// `get_allowed_mime_types( $user )` (`None` = current user).
pub fn get_allowed_mime_types(ctx: &Ctx, user_id: Option<u64>) -> IndexMap<String, String> {
    let mut t = wp_get_mime_types(ctx);
    t.shift_remove("swf");
    t.shift_remove("exe");
    let unfiltered = match user_id {
        Some(u) if u > 0 => crate::capabilities::user_can(ctx, u, "unfiltered_html", &[]),
        _ => crate::capabilities::current_user_can(ctx, "unfiltered_html", &[]),
    };
    if !unfiltered {
        t.shift_remove("htm|html");
        t.shift_remove("js");
    }
    if !rf_core::hooks::has_filter(ctx, "upload_mimes") {
        return t;
    }
    let user = user_id.map(|u| json!(u)).unwrap_or(Value::Null);
    value_to_string_map(apply_filters(ctx, "upload_mimes", json!(t), &[user]))
}

/// `wp_check_filetype( $filename, $mimes )` → `(ext, type)`; `None` for `false`.
pub fn wp_check_filetype(
    ctx: &Ctx,
    filename: &str,
    mimes: Option<&IndexMap<String, String>>,
) -> (Option<String>, Option<String>) {
    let owned;
    let mimes = match mimes {
        Some(m) if !m.is_empty() => m,
        _ => {
            owned = get_allowed_mime_types(ctx, None);
            &owned
        }
    };
    for (ext_preg, mime) in mimes {
        let Some(re) = cached_regex(&format!(r"(?i)\.({ext_preg})$")) else { continue };
        if let Some(c) = re.captures(filename) {
            return (Some(c[1].to_string()), Some(mime.clone()));
        }
    }
    (None, None)
}

/// `regex::Regex::new( $pattern )` compiled once per process (the mime-type patterns are
/// the same on every call). Invalid patterns are cached as `None`. At most 4,096 patterns
/// are kept; later ones are compiled without caching.
fn cached_regex(pattern: &str) -> Option<regex::Regex> {
    static CACHE: Lazy<std::sync::Mutex<std::collections::HashMap<String, Option<regex::Regex>>>> = Lazy::new(Default::default);
    if let Some(re) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(pattern) {
        return re.clone();
    }
    let re = regex::Regex::new(pattern).ok();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() < 4096 {
        cache.insert(pattern.to_string(), re.clone());
    }
    re
}

/// `_count_posts_cache_key( $type, $perm )`.
pub fn _count_posts_cache_key(ctx: &Ctx, post_type: &str, perm: &str) -> String {
    let mut key = format!("posts-{post_type}");
    if perm == "readable" && ctx.is_user_logged_in()
        && let Some(pt) = get_post_type_object(ctx, post_type)
            && !crate::capabilities::current_user_can(ctx, pt.cap_of("read_private_posts"), &[]) {
                key.push_str(&format!("_{perm}_{}", ctx.current_user_id()));
            }
    key
}

/// `wp_count_posts( $type, $perm )` — an object status → count (database counts are
/// strings, missing statuses `0`, like PHP).
pub fn wp_count_posts(ctx: &Ctx, post_type: &str, perm: &str) -> RfResult<Value> {
    if !post_type_exists(ctx, post_type) {
        return Ok(json!({}));
    }
    let key = _count_posts_cache_key(ctx, post_type, perm);
    let stati = get_post_stati(ctx, &json!({}), "and");
    let cached = ctx.cache.borrow_mut().get(&key, "counts");
    if let Some(Value::Object(mut counts)) = cached {
        for s in &stati {
            counts.entry(s.clone()).or_insert(json!(0));
        }
        return Ok(apply_filters(ctx, "wp_count_posts", Value::Object(counts), &[json!(post_type), json!(perm)]));
    }
    let db = ctx.db();
    let posts = db.posts();
    let restricted = perm == "readable"
        && ctx.is_user_logged_in()
        && get_post_type_object(ctx, post_type)
            .is_some_and(|pt| !crate::capabilities::current_user_can(ctx, pt.cap_of("read_private_posts"), &[]));
    let rows = if restricted {
        let sql = format!(
            "SELECT post_status, COUNT(*) AS num_posts FROM ( SELECT post_status FROM {posts} WHERE post_type = ? AND post_status != 'private' UNION ALL SELECT post_status FROM {posts} WHERE post_type = ? AND post_status = 'private' AND post_author = ? ) AS filtered_posts GROUP BY post_status"
        );
        db.get_results(&sql, (post_type, post_type, ctx.current_user_id()))?
    } else {
        let sql = format!("SELECT post_status, COUNT(*) AS num_posts FROM {posts} WHERE post_type = ? GROUP BY post_status");
        db.get_results(&sql, (post_type,))?
    };
    let mut counts = Map::new();
    for s in &stati {
        counts.insert(s.clone(), json!(0));
    }
    for r in rows {
        counts.insert(r.s("post_status").to_string(), json!(r.s("num_posts")));
    }
    ctx.cache.borrow_mut().set(&key, Value::Object(counts.clone()), "counts");
    Ok(apply_filters(ctx, "wp_count_posts", Value::Object(counts), &[json!(post_type), json!(perm)]))
}

/// `wp_count_attachments( $mime_type )` — mime type → count, plus `trash`.
pub fn wp_count_attachments(ctx: &Ctx, mime_types: &[String]) -> RfResult<Value> {
    let key = if mime_types.is_empty() {
        "attachments".to_string()
    } else {
        format!("attachments:{}", mime_types.join("-").replace('/', "_"))
    };
    let cached = ctx.cache.borrow_mut().get(&key, "counts");
    let counts = match cached {
        Some(c) => c,
        None => {
            let and = wp_post_mime_type_where(mime_types, "");
            let db = ctx.db();
            let posts = db.posts();
            let rows = db.get_results(
                &format!(
                    "SELECT post_mime_type, COUNT( * ) AS num_posts FROM {posts} WHERE post_type = 'attachment' AND post_status != 'trash' {and} GROUP BY post_mime_type"
                ),
                (),
            )?;
            let mut m = Map::new();
            for r in rows {
                m.insert(r.s("post_mime_type").to_string(), json!(r.s("num_posts")));
            }
            let trash = db.get_var(
                &format!("SELECT COUNT( * ) FROM {posts} WHERE post_type = 'attachment' AND post_status = 'trash' {and}"),
                (),
            )?;
            m.insert("trash".into(), trash.map(Value::String).unwrap_or(Value::Null));
            ctx.cache.borrow_mut().set(&key, Value::Object(m.clone()), "counts");
            Value::Object(m)
        }
    };
    let arg = if mime_types.is_empty() { json!("") } else { json!(mime_types) };
    Ok(apply_filters(ctx, "wp_count_attachments", counts, &[arg]))
}

fn n_noop(singular: &str, plural: &str) -> Value {
    json!({"0": singular, "1": plural, "singular": singular, "plural": plural, "context": null, "domain": null})
}

/// Matcher for PHP's `preg_match( '!^(' . $mime_match . ')$!i', $ext )` (the extension
/// alternations of `wp_get_mime_types()`), built once per call instead of once per
/// extension × mime type (2,443 regex compiles per `get_post_mime_types()` before).
/// Plain alternations of literals (every core entry) are compared without a regex, ASCII
/// case-insensitively like PCRE's `/i` without `/u`; anything else is compiled once.
enum ExtMatcher {
    Literal(Vec<String>),
    Regex(Option<regex::Regex>),
}

impl ExtMatcher {
    fn new(pat: &str) -> Self {
        if pat.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'|') {
            ExtMatcher::Literal(pat.split('|').map(|a| a.to_string()).collect())
        } else {
            // Like the previous per-call compile: an invalid pattern never matches.
            ExtMatcher::Regex(regex::Regex::new(&format!("(?i)^({pat})$")).ok())
        }
    }

    fn is_match(&self, ext: &str) -> bool {
        match self {
            ExtMatcher::Literal(alts) => alts.iter().any(|a| a.eq_ignore_ascii_case(ext)),
            ExtMatcher::Regex(re) => re.as_ref().is_some_and(|re| re.is_match(ext)),
        }
    }
}

/// `get_post_mime_types()` — mime group → `[label, manage label, _n_noop counts]`.
pub fn get_post_mime_types(ctx: &Ctx) -> Value {
    let groups: [(&str, &str, &str, &str, &str); 6] = [
        ("image", "Images", "Manage Images", "Image", "Images"),
        ("audio", "Audio", "Manage Audio", "Audio", "Audio"),
        ("video", "Video", "Manage Video", "Video", "Video"),
        ("document", "Documents", "Manage Documents", "Document", "Documents"),
        ("spreadsheet", "Spreadsheets", "Manage Spreadsheets", "Spreadsheet", "Spreadsheets"),
        ("archive", "Archives", "Manage Archives", "Archive", "Archives"),
    ];
    let ext_types = wp_get_ext_types(ctx);
    let mime_types = wp_get_mime_types(ctx);
    let mut out = Map::new();
    let mut matchers: Option<Vec<(ExtMatcher, &String)>> = None;
    for (group, label, manage, one, many) in groups {
        let labels = json!([
            label,
            manage,
            n_noop(&format!("{one} <span class=\"count\">(%s)</span>"), &format!("{many} <span class=\"count\">(%s)</span>"))
        ]);
        if ["image", "audio", "video"].contains(&group) {
            out.insert(group.into(), labels);
            continue;
        }
        let Some(exts) = ext_types.get(group) else { continue };
        let matchers = matchers.get_or_insert_with(|| mime_types.iter().map(|(pat, mime)| (ExtMatcher::new(pat), mime)).collect::<Vec<_>>());
        let mut gm: Vec<String> = Vec::new();
        for ext in exts {
            for (m, mime) in matchers.iter() {
                if m.is_match(ext) {
                    if !gm.contains(*mime) {
                        gm.push((*mime).clone());
                    }
                    break;
                }
            }
        }
        out.insert(gm.join(","), labels);
    }
    apply_filters(ctx, "post_mime_types", Value::Object(out), &[])
}

/// `wp_match_mime_types( $wildcard_mime_types, $real_mime_types )`.
pub fn wp_match_mime_types(wildcards: &[&str], reals: &[&str]) -> IndexMap<String, Vec<String>> {
    const WILD: &str = "[-._a-z0-9]*";
    let mut patterns: Vec<(String, String)> = Vec::new();
    for ty in wildcards {
        for mime in ty.split(',').map(str::trim) {
            let re = regex::escape(&mime.replace('*', "__wildcard__")).replace("__wildcard__", WILD);
            patterns.push((ty.to_string(), format!("^{re}$")));
            if !mime.contains('/') {
                patterns.push((ty.to_string(), format!("^{re}/")));
                patterns.push((ty.to_string(), re));
            }
        }
    }
    // asort(): patterns of the same type are visited in string order.
    patterns.sort_by(|a, b| if a.0 == b.0 { a.1.cmp(&b.1) } else { std::cmp::Ordering::Equal });
    let mut matches: IndexMap<String, Vec<String>> = IndexMap::new();
    for (ty, pat) in patterns {
        let Some(re) = cached_regex(&pat) else { continue };
        for real in reals {
            if re.is_match(real) {
                let e = matches.entry(ty.clone()).or_default();
                if !e.iter().any(|r| r == real) {
                    e.push(real.to_string());
                }
            }
        }
    }
    matches
}

/// `wp_post_mime_type_where( $post_mime_types, $table_alias )`. A single string may be
/// passed as a one-element slice; it is split on commas like PHP does.
pub fn wp_post_mime_type_where(post_mime_types: &[String], table_alias: &str) -> String {
    static NON_GROUP: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"[^-*.a-zA-Z0-9]").unwrap());
    static NON_SUB: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"[^-*.+a-zA-Z0-9]").unwrap());
    static STARS: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\*+").unwrap());
    let list: Vec<String> = if post_mime_types.len() == 1 {
        post_mime_types[0].split(',').map(|s| s.trim().to_string()).collect()
    } else {
        post_mime_types.to_vec()
    };
    let col = if table_alias.is_empty() { "post_mime_type".to_string() } else { format!("{table_alias}.post_mime_type") };
    let mut clauses = Vec::new();
    for mime in list {
        let mime: String = mime.chars().filter(|c| !c.is_whitespace()).collect();
        let pattern = if let Some(pos) = mime.find('/') {
            let group = NON_GROUP.replace_all(&mime[..pos], "").into_owned();
            let sub = NON_SUB.replace_all(&mime[pos + 1..], "").into_owned();
            let sub = if sub.is_empty() || sub == "0" { "*".to_string() } else { sub.replace('/', "") };
            format!("{group}/{sub}")
        } else {
            let mut p = NON_GROUP.replace_all(&mime, "").into_owned();
            if !p.contains('*') {
                p.push_str("/*");
            }
            p
        };
        let pattern = STARS.replace_all(&pattern, "%").into_owned();
        if ["", "%", "%/%"].contains(&mime.as_str()) {
            return String::new();
        }
        if pattern.contains('%') {
            clauses.push(format!("{col} LIKE '{pattern}'"));
        } else {
            clauses.push(format!("{col} = '{pattern}'"));
        }
    }
    if clauses.is_empty() { String::new() } else { format!(" AND ({}) ", clauses.join(" OR ")) }
}

/// `_get_last_post_time( $timezone, $field, $post_type )`.
pub fn _get_last_post_time(ctx: &Ctx, timezone: &str, field: &str, post_type: &str) -> RfResult<Option<String>> {
    if field != "date" && field != "modified" {
        return Ok(None);
    }
    let tz = timezone.to_lowercase();
    let mut key = format!("lastpost{field}:{tz}");
    if post_type != "any" {
        key.push_str(&format!(":{}", sanitize_key(ctx, post_type)));
    }
    if let Some(v) = ctx.cache.borrow_mut().get(&key, "timeinfo") {
        return Ok(Some(to_php_string(&v)));
    }
    let types = if post_type == "any" {
        let names = get_post_types(ctx, &json!({"public": true}), "and");
        format!("'{}'", names.iter().map(|n| super::query::esc_sql(n)).collect::<Vec<_>>().join("', '"))
    } else {
        format!("'{}'", sanitize_key(ctx, post_type))
    };
    let db = ctx.db();
    let posts = db.posts();
    let sql = match tz.as_str() {
        "gmt" => format!(
            "SELECT post_{field}_gmt FROM {posts} WHERE post_status = 'publish' AND post_type IN ({types}) ORDER BY post_{field}_gmt DESC LIMIT 1"
        ),
        "blog" => format!(
            "SELECT post_{field} FROM {posts} WHERE post_status = 'publish' AND post_type IN ({types}) ORDER BY post_{field}_gmt DESC LIMIT 1"
        ),
        "server" => format!(
            "SELECT DATE_ADD(post_{field}_gmt, INTERVAL '0' SECOND) FROM {posts} WHERE post_status = 'publish' AND post_type IN ({types}) ORDER BY post_{field}_gmt DESC LIMIT 1"
        ),
        _ => return Ok(None),
    };
    let date = db.get_var(&sql, ())?.filter(|d| !d.is_empty());
    if let Some(d) = &date {
        ctx.cache.borrow_mut().set(&key, json!(d), "timeinfo");
    }
    Ok(date)
}

/// `get_lastpostdate( $timezone, $post_type )` — `None` for `false`.
pub fn get_lastpostdate(ctx: &Ctx, timezone: &str, post_type: &str) -> RfResult<Option<String>> {
    let d = _get_last_post_time(ctx, timezone, "date", post_type)?;
    let v = apply_filters(
        ctx,
        "get_lastpostdate",
        d.map(Value::String).unwrap_or(Value::Bool(false)),
        &[json!(timezone), json!(post_type)],
    );
    Ok(if v == Value::Bool(false) { None } else { Some(to_php_string(&v)) })
}

/// `get_lastpostmodified( $timezone, $post_type )` — `None` for `false`.
pub fn get_lastpostmodified(ctx: &Ctx, timezone: &str, post_type: &str) -> RfResult<Option<String>> {
    let pre = apply_filters(ctx, "pre_get_lastpostmodified", Value::Bool(false), &[json!(timezone), json!(post_type)]);
    if pre != Value::Bool(false) {
        return Ok(Some(to_php_string(&pre)));
    }
    let mut modified = _get_last_post_time(ctx, timezone, "modified", post_type)?;
    let date = get_lastpostdate(ctx, timezone, post_type)?;
    // `$lastpostdate > $lastpostmodified` (string comparison; false < any string).
    if date.as_deref().unwrap_or("") > modified.as_deref().unwrap_or("") && date.is_some() {
        modified = date;
    }
    let v = apply_filters(
        ctx,
        "get_lastpostmodified",
        modified.map(Value::String).unwrap_or(Value::Bool(false)),
        &[json!(timezone), json!(post_type)],
    );
    Ok(if v == Value::Bool(false) { None } else { Some(to_php_string(&v)) })
}

#[cfg(test)]
mod ext_matcher_tests {
    use super::ExtMatcher;

    #[test]
    fn literal_and_regex_patterns() {
        let m = ExtMatcher::new("jpg|jpeg|jpe");
        assert!(matches!(m, ExtMatcher::Literal(_)));
        assert!(m.is_match("JPEG") && m.is_match("jpe") && !m.is_match("jp") && !m.is_match("jpgx"));
        // A filtered `upload_mimes` key may be any PCRE fragment.
        let m = ExtMatcher::new("mp[34]|og.");
        assert!(matches!(m, ExtMatcher::Regex(Some(_))));
        assert!(m.is_match("MP4") && m.is_match("ogg") && !m.is_match("mp5") && !m.is_match("oggg"));
        // Invalid patterns never match (preg_match returns false).
        assert!(!ExtMatcher::new("a(b").is_match("a(b"));
        assert!(ExtMatcher::new("").is_match(""));
    }
}
