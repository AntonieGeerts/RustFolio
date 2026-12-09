//! Comments API: port of wp-includes/comment.php, `WP_Comment` and the comment parts of
//! comment-template.php (`comments_open()`, `pings_open()`) from WordPress 7.1.5.
//!
//! Conventions:
//! * A comment is the shared [`Comment`] struct; [`comment_to_value`] gives the PHP
//!   `WP_Comment` object shape (all properties are strings, like rows from `$wpdb`).
//! * `$commentdata` arrays are `Value` objects holding **unslashed** data (Rust callers do
//!   not use magic quotes), so the `wp_slash()` / `wp_unslash()` pairs are no-ops.
//! * Functions documented to return `WP_Error` return `RfResult<Result<T, WpError>>`.
//! * Where WordPress calls `wp_die()` (duplicate comment / flood when `$wp_error` is
//!   false) this module halts through `rf_core::http_api::wp_die()` when a
//!   `rf_core::http_api::WpDieHandler` is installed (no conversion needed by callers);
//!   without one it returns `Err(RfError::Wp(error))` where `error.data` holds the
//!   HTTP status, for the request handler to convert with rf-auth's `wp_die()`. Use
//!   [`comment_die_args`] to recognise these errors:
//!   ```ignore
//!   match rf_models::comments::wp_new_comment(ctx, &data, false) {
//!       Err(e) => match rf_models::comments::comment_die_args(&e) {
//!           Some((message, status)) => return Err(rf_auth::die::wp_die(ctx, message, "", status)),
//!           None => return Err(e),
//!       },
//!       Ok(r) => r,
//!   }
//!   ```
//! * Formatting filters on `pre_comment_*` (kses, `sanitize_text_field`, `wp_rel_ugc` ...)
//!   are registered by the formatting crate; this module only applies the hooks.

pub mod query;
pub mod template;

pub use query::{CommentQuery, CommentsResult, ThreadedComment, get_comments};

use crate::types::{Comment, Post};
use crate::users::util::{empty, isset, vs, wp_cache_set_last_changed, wp_strip_all_tags};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{absint, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfError, RfResult, Value, WpError, json};

/// `YEAR_IN_SECONDS`.
pub const YEAR_IN_SECONDS: i64 = 365 * 24 * 3600;

// ---------------------------------------------------------------------------------------
// WP_Comment
// ---------------------------------------------------------------------------------------

/// `WP_Comment` as a PHP-like object (`get_object_vars()` of the public properties).
pub fn comment_to_value(c: &Comment) -> Value {
    json!({
        "comment_ID": c.comment_id.to_string(),
        "comment_post_ID": c.comment_post_id.to_string(),
        "comment_author": c.comment_author,
        "comment_author_email": c.comment_author_email,
        "comment_author_url": c.comment_author_url,
        "comment_author_IP": c.comment_author_ip,
        "comment_date": c.comment_date,
        "comment_date_gmt": c.comment_date_gmt,
        "comment_content": c.comment_content,
        "comment_karma": c.comment_karma.to_string(),
        "comment_approved": c.comment_approved,
        "comment_agent": c.comment_agent,
        "comment_type": c.comment_type,
        "comment_parent": c.comment_parent.to_string(),
        "user_id": c.user_id.to_string(),
    })
}

/// `new WP_Comment( $object )`: builds a comment from an object/array value. `None` when
/// the value has no `comment_ID`.
pub fn comment_from_value(v: &Value) -> Option<Comment> {
    let m = v.as_object()?;
    m.get("comment_ID")?;
    let s = |k: &str| m.get(k).map(to_php_string).unwrap_or_default();
    let i = |k: &str| m.get(k).map(value_intval).unwrap_or(0);
    Some(Comment {
        comment_id: i("comment_ID").max(0) as u64,
        comment_post_id: i("comment_post_ID").max(0) as u64,
        comment_author: s("comment_author"),
        comment_author_email: s("comment_author_email"),
        comment_author_url: s("comment_author_url"),
        comment_author_ip: s("comment_author_IP"),
        comment_date: m.get("comment_date").map(to_php_string).unwrap_or_else(|| "0000-00-00 00:00:00".into()),
        comment_date_gmt: m.get("comment_date_gmt").map(to_php_string).unwrap_or_else(|| "0000-00-00 00:00:00".into()),
        comment_content: s("comment_content"),
        comment_karma: i("comment_karma"),
        comment_approved: m.get("comment_approved").map(to_php_string).unwrap_or_else(|| "1".into()),
        comment_agent: s("comment_agent"),
        comment_type: m.get("comment_type").map(to_php_string).unwrap_or_else(|| "comment".into()),
        comment_parent: i("comment_parent").max(0) as u64,
        user_id: i("user_id").max(0) as u64,
    })
}

/// `WP_Comment::get_instance( $id )`: cache group `comment` holds the raw row.
pub fn wp_comment_get_instance(ctx: &Ctx, id: i64) -> RfResult<Option<Comment>> {
    if id == 0 {
        return Ok(None);
    }
    let cached = ctx.cache.borrow_mut().get(&id.to_string(), "comment");
    if let Some(v) = cached.filter(Value::is_object) {
        return Ok(comment_from_value(&v));
    }
    if !ctx.app.has_db() {
        return Ok(None);
    }
    let db = ctx.db();
    let Some(row) = db.get_row(&format!("SELECT * FROM {} WHERE comment_ID = ? LIMIT 1", db.comments()), (id,))? else {
        return Ok(None);
    };
    let c = Comment::from_row(&row);
    ctx.cache.borrow_mut().add(&c.comment_id.to_string(), comment_to_value(&c), "comment");
    Ok(Some(c))
}

/// Applies the `get_comment` filter to a comment (`None` when a callback returns a
/// non-comment).
pub fn filter_comment_object(ctx: &Ctx, c: Comment) -> Option<Comment> {
    if !has_filter(ctx, "get_comment") {
        return Some(c);
    }
    comment_from_value(&apply_filters(ctx, "get_comment", comment_to_value(&c), &[]))
}

/// `get_comment( $comment )` for a comment ID.
pub fn get_comment(ctx: &Ctx, id: u64) -> RfResult<Option<Comment>> {
    Ok(wp_comment_get_instance(ctx, id as i64)?.and_then(|c| filter_comment_object(ctx, c)))
}

/// `get_comment( $comment, ARRAY_A )`: the comment as an array (`WP_Comment::to_array()`
/// includes the protected `children`, `populated_children` and `post_fields`).
pub fn get_comment_array(ctx: &Ctx, id: u64) -> RfResult<Option<Value>> {
    Ok(get_comment(ctx, id)?.map(|c| {
        let mut v = comment_to_value(&c);
        if let Value::Object(m) = &mut v {
            m.insert("children".into(), Value::Null);
            m.insert("populated_children".into(), json!(false));
            m.insert("post_fields".into(), json!(POST_FIELDS));
        }
        v
    }))
}

/// `WP_Comment::$post_fields`.
pub const POST_FIELDS: [&str; 21] = [
    "post_author", "post_date", "post_date_gmt", "post_content", "post_title", "post_excerpt", "post_status",
    "comment_status", "ping_status", "post_name", "to_ping", "pinged", "post_modified", "post_modified_gmt",
    "post_content_filtered", "post_parent", "guid", "menu_order", "post_type", "post_mime_type", "comment_count",
];

/// `WP_Comment::__get( $name )` for post fields (`$comment->post_title` etc.).
pub fn comment_post_field(ctx: &Ctx, c: &Comment, name: &str) -> RfResult<Option<Value>> {
    if !POST_FIELDS.contains(&name) || c.comment_post_id == 0 {
        return Ok(None);
    }
    Ok(crate::posts::get_post(ctx, c.comment_post_id)?.and_then(|p| p.to_value().get(name).cloned()))
}

/// `WP_Comment::get_children( $args )`.
pub fn comment_get_children(ctx: &Ctx, c: &Comment, args: &Value) -> RfResult<CommentsResult> {
    let mut a = match rf_core::util::wp_parse_args(
        args,
        &json!({"format": "tree", "status": "all", "hierarchical": "threaded", "orderby": ""}),
    ) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    a.insert("parent".into(), json!(c.comment_id));
    if a.get("count").is_some_and(truthy) {
        return get_comments(ctx, &Value::Object(a));
    }
    if a.get("fields").is_some_and(|f| f == "ids") {
        a.insert("count".into(), json!(false));
        return get_comments(ctx, &Value::Object(a));
    }
    a.insert("count".into(), json!(false));
    a.insert("fields".into(), json!(""));
    let flat = a.get("format").is_some_and(|f| f == "flat");
    let children = get_comments(ctx, &Value::Object(a.clone()))?;
    if flat {
        let mut out = Vec::new();
        for child in children.comments() {
            if child.comment_parent != c.comment_id {
                continue;
            }
            let mut ca = a.clone();
            ca.insert("format".into(), json!("flat"));
            ca.shift_remove("parent");
            let sub = comment_get_children(ctx, &child, &Value::Object(ca))?;
            out.push(child);
            out.extend(sub.comments());
        }
        return Ok(CommentsResult::Comments(out));
    }
    Ok(children)
}

// ---------------------------------------------------------------------------------------
// Queries & counts
// ---------------------------------------------------------------------------------------

/// `get_approved_comments( $post_id, $args )`.
pub fn get_approved_comments(ctx: &Ctx, post_id: u64, args: &Value) -> RfResult<CommentsResult> {
    if post_id == 0 {
        return Ok(CommentsResult::Comments(Vec::new()));
    }
    let a = rf_core::util::wp_parse_args(args, &json!({"status": 1, "post_id": post_id, "order": "ASC"}));
    get_comments(ctx, &a)
}

/// `get_comment_statuses()`.
pub fn get_comment_statuses() -> IndexMap<&'static str, &'static str> {
    IndexMap::from([("hold", "Unapproved"), ("approve", "Approved"), ("spam", "Spam"), ("trash", "Trash")])
}

/// `get_default_comment_status( $post_type, $comment_type )`.
pub fn get_default_comment_status(ctx: &Ctx, post_type: &str, comment_type: &str) -> String {
    crate::posts::insert::get_default_comment_status(ctx, post_type, comment_type)
}

/// `get_lastcommentmodified( $timezone )`. `None` is PHP `false`.
pub fn get_lastcommentmodified(ctx: &Ctx, timezone: &str) -> RfResult<Option<String>> {
    let tz = timezone.to_lowercase();
    let key = format!("lastcommentmodified:{tz}");
    if let Some(v) = ctx.cache.borrow_mut().get(&key, "timeinfo")
        && v != Value::Bool(false) {
            return Ok(Some(to_php_string(&v)));
        }
    let db = ctx.db();
    let c = db.comments();
    let date = match tz.as_str() {
        "gmt" => db.get_var(
            &format!("SELECT comment_date_gmt FROM {c} WHERE comment_approved = '1' ORDER BY comment_date_gmt DESC LIMIT 1"),
            (),
        )?,
        "blog" => db.get_var(
            &format!("SELECT comment_date FROM {c} WHERE comment_approved = '1' ORDER BY comment_date_gmt DESC LIMIT 1"),
            (),
        )?,
        "server" => db.get_var(
            &format!(
                "SELECT DATE_ADD(comment_date_gmt, INTERVAL '0' SECOND) FROM {c} WHERE comment_approved = '1' ORDER BY comment_date_gmt DESC LIMIT 1"
            ),
            (),
        )?,
        _ => None,
    };
    match date {
        Some(d) if !d.is_empty() => {
            ctx.cache.borrow_mut().set(&key, json!(d), "timeinfo");
            Ok(Some(d))
        }
        _ => Ok(None),
    }
}

/// `get_comment_count( $post_id )`: keys `approved`, `awaiting_moderation`, `spam`,
/// `trash`, `post-trashed`, `all`, `total_comments`.
pub fn get_comment_count(ctx: &Ctx, post_id: u64) -> RfResult<IndexMap<String, i64>> {
    let mut out: IndexMap<String, i64> = IndexMap::new();
    for (key, status) in [
        ("approved", "approve"),
        ("awaiting_moderation", "hold"),
        ("spam", "spam"),
        ("trash", "trash"),
        ("post-trashed", "post-trashed"),
    ] {
        let mut args = json!({"count": true, "update_comment_meta_cache": false, "orderby": "none", "status": status});
        if post_id > 0 {
            args["post_id"] = json!(post_id);
        }
        out.insert(key.into(), get_comments(ctx, &args)?.count() as i64);
    }
    let all = out["approved"] + out["awaiting_moderation"];
    out.insert("all".into(), all);
    out.insert("total_comments".into(), all + out["spam"]);
    Ok(out)
}

/// `wp_count_comments( $post_id )`: object with `approved`, `spam`, `trash`,
/// `post-trashed`, `all`, `total_comments`, `moderated` (as a JSON object).
pub fn wp_count_comments(ctx: &Ctx, post_id: u64) -> RfResult<Value> {
    let filtered = apply_filters(ctx, "wp_count_comments", json!([]), &[json!(post_id)]);
    if truthy(&filtered) {
        return Ok(filtered);
    }
    let key = format!("comments-{post_id}");
    if let Some(v) = ctx.cache.borrow_mut().get(&key, "counts") {
        return Ok(v);
    }
    let mut stats = get_comment_count(ctx, post_id)?;
    let moderated = stats.shift_remove("awaiting_moderation").unwrap_or(0);
    stats.insert("moderated".into(), moderated);
    let v = json!(stats);
    ctx.cache.borrow_mut().set(&key, v.clone(), "counts");
    Ok(v)
}

// ---------------------------------------------------------------------------------------
// Comment meta
// ---------------------------------------------------------------------------------------

/// `add_comment_meta( $comment_id, $meta_key, $meta_value, $unique )`.
pub fn add_comment_meta(ctx: &Ctx, comment_id: u64, key: &str, value: Value, unique: bool) -> RfResult<Option<u64>> {
    crate::meta::add_metadata(ctx, "comment", comment_id, key, value, unique)
}

/// `delete_comment_meta( $comment_id, $meta_key, $meta_value )`.
pub fn delete_comment_meta(ctx: &Ctx, comment_id: u64, key: &str, value: &Value) -> RfResult<bool> {
    crate::meta::delete_metadata(ctx, "comment", comment_id, key, value, false)
}

/// `get_comment_meta( $comment_id, $key, $single )`.
pub fn get_comment_meta(ctx: &Ctx, comment_id: u64, key: &str, single: bool) -> RfResult<Value> {
    crate::meta::get_metadata(ctx, "comment", comment_id, key, single)
}

/// `update_comment_meta( $comment_id, $meta_key, $meta_value, $prev_value )`.
pub fn update_comment_meta(ctx: &Ctx, comment_id: u64, key: &str, value: Value, prev: &Value) -> RfResult<bool> {
    crate::meta::update_metadata(ctx, "comment", comment_id, key, value, prev)
}

/// `wp_lazyload_comment_meta( $comment_ids )`: queue the comments' meta for lazy loading
/// (`WP_Metadata_Lazyloader`).
pub fn wp_lazyload_comment_meta(ctx: &Ctx, comment_ids: &[u64]) {
    if comment_ids.is_empty() {
        return;
    }
    crate::meta::wp_metadata_lazyloader_queue_objects(ctx, "comment", comment_ids);
}

// ---------------------------------------------------------------------------------------
// Cookies & commenter
// ---------------------------------------------------------------------------------------

/// Per-request `$_COOKIE` overrides written by [`sanitize_comment_cookies`].
#[derive(Default)]
pub struct CommentCookieState {
    pub cookies: IndexMap<String, String>,
}

fn cookie(ctx: &Ctx, name: &str) -> Option<String> {
    let st = ctx.st::<CommentCookieState>();
    if let Some(v) = st.borrow().cookies.get(name) {
        return Some(v.clone());
    }
    ctx.req.cookies.get(name).cloned()
}

/// `COOKIEPATH`.
pub fn cookiepath(ctx: &Ctx) -> String {
    if let Some(c) = ctx.cfg().constant("COOKIEPATH") {
        return c.to_string();
    }
    static HOST: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)https?://[^/]+").unwrap());
    HOST.replace_all(&format!("{}/", get_option_str(ctx, "home")), "").into_owned()
}

fn cookie_domain(ctx: &Ctx) -> String {
    ctx.cfg().constant("COOKIE_DOMAIN").map(str::to_string).unwrap_or_default()
}

/// `wp_set_comment_cookies( $comment, $user, $cookies_consent )`.
pub fn wp_set_comment_cookies(ctx: &Ctx, comment: &Comment, user: &crate::types::User, cookies_consent: bool) {
    if user.exists() {
        return;
    }
    let hash = crate::posts::cookiehash(ctx);
    let (path, domain) = (cookiepath(ctx), cookie_domain(ctx));
    if !cookies_consent {
        let past = ctx.time() - YEAR_IN_SECONDS;
        for n in ["comment_author_", "comment_author_email_", "comment_author_url_"] {
            ctx.set_cookie(&format!("{n}{hash}"), " ", past, &path, &domain, false, false);
        }
        return;
    }
    let lifetime = ctx.time() + apply_filters_i64_local(ctx, "comment_cookie_lifetime", YEAR_IN_SECONDS);
    let secure = rf_core::links::home_url(ctx, "").starts_with("https:");
    ctx.set_cookie(&format!("comment_author_{hash}"), &comment.comment_author, lifetime, &path, &domain, secure, false);
    ctx.set_cookie(&format!("comment_author_email_{hash}"), &comment.comment_author_email, lifetime, &path, &domain, secure, false);
    let url = crate::posts::formatting::esc_url_local(&comment.comment_author_url, "display");
    ctx.set_cookie(&format!("comment_author_url_{hash}"), &url, lifetime, &path, &domain, secure, false);
}

fn apply_filters_i64_local(ctx: &Ctx, tag: &str, v: i64) -> i64 {
    rf_core::hooks::apply_filters_i64(ctx, tag, v, &[])
}

/// `sanitize_comment_cookies()`: stores the sanitized values as per-request overrides.
pub fn sanitize_comment_cookies(ctx: &Ctx) {
    let hash = crate::posts::cookiehash(ctx);
    let st = ctx.st::<CommentCookieState>();
    let names = [
        (format!("comment_author_{hash}"), "pre_comment_author_name", true),
        (format!("comment_author_email_{hash}"), "pre_comment_author_email", true),
        (format!("comment_author_url_{hash}"), "pre_comment_author_url", false),
    ];
    for (name, filter, attr) in names {
        let Some(raw) = ctx.req.cookies.get(&name).cloned() else { continue };
        let mut v = apply_filters_str(ctx, filter, raw, &[]);
        if attr {
            v = crate::posts::formatting::esc_attr(ctx, &v);
        }
        st.borrow_mut().cookies.insert(name, v);
    }
}

/// `wp_get_current_commenter()`: `comment_author`, `comment_author_email`,
/// `comment_author_url`.
pub fn wp_get_current_commenter(ctx: &Ctx) -> Value {
    let hash = crate::posts::cookiehash(ctx);
    let g = |n: &str| cookie(ctx, &format!("{n}{hash}")).unwrap_or_default();
    let v = json!({
        "comment_author": g("comment_author_"),
        "comment_author_email": g("comment_author_email_"),
        "comment_author_url": g("comment_author_url_"),
    });
    apply_filters(ctx, "wp_get_current_commenter", v, &[])
}

/// `wp_get_unapproved_comment_author_email()`.
pub fn wp_get_unapproved_comment_author_email(ctx: &Ctx) -> RfResult<String> {
    let mut email = String::new();
    let g = |k: &str| ctx.req.get.get(k).cloned().unwrap_or(Value::Null);
    if truthy(&g("unapproved")) && truthy(&g("moderation-hash")) {
        let id = value_intval(&g("unapproved"));
        if id > 0
            && let Some(c) = get_comment(ctx, id as u64)? {
                let hash = crate::users::util::wp_hash(ctx, &c.comment_date_gmt, "nonce");
                if to_php_string(&g("moderation-hash")) == hash {
                    let expires = crate::posts::time::strtotime_gmt(&c.comment_date_gmt).map(|t| t + 600).unwrap_or(0);
                    if ctx.time() < expires {
                        email = c.comment_author_email;
                    }
                }
            }
    }
    if email.is_empty() {
        email = vs(&wp_get_current_commenter(ctx)["comment_author_email"]);
    }
    Ok(email)
}

// ---------------------------------------------------------------------------------------
// Moderation checks
// ---------------------------------------------------------------------------------------

fn word_matches(word: &str, hay: &str) -> bool {
    match Regex::new(&format!("(?i){}", regex::escape(word))) {
        Ok(re) => re.is_match(hay),
        Err(_) => hay.to_lowercase().contains(&word.to_lowercase()),
    }
}

/// `'1' === get_option( $name )`.
fn option_is_string_one(ctx: &Ctx, name: &str) -> bool {
    matches!(get_option(ctx, name), Value::String(s) if s == "1")
}

/// `check_comment( $author, $email, $url, $comment, $user_ip, $user_agent, $comment_type )`.
#[allow(clippy::too_many_arguments)]
pub fn check_comment(
    ctx: &Ctx,
    author: &str,
    email: &str,
    url: &str,
    comment: &str,
    user_ip: &str,
    user_agent: &str,
    comment_type: &str,
) -> RfResult<bool> {
    // PHP compares strictly (`'1' === get_option( ... )`): a non-string value (e.g. an
    // integer just passed to `update_option()` in the same request) does not match.
    if option_is_string_one(ctx, "comment_moderation") {
        return Ok(false);
    }
    let comment = apply_filters_str(ctx, "comment_text", comment, &[Value::Null, json!([])]);
    let max_links = value_intval(&get_option(ctx, "comment_max_links"));
    if truthy(&get_option(ctx, "comment_max_links")) {
        static LINKS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)<a [^>]*href").unwrap());
        let n = LINKS.find_iter(&comment).count() as i64;
        let n = rf_core::hooks::apply_filters_i64(ctx, "comment_max_links_url", n, &[json!(url), json!(comment)]);
        if n >= max_links {
            return Ok(false);
        }
    }
    let mod_keys = get_option_str(ctx, "moderation_keys").trim().to_string();
    if !mod_keys.is_empty() {
        for word in mod_keys.split('\n') {
            let word = word.trim();
            if word.is_empty() || word == "0" {
                continue;
            }
            for hay in [author, email, url, comment.as_str(), user_ip, user_agent] {
                if word_matches(word, hay) {
                    return Ok(false);
                }
            }
        }
    }
    if option_is_string_one(ctx, "comment_previously_approved") {
        let db = ctx.db();
        let c = db.comments();
        if comment_type != "trackback" && comment_type != "pingback" && !author.is_empty() && !email.is_empty() {
            let user = crate::users::get_user_by(ctx, "email", email)?;
            let ok = match user.filter(|u| u.id > 0) {
                Some(u) => db.get_var(
                    &format!("SELECT comment_approved FROM {c} WHERE user_id = ? AND comment_approved = '1' LIMIT 1"),
                    (u.id,),
                )?,
                None => db.get_var(
                    &format!(
                        "SELECT comment_approved FROM {c} WHERE comment_author = ? AND comment_author_email = ? AND comment_approved = '1' LIMIT 1"
                    ),
                    (author, email),
                )?,
            };
            return Ok(ok.as_deref() == Some("1") && (mod_keys.is_empty() || !email.contains(&mod_keys)));
        } else if comment_type == "pingback" {
            let source_id = value_intval(&apply_filters(ctx, "rf_url_to_postid", json!(0), &[json!(url)])).max(0) as u64;
            let approve = source_id > 0 && crate::posts::get_post_status(ctx, source_id)?.as_deref() == Some("publish");
            return Ok(apply_filters_bool(ctx, "wp_auto_approve_ping", approve, &[json!(source_id), json!(url)]));
        } else {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `wp_check_comment_disallowed_list( $author, $email, $url, $comment, $user_ip, $user_agent )`.
pub fn wp_check_comment_disallowed_list(
    ctx: &Ctx,
    author: &str,
    email: &str,
    url: &str,
    comment: &str,
    user_ip: &str,
    user_agent: &str,
) -> bool {
    let args = [json!(author), json!(email), json!(url), json!(comment), json!(user_ip), json!(user_agent)];
    do_action(ctx, "wp_blacklist_check", &args);
    do_action(ctx, "wp_check_comment_disallowed_list", &args);
    let mod_keys = get_option_str(ctx, "disallowed_keys").trim().to_string();
    if mod_keys.is_empty() {
        return false;
    }
    let without_html = wp_strip_all_tags(comment, false);
    for word in mod_keys.split('\n') {
        let word = word.trim();
        if word.is_empty() || word == "0" {
            continue;
        }
        for hay in [author, email, url, comment, without_html.as_str(), user_ip, user_agent] {
            if word_matches(word, hay) {
                return true;
            }
        }
    }
    false
}

/// `wp_get_comment_fields_max_lengths()` (column lengths of the stock MySQL schema).
pub fn wp_get_comment_fields_max_lengths(ctx: &Ctx) -> IndexMap<String, i64> {
    let lengths = json!({
        "comment_author": 245, "comment_author_email": 100, "comment_author_url": 200, "comment_content": 65525
    });
    let v = apply_filters(ctx, "wp_get_comment_fields_max_lengths", lengths, &[]);
    v.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), value_intval(v))).collect()).unwrap_or_default()
}

/// `wp_check_comment_data_max_lengths( $comment_data )`.
pub fn wp_check_comment_data_max_lengths(ctx: &Ctx, data: &Value) -> Result<(), WpError> {
    let max = wp_get_comment_fields_max_lengths(ctx);
    let checks = [
        ("comment_author", "comment_author_column_length", "<strong>Error:</strong> Your name is too long."),
        ("comment_author_email", "comment_author_email_column_length", "<strong>Error:</strong> Your email address is too long."),
        ("comment_author_url", "comment_author_url_column_length", "<strong>Error:</strong> Your URL is too long."),
        ("comment_content", "comment_content_column_length", "<strong>Error:</strong> Your comment is too long."),
    ];
    for (field, code, msg) in checks {
        if isset(data, field) && vs(&data[field]).len() as i64 > max.get(field).copied().unwrap_or(i64::MAX) {
            return Err(WpError::with_data(code, msg, json!(200)));
        }
    }
    Ok(())
}

/// `wp_check_comment_data( $comment_data )`: the approval status (`1`, `0`, `"spam"`,
/// `"trash"` or a `pre_comment_approved` filter value). A `WP_Error` from the filter is
/// returned as `Err`.
pub fn wp_check_comment_data(ctx: &Ctx, data: &Value) -> RfResult<Result<Value, WpError>> {
    let s = |k: &str| data.get(k).map(to_php_string).unwrap_or_default();
    let mut respected = false;
    if !empty(data.get("user_id").unwrap_or(&Value::Null)) {
        let uid = absint(&data["user_id"]);
        let user = crate::users::get_userdata(ctx, uid)?;
        let db = ctx.db();
        let post_author = db
            .get_var(&format!("SELECT post_author FROM {} WHERE ID = ? LIMIT 1", db.posts()), (absint(&data["comment_post_ID"]),))?
            .map(|s| rf_core::php::intval(&s))
            .unwrap_or(0);
        // `$comment_data['user_id'] === $post_author`: only an int user_id can match.
        let same = data["user_id"].as_i64() == Some(post_author);
        if let Some(u) = user {
            respected = same || crate::capabilities::user_can_obj(ctx, &u, "moderate_comments", &[]);
        } else {
            respected = false;
        }
    }
    let approved = if respected {
        json!(1)
    } else {
        let mut a = if check_comment(
            ctx,
            &s("comment_author"),
            &s("comment_author_email"),
            &s("comment_author_url"),
            &s("comment_content"),
            &s("comment_author_IP"),
            &s("comment_agent"),
            &s("comment_type"),
        )? {
            json!(1)
        } else {
            json!(0)
        };
        if wp_check_comment_disallowed_list(
            ctx,
            &s("comment_author"),
            &s("comment_author_email"),
            &s("comment_author_url"),
            &s("comment_content"),
            &s("comment_author_IP"),
            &s("comment_agent"),
        ) {
            a = json!(if empty_trash_days(ctx) > 0 { "trash" } else { "spam" });
        }
        a
    };
    let v = apply_filters(ctx, "pre_comment_approved", approved, std::slice::from_ref(data));
    if let Some(e) = crate::terms::wp_error_from_value(&v) {
        return Ok(Err(e));
    }
    Ok(Ok(v))
}

/// `EMPTY_TRASH_DAYS` (default 30).
pub fn empty_trash_days(ctx: &Ctx) -> i64 {
    ctx.cfg().constant("EMPTY_TRASH_DAYS").map(rf_core::php::intval).unwrap_or(30)
}

/// The PHP `wp_die( $message, $status )` call behind an `Err(RfError::Wp(..))` returned by
/// [`wp_new_comment`] / [`wp_allow_comment`] / [`wp_check_comment_flood`] paths with
/// `$wp_error = false` (`comment_duplicate` → 409, `comment_flood` → 429, ...):
/// `Some((message, status))`, to render with `rf_auth::die::wp_die(ctx, message, "", status)`.
/// `None` for any other error.
pub fn comment_die_args(err: &RfError) -> Option<(String, u16)> {
    let RfError::Wp(e) = err else { return None };
    let status = e.get_error_data(None).and_then(|d| d.get("status").or_else(|| d.get("response"))).map(value_intval)?;
    Some((e.get_error_message().to_string(), u16::try_from(status).ok()?))
}

/// PHP `wp_die( $message, 409|429 )`. When a `rf_core::http_api::WpDieHandler` is installed
/// (the binary wires rf-auth's die page), this is the halting `wp_die()` itself; otherwise
/// the `Err(RfError::Wp(..))` described in the module docs ([`comment_die_args`]).
fn die_error(ctx: &Ctx, code: &str, message: String, status: i64) -> RfError {
    if ctx.reg::<rf_core::http_api::WpDieHandler>().is_some() {
        if code == "comment_flood" && rf_core::http_api::wp_doing_ajax(ctx) {
            // `if ( wp_doing_ajax() ) die( $comment_flood_message );`
            ctx.echo(&message);
            return RfError::halt(ctx.take_exit_response());
        }
        return rf_core::http_api::wp_die(ctx, &message, "", &json!({"response": status}));
    }
    RfError::Wp(Box::new(WpError::with_data(code, message, json!({"response": status, "status": status}))))
}

/// `wp_allow_comment( $commentdata, $wp_error )`: duplicate and flood checks, then
/// [`wp_check_comment_data`]. With `wp_error == false` the PHP `wp_die()` paths return
/// `Err(RfError::Wp(..))`.
pub fn wp_allow_comment(ctx: &Ctx, data: &Value, wp_error: bool) -> RfResult<Result<Value, WpError>> {
    let db = ctx.db();
    let s = |k: &str| data.get(k).map(to_php_string).unwrap_or_default();
    let mut sql = format!(
        "SELECT comment_ID FROM {} WHERE comment_post_ID = {} AND comment_parent = {} AND comment_approved != 'trash' AND ( comment_author = {} ",
        db.comments(),
        value_intval(data.get("comment_post_ID").unwrap_or(&Value::Null)),
        crate::users::util::q(&s("comment_parent")),
        crate::users::util::q(&s("comment_author")),
    );
    if truthy(data.get("comment_author_email").unwrap_or(&Value::Null)) {
        sql.push_str(&format!("AND comment_author_email = {} ", crate::users::util::q(&s("comment_author_email"))));
    }
    sql.push_str(&format!(") AND comment_content = {} LIMIT 1", crate::users::util::q(&s("comment_content"))));
    let dupe = db.get_var(&sql, ())?.map(Value::String).unwrap_or(Value::Null);
    let dupe = apply_filters(ctx, "duplicate_comment_id", dupe, std::slice::from_ref(data));
    if truthy(&dupe) {
        do_action(ctx, "comment_duplicate_trigger", std::slice::from_ref(data));
        let msg = apply_filters_str(
            ctx,
            "comment_duplicate_message",
            rf_core::l10n::__(ctx, "Duplicate comment detected; it looks as though you&#8217;ve already said that!", "default"),
            &[],
        );
        if wp_error {
            return Ok(Err(WpError::with_data("comment_duplicate", msg, json!(409))));
        }
        return Err(die_error(ctx, "comment_duplicate", msg, 409));
    }
    let flood_args =
        [json!(s("comment_author_IP")), json!(s("comment_author_email")), json!(s("comment_date_gmt")), json!(wp_error)];
    do_action(ctx, "check_comment_flood", &flood_args);
    let is_flood = apply_filters(ctx, "wp_is_comment_flood", json!(false), &flood_args);
    if let Some(Value::String(msg)) = is_flood.get("rf_die") {
        // wp_check_comment_flood() asked to die (avoid_die false).
        return Err(die_error(ctx, "comment_flood", msg.clone(), 429));
    }
    if truthy(&is_flood) {
        let msg = apply_filters_str(
                ctx,
                "comment_flood_message",
                rf_core::l10n::__(ctx, "You are posting comments too quickly. Slow down.", "default"),
                &[],
            );
        return Ok(Err(WpError::with_data("comment_flood", msg, json!(429))));
    }
    wp_check_comment_data(ctx, data)
}

/// `check_comment_flood_db()`: hooks [`wp_check_comment_flood`] onto `wp_is_comment_flood`.
pub fn check_comment_flood_db(ctx: &Ctx) {
    let hooked = ctx.hooks.borrow().has_filter("wp_is_comment_flood", Some("wp_check_comment_flood")).is_some();
    if !hooked {
        rf_core::hooks::add_filter(ctx, "wp_is_comment_flood", "wp_check_comment_flood", 10, |ctx, v, args| {
            let g = |i: usize| args.get(i).map(to_php_string).unwrap_or_default();
            let avoid_die = args.get(3).map(truthy).unwrap_or(false);
            match wp_check_comment_flood(ctx, v == Value::Bool(true), &g(0), &g(1), &g(2), avoid_die) {
                Ok(Ok(b)) => json!(b),
                // The die path: signal wp_allow_comment() through the filter value.
                Ok(Err(msg)) => json!({"rf_die": msg}),
                Err(_) => json!(false),
            }
        });
    }
}

/// `wp_check_comment_flood( $is_flood, $ip, $email, $date, $avoid_die )`.
/// `Ok(Err(message))` is the PHP `wp_die( $comment_flood_message, 429 )` path.
pub fn wp_check_comment_flood(
    ctx: &Ctx,
    is_flood: bool,
    ip: &str,
    email: &str,
    date: &str,
    avoid_die: bool,
) -> RfResult<Result<bool, String>> {
    if is_flood {
        return Ok(Ok(true));
    }
    if crate::capabilities::current_user_can(ctx, "manage_options", &[])
        || crate::capabilities::current_user_can(ctx, "moderate_comments", &[])
    {
        return Ok(Ok(false));
    }
    let hour_ago = chrono::DateTime::from_timestamp(ctx.time() - 3600, 0)
        .unwrap_or_default()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let (user, col) = if crate::users::is_user_logged_in(ctx) {
        (crate::users::get_current_user_id(ctx).to_string(), "`user_id`")
    } else {
        (ip.to_string(), "`comment_author_IP`")
    };
    let db = ctx.db();
    let sql = format!(
        "SELECT `comment_date_gmt` FROM `{}` WHERE `comment_date_gmt` >= ? AND ( {col} = ? OR `comment_author_email` = ? ) ORDER BY `comment_date_gmt` DESC LIMIT 1",
        db.comments()
    );
    let last = db.get_var(&sql, (hour_ago, user, email.to_string()))?;
    if let Some(last) = last.filter(|s| !s.is_empty()) {
        let t_last = crate::posts::time::strtotime_gmt(&last).unwrap_or(0);
        let t_new = crate::posts::time::strtotime_gmt(date).unwrap_or(0);
        let die = apply_filters_bool(ctx, "comment_flood_filter", false, &[json!(t_last), json!(t_new)]);
        if die {
            do_action(ctx, "comment_flood_trigger", &[json!(t_last), json!(t_new)]);
            if avoid_die {
                return Ok(Ok(true));
            }
            let msg = apply_filters_str(
                ctx,
                "comment_flood_message",
                rf_core::l10n::__(ctx, "You are posting comments too quickly. Slow down.", "default"),
                &[],
            );
            return Ok(Err(msg));
        }
    }
    Ok(Ok(false))
}

/// `wp_throttle_comment_flood( $block, $time_lastcomment, $time_newcomment )`.
pub fn wp_throttle_comment_flood(block: bool, time_lastcomment: i64, time_newcomment: i64) -> bool {
    if block {
        return block;
    }
    time_newcomment - time_lastcomment < 15
}

// ---------------------------------------------------------------------------------------
// Pagination helpers
// ---------------------------------------------------------------------------------------

/// `separate_comments( $comments )`: `comment`, `trackback`, `pingback`, `pings` (+ any
/// custom types).
pub fn separate_comments(comments: &[Comment]) -> IndexMap<String, Vec<Comment>> {
    let mut out: IndexMap<String, Vec<Comment>> =
        ["comment", "trackback", "pingback", "pings"].iter().map(|k| (k.to_string(), Vec::new())).collect();
    for c in comments {
        let t = if c.comment_type.is_empty() { "comment".to_string() } else { c.comment_type.clone() };
        out.entry(t.clone()).or_default().push(c.clone());
        if t == "trackback" || t == "pingback" {
            out.entry("pings".into()).or_default().push(c.clone());
        }
    }
    out
}

/// `Walker_Comment::get_number_of_root_elements()`: comments whose parent is 0.
pub fn get_number_of_root_elements(comments: &[Comment]) -> usize {
    comments.iter().filter(|c| c.comment_parent == 0).count()
}

/// `get_comment_pages_count( $comments, $per_page, $threaded )` for an explicit list
/// (the `$wp_query` fallbacks belong to the query layer). `per_page`/`threaded` `None`
/// read the `comments_per_page` / `thread_comments` options.
pub fn get_comment_pages_count(ctx: &Ctx, comments: &[Comment], per_page: Option<i64>, threaded: Option<bool>) -> i64 {
    if comments.is_empty() {
        return 0;
    }
    if !truthy(&get_option(ctx, "page_comments")) {
        return 1;
    }
    let mut per_page = per_page.unwrap_or(0);
    if per_page == 0 {
        per_page = value_intval(&get_option(ctx, "comments_per_page"));
    }
    if per_page == 0 {
        return 1;
    }
    let threaded = threaded.unwrap_or_else(|| truthy(&get_option(ctx, "thread_comments")));
    let n = if threaded { get_number_of_root_elements(comments) } else { comments.len() } as f64;
    (n / per_page as f64).ceil() as i64
}

/// `get_page_of_comment( $comment_id, $args )`. `None` when the comment does not exist.
/// The `comments_per_page` query var is read from the `rf_comments_per_page_query_var`
/// filter (empty by default).
pub fn get_page_of_comment(ctx: &Ctx, comment_id: u64, args: &Value) -> RfResult<Option<i64>> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(None) };
    let mut a = match rf_core::util::wp_parse_args(args, &json!({"type": "all", "page": "", "per_page": "", "max_depth": ""})) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let original = Value::Object(a.clone());
    let mut page: Option<i64> = None;
    if truthy(&get_option(ctx, "page_comments")) {
        if a["per_page"] == json!("") {
            a.insert("per_page".into(), apply_filters(ctx, "rf_comments_per_page_query_var", json!(""), &[]));
        }
        if a["per_page"] == json!("") {
            a.insert("per_page".into(), get_option(ctx, "comments_per_page"));
        }
    }
    if empty(&a["per_page"]) {
        a.insert("per_page".into(), json!(0));
        a.insert("page".into(), json!(0));
    }
    let per_page = rf_core::php::floatval(&to_php_string(&a["per_page"]));
    if per_page < 1.0 {
        page = Some(1);
    }
    if page.is_none() {
        if a["max_depth"] == json!("") {
            let d = if truthy(&get_option(ctx, "thread_comments")) { get_option(ctx, "thread_comments_depth") } else { json!(-1) };
            a.insert("max_depth".into(), d);
        }
        if value_intval(&a["max_depth"]) > 1 && comment.comment_parent != 0 {
            return get_page_of_comment(ctx, comment.comment_parent, &Value::Object(a));
        }
        let db = ctx.db();
        let mut cargs = json!({
            "type": a["type"].clone(),
            "post_id": comment.comment_post_id,
            "fields": "ids",
            "count": true,
            "status": "approve",
            "orderby": "none",
            "parent": 0,
            "date_query": [{"column": format!("{}.comment_date_gmt", db.comments()), "before": comment.comment_date_gmt}],
        });
        if crate::users::is_user_logged_in(ctx) {
            cargs["include_unapproved"] = json!([crate::users::get_current_user_id(ctx)]);
        } else {
            let email = wp_get_unapproved_comment_author_email(ctx)?;
            if !email.is_empty() {
                cargs["include_unapproved"] = json!([email]);
            }
        }
        let cargs = apply_filters(ctx, "get_page_of_comment_query_args", cargs, &[]);
        let older = CommentQuery::new().query(ctx, &cargs)?.count() as f64;
        page = Some(if older == 0.0 { 1 } else { ((older + 1.0) / per_page).ceil() as i64 });
    }
    let v = apply_filters(
        ctx,
        "get_page_of_comment",
        json!(page.unwrap_or(1)),
        &[Value::Object(a), original, json!(comment_id)],
    );
    Ok(Some(value_intval(&v)))
}

// ---------------------------------------------------------------------------------------
// Status changes
// ---------------------------------------------------------------------------------------

/// `wp_get_comment_status( $comment_id )`: `approved`, `unapproved`, `spam`, `trash`, or
/// `None` (PHP `false`).
pub fn wp_get_comment_status(ctx: &Ctx, comment_id: u64) -> RfResult<Option<&'static str>> {
    let Some(c) = get_comment(ctx, comment_id)? else { return Ok(None) };
    Ok(match c.comment_approved.as_str() {
        "1" => Some("approved"),
        "0" => Some("unapproved"),
        "spam" => Some("spam"),
        "trash" => Some("trash"),
        _ => None,
    })
}

/// `wp_transition_comment_status( $new_status, $old_status, $comment )`.
pub fn wp_transition_comment_status(ctx: &Ctx, new_status: &str, old_status: &str, comment: &Comment) {
    let map = |s: &str| -> String {
        match s {
            "0" | "hold" => "unapproved".into(),
            "1" | "approve" => "approved".into(),
            o => o.to_string(),
        }
    };
    let (new_s, old_s) = (map(new_status), map(old_status));
    let cv = comment_to_value(comment);
    if new_s != old_s {
        do_action(ctx, "transition_comment_status", &[json!(new_s), json!(old_s), cv.clone()]);
        do_action(ctx, &format!("comment_{old_s}_to_{new_s}"), std::slice::from_ref(&cv));
    }
    do_action(ctx, &format!("comment_{new_s}_{}", comment.comment_type), &[json!(comment.comment_id.to_string()), cv]);
}

/// `_clear_modified_cache_on_transition_comment_status( $new_status, $old_status )`.
pub fn _clear_modified_cache_on_transition_comment_status(ctx: &Ctx, new_status: &str, old_status: &str) {
    if new_status == "approved" || old_status == "approved" {
        clear_lastcommentmodified(ctx);
    }
}

fn clear_lastcommentmodified(ctx: &Ctx) {
    let mut c = ctx.cache.borrow_mut();
    for tz in ["server", "gmt", "blog"] {
        c.delete(&format!("lastcommentmodified:{tz}"), "timeinfo");
    }
}

/// `wp_set_comment_status( $comment_id, $comment_status, $wp_error )`. `Ok(Ok(false))` is
/// PHP `false`.
pub fn wp_set_comment_status(ctx: &Ctx, comment_id: u64, comment_status: &str, wp_error: bool) -> RfResult<Result<bool, WpError>> {
    let status = match comment_status {
        "hold" | "0" => "0",
        "approve" | "1" => "1",
        "spam" => "spam",
        "trash" => "trash",
        _ => return Ok(Ok(false)),
    };
    let Some(old) = get_comment(ctx, comment_id)? else { return Ok(Ok(false)) };
    let db = ctx.db();
    let n = db.update(&db.comments(), &[("comment_approved", DbValue::from(status))], &[("comment_ID", DbValue::from(old.comment_id))]);
    if !matches!(n, Ok(n) if n > 0) {
        if wp_error {
            let err = n.err().map(|e| e.to_string()).unwrap_or_default();
            return Ok(Err(WpError::with_data("db_update_error", "Could not update comment status.", json!(err))));
        }
        return Ok(Ok(false));
    }
    clean_comment_cache(ctx, &[old.comment_id]);
    let comment = get_comment(ctx, old.comment_id)?.unwrap_or_else(|| old.clone());
    do_action(ctx, "wp_set_comment_status", &[json!(comment.comment_id.to_string()), json!(comment_status)]);
    wp_transition_comment_status(ctx, comment_status, &old.comment_approved, &comment);
    wp_update_comment_count(ctx, Some(comment.comment_post_id), false)?;
    Ok(Ok(true))
}

/// `wp_delete_comment( $comment_id, $force_delete )`.
pub fn wp_delete_comment(ctx: &Ctx, comment_id: u64, force_delete: bool) -> RfResult<bool> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    if !force_delete && empty_trash_days(ctx) != 0 {
        let st = wp_get_comment_status(ctx, comment_id)?;
        if !matches!(st, Some("trash") | Some("spam")) {
            return wp_trash_comment(ctx, comment_id);
        }
    }
    let cv = comment_to_value(&comment);
    let idv = json!(comment.comment_id.to_string());
    do_action(ctx, "delete_comment", &[idv.clone(), cv.clone()]);
    let db = ctx.db();
    let c = db.comments();
    let children: Vec<String> = db.get_col(&format!("SELECT comment_ID FROM {c} WHERE comment_parent = ?"), (comment.comment_id,))?;
    if !children.is_empty() {
        db.update(&c, &[("comment_parent", DbValue::from(comment.comment_parent))], &[("comment_parent", DbValue::from(comment.comment_id))])?;
        let ids: Vec<u64> = children.iter().map(|s| rf_core::php::intval(s).max(0) as u64).collect();
        clean_comment_cache(ctx, &ids);
    }
    let mids = db.get_col(&format!("SELECT meta_id FROM {} WHERE comment_id = ?", db.commentmeta()), (comment.comment_id,))?;
    for mid in mids {
        crate::meta::delete_metadata_by_mid(ctx, "comment", rf_core::php::intval(&mid).max(0) as u64)?;
    }
    if db.delete(&c, &[("comment_ID", DbValue::from(comment.comment_id))])? == 0 {
        return Ok(false);
    }
    do_action(ctx, "deleted_comment", &[idv.clone(), cv]);
    if comment.comment_post_id != 0 && comment.comment_approved == "1" {
        wp_update_comment_count(ctx, Some(comment.comment_post_id), false)?;
    }
    clean_comment_cache(ctx, &[comment.comment_id]);
    do_action(ctx, "wp_set_comment_status", &[idv, json!("delete")]);
    wp_transition_comment_status(ctx, "delete", &comment.comment_approved, &comment);
    Ok(true)
}

fn note_children(ctx: &Ctx, c: &Comment) -> RfResult<Vec<u64>> {
    Ok(comment_get_children(ctx, c, &json!({"fields": "ids", "status": "all", "type": "note"}))?.ids())
}

/// `wp_trash_comment( $comment_id )`.
pub fn wp_trash_comment(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    if empty_trash_days(ctx) == 0 {
        let comment = get_comment(ctx, comment_id)?;
        let mut success = wp_delete_comment(ctx, comment_id, true)?;
        if !success {
            return Ok(false);
        }
        if let Some(c) = comment.filter(|c| c.comment_type == "note" && c.comment_parent == 0) {
            for child in note_children(ctx, &c)? {
                if !wp_delete_comment(ctx, child, true)? {
                    success = false;
                }
            }
        }
        return Ok(success);
    }
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    let idv = json!(comment.comment_id.to_string());
    do_action(ctx, "trash_comment", &[idv.clone(), comment_to_value(&comment)]);
    if matches!(wp_set_comment_status(ctx, comment.comment_id, "trash", false)?, Ok(true)) {
        delete_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_status", &json!(""))?;
        delete_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_time", &json!(""))?;
        add_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_status", json!(comment.comment_approved), false)?;
        add_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_time", json!(ctx.time()), false)?;
        do_action(ctx, "trashed_comment", &[idv, comment_to_value(&comment)]);
        if comment.comment_type == "note" && comment.comment_parent == 0 {
            let mut success = true;
            for child in note_children(ctx, &comment)? {
                if !wp_trash_comment(ctx, child)? {
                    success = false;
                }
            }
            return Ok(success);
        }
        return Ok(true);
    }
    Ok(false)
}

fn restore_status(ctx: &Ctx, comment: &Comment, before: &str, after: &str) -> RfResult<bool> {
    let idv = json!(comment.comment_id.to_string());
    do_action(ctx, before, &[idv.clone(), comment_to_value(comment)]);
    let mut status = to_php_string(&get_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_status", true)?);
    if status.is_empty() || status == "0" {
        status = "0".into();
    }
    if matches!(wp_set_comment_status(ctx, comment.comment_id, &status, false)?, Ok(true)) {
        delete_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_time", &json!(""))?;
        delete_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_status", &json!(""))?;
        do_action(ctx, after, &[idv, comment_to_value(comment)]);
        return Ok(true);
    }
    Ok(false)
}

/// `wp_untrash_comment( $comment_id )`.
pub fn wp_untrash_comment(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    restore_status(ctx, &comment, "untrash_comment", "untrashed_comment")
}

/// `wp_spam_comment( $comment_id )`.
pub fn wp_spam_comment(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    let idv = json!(comment.comment_id.to_string());
    do_action(ctx, "spam_comment", &[idv.clone(), comment_to_value(&comment)]);
    if matches!(wp_set_comment_status(ctx, comment.comment_id, "spam", false)?, Ok(true)) {
        delete_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_status", &json!(""))?;
        delete_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_time", &json!(""))?;
        add_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_status", json!(comment.comment_approved), false)?;
        add_comment_meta(ctx, comment.comment_id, "_wp_trash_meta_time", json!(ctx.time()), false)?;
        do_action(ctx, "spammed_comment", &[idv, comment_to_value(&comment)]);
        return Ok(true);
    }
    Ok(false)
}

/// `wp_unspam_comment( $comment_id )`.
pub fn wp_unspam_comment(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    restore_status(ctx, &comment, "unspam_comment", "unspammed_comment")
}

// ---------------------------------------------------------------------------------------
// Insert / update
// ---------------------------------------------------------------------------------------

/// `wp_insert_comment( $commentdata )`: returns the new comment ID, or 0 (PHP `false`).
pub fn wp_insert_comment(ctx: &Ctx, data: &Value) -> RfResult<u64> {
    let s = |k: &str, d: &str| -> String {
        match data.get(k) {
            Some(v) if !v.is_null() => to_php_string(v),
            _ => d.to_string(),
        }
    };
    let comment_date = match data.get("comment_date") {
        Some(v) if !v.is_null() => to_php_string(v),
        _ => crate::posts::time::current_time_mysql(ctx, false),
    };
    let comment_date_gmt = match data.get("comment_date_gmt") {
        Some(v) if !v.is_null() => to_php_string(v),
        _ => crate::posts::time::get_gmt_from_date(ctx, &comment_date),
    };
    let comment_post_id = s("comment_post_ID", "0");
    let comment_approved = s("comment_approved", "1");
    let comment_type = if empty(data.get("comment_type").unwrap_or(&Value::Null)) { "comment".to_string() } else { s("comment_type", "") };
    let fields: Vec<(&str, String)> = vec![
        ("comment_post_ID", comment_post_id.clone()),
        ("comment_author_IP", s("comment_author_IP", "")),
        ("comment_author", s("comment_author", "")),
        ("comment_author_email", s("comment_author_email", "")),
        ("comment_author_url", s("comment_author_url", "")),
        ("comment_date", comment_date),
        ("comment_date_gmt", comment_date_gmt),
        ("comment_content", s("comment_content", "")),
        ("comment_karma", s("comment_karma", "0")),
        ("comment_approved", comment_approved.clone()),
        ("comment_agent", s("comment_agent", "")),
        ("comment_type", comment_type),
        ("comment_parent", s("comment_parent", "0")),
        ("user_id", s("user_id", "0")),
    ];
    let db = ctx.db();
    let row: Vec<(&str, DbValue)> = fields.iter().map(|(k, v)| (*k, DbValue::from(v.as_str()))).collect();
    let id = match db.insert(&db.comments(), &row) {
        Ok(id) if id > 0 => id,
        Ok(_) => return Ok(0),
        Err(e) => {
            tracing::debug!("wp_insert_comment: {e}");
            return Ok(0);
        }
    };
    let post_id = rf_core::php::intval(&comment_post_id).max(0) as u64;
    if rf_core::php::intval(&comment_approved) == 1 {
        wp_update_comment_count(ctx, Some(post_id), false)?;
        clear_lastcommentmodified(ctx);
    }
    clean_comment_cache(ctx, &[id]);
    let comment = get_comment(ctx, id)?;
    if let Some(Value::Object(meta)) = data.get("comment_meta")
        && let Some(c) = &comment {
            for (k, v) in meta {
                add_comment_meta(ctx, c.comment_id, k, v.clone(), true)?;
            }
        }
    do_action(ctx, "wp_insert_comment", &[json!(id), comment.as_ref().map(comment_to_value).unwrap_or(Value::Null)]);
    Ok(id)
}

/// `wp_filter_comment( $commentdata )`.
pub fn wp_filter_comment(ctx: &Ctx, data: &Value) -> Value {
    let mut d = data.as_object().cloned().unwrap_or_default();
    let g = |d: &Map<String, Value>, k: &str| d.get(k).cloned().unwrap_or(Value::Null);
    if d.get("user_ID").is_some_and(|v| !v.is_null()) {
        let v = apply_filters(ctx, "pre_user_id", g(&d, "user_ID"), &[]);
        d.insert("user_id".into(), v);
    } else if d.get("user_id").is_some_and(|v| !v.is_null()) {
        let v = apply_filters(ctx, "pre_user_id", g(&d, "user_id"), &[]);
        d.insert("user_id".into(), v);
    }
    let agent = match d.get("comment_agent") {
        Some(v) if !v.is_null() => v.clone(),
        _ => json!(""),
    };
    d.insert("comment_agent".into(), apply_filters(ctx, "pre_comment_user_agent", agent, &[]));
    for (key, tag) in [
        ("comment_author", "pre_comment_author_name"),
        ("comment_content", "pre_comment_content"),
        ("comment_author_IP", "pre_comment_user_ip"),
        ("comment_author_url", "pre_comment_author_url"),
        ("comment_author_email", "pre_comment_author_email"),
    ] {
        let v = apply_filters(ctx, tag, g(&d, key), &[]);
        d.insert(key.into(), v);
    }
    d.insert("filtered".into(), json!(true));
    Value::Object(d)
}

/// `wp_new_comment( $commentdata, $wp_error )`: returns the new comment ID; `Ok(Ok(0))` is
/// PHP `false`. See the module docs for the `wp_die()` paths.
pub fn wp_new_comment(ctx: &Ctx, commentdata: &Value, wp_error: bool) -> RfResult<Result<u64, WpError>> {
    let mut d = commentdata.as_object().cloned().unwrap_or_default();
    let set = |d: &mut Map<String, Value>, k: &str, v: Value| {
        d.insert(k.to_string(), v);
    };
    let present = |d: &Map<String, Value>, k: &str| d.get(k).is_some_and(|v| !v.is_null());
    if present(&d, "user_ID") {
        let id = value_intval(&d["user_ID"]);
        set(&mut d, "user_ID", json!(id));
        set(&mut d, "user_id", json!(id));
    } else if present(&d, "user_id") {
        let id = value_intval(&d["user_id"]);
        set(&mut d, "user_id", json!(id));
        set(&mut d, "user_ID", json!(id));
    }
    let prefiltered = d.get("user_id").map(value_intval).unwrap_or(0);
    if !present(&d, "comment_author_IP") {
        set(&mut d, "comment_author_IP", json!(ctx.req.remote_addr));
    }
    if !present(&d, "comment_agent") {
        set(&mut d, "comment_agent", json!(ctx.req.header("user-agent").unwrap_or("")));
    }
    let v = apply_filters(ctx, "preprocess_comment", Value::Object(d), &[]);
    let mut d = v.as_object().cloned().unwrap_or_default();
    let pid = d.get("comment_post_ID").map(value_intval).unwrap_or(0);
    set(&mut d, "comment_post_ID", json!(pid));
    if present(&d, "user_ID") && prefiltered != value_intval(&d["user_ID"]) {
        let id = value_intval(&d["user_ID"]);
        set(&mut d, "user_ID", json!(id));
        set(&mut d, "user_id", json!(id));
    } else if present(&d, "user_id") {
        let id = value_intval(&d["user_id"]);
        set(&mut d, "user_id", json!(id));
        set(&mut d, "user_ID", json!(id));
    }
    let mut parent = if present(&d, "comment_parent") { absint(&d["comment_parent"]) } else { 0 };
    let parent_status = if parent > 0 { wp_get_comment_status(ctx, parent)? } else { None };
    if !matches!(parent_status, Some("approved") | Some("unapproved")) {
        parent = 0;
    }
    set(&mut d, "comment_parent", json!(parent));
    static IP: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^0-9a-fA-F:., ]").unwrap());
    let ip = IP.replace_all(&d.get("comment_author_IP").map(to_php_string).unwrap_or_default(), "").into_owned();
    set(&mut d, "comment_author_IP", json!(ip));
    let agent = d.get("comment_agent").map(to_php_string).unwrap_or_default();
    let agent = if agent.len() > 254 {
        let mut end = 254;
        while !agent.is_char_boundary(end) {
            end -= 1;
        }
        agent[..end].to_string()
    } else {
        agent
    };
    set(&mut d, "comment_agent", json!(agent));
    if empty(d.get("comment_date").unwrap_or(&Value::Null)) {
        set(&mut d, "comment_date", json!(crate::posts::time::current_time_mysql(ctx, false)));
    }
    if empty(d.get("comment_date_gmt").unwrap_or(&Value::Null)) {
        set(&mut d, "comment_date_gmt", json!(crate::posts::time::current_time_mysql(ctx, true)));
    }
    if empty(d.get("comment_type").unwrap_or(&Value::Null)) {
        set(&mut d, "comment_type", json!("comment"));
    }
    let approved = match wp_allow_comment(ctx, &Value::Object(d.clone()), wp_error)? {
        Ok(a) => a,
        Err(e) => return Ok(Err(e)),
    };
    set(&mut d, "comment_approved", approved);
    let mut data = wp_filter_comment(ctx, &Value::Object(d));
    let a = to_php_string(&data["comment_approved"]);
    if !matches!(&data["comment_approved"], Value::String(_)) || (a != "trash" && a != "spam") {
        match wp_check_comment_data(ctx, &data)? {
            Ok(a) => data["comment_approved"] = a,
            Err(e) => return Ok(Err(e)),
        }
    }
    let mut id = wp_insert_comment(ctx, &data)?;
    if id == 0 {
        // strip_invalid_text_for_column(): drop characters MySQL rejected, then retry.
        for f in ["comment_author", "comment_author_email", "comment_author_url", "comment_content"] {
            if let Some(Value::String(s)) = data.get(f) {
                let cleaned: String = s.chars().filter(|c| (*c as u32) < 0x10000 || *c == '\u{FFFD}').collect();
                data[f] = json!(cleaned);
            }
        }
        data = wp_filter_comment(ctx, &data);
        match wp_allow_comment(ctx, &data, wp_error)? {
            Ok(a) => data["comment_approved"] = a,
            Err(e) => return Ok(Err(e)),
        }
        id = wp_insert_comment(ctx, &data)?;
        if id == 0 {
            return Ok(Ok(0));
        }
    }
    do_action(ctx, "comment_post", &[json!(id), data["comment_approved"].clone(), data.clone()]);
    Ok(Ok(id))
}

/// `wp_update_comment( $commentarr, $wp_error )`: number of rows updated (0 when nothing
/// changed); `Ok(Err(..))` for errors (with `$wp_error == false` callers treat it as
/// `false`).
pub fn wp_update_comment(ctx: &Ctx, commentarr: &Value, wp_error: bool) -> RfResult<Result<u64, WpError>> {
    let _ = wp_error;
    let cid = absint(commentarr.get("comment_ID").unwrap_or(&Value::Null));
    let Some(old) = get_comment(ctx, cid)? else {
        return Ok(Err(WpError::new("invalid_comment_id", "Invalid comment ID.")));
    };
    if let Some(p) = commentarr.get("comment_post_ID").filter(|v| truthy(v))
        && crate::posts::get_post(ctx, absint(p))?.is_none() {
            return Ok(Err(WpError::new("invalid_post_id", "Invalid post ID.")));
        }
    let filter_comment = if ctx.hooks.borrow().has_filter("pre_comment_content", Some("wp_filter_kses")).is_none() {
        !crate::capabilities::user_can(ctx, old.user_id, "unfiltered_html", &[])
    } else {
        false
    };
    let old_status = old.comment_approved.clone();
    let mut merged = comment_to_value(&old).as_object().cloned().unwrap_or_default();
    if let Some(m) = commentarr.as_object() {
        for (k, v) in m {
            merged.insert(k.clone(), v.clone());
        }
    }
    if filter_comment {
        // add_filter( 'pre_comment_content', 'wp_filter_kses' ) for this call (priority 10,
        // so it runs before `_wp_kses_sanitize_note_mention_classes` (11) and `wp_rel_ugc`
        // (15) like PHP). The kses implementation lives in the formatting crate and is
        // reached through the `rf_wp_filter_kses` bridge filter.
        rf_core::hooks::add_filter(ctx, "pre_comment_content", "wp_filter_kses", 10, |ctx, v, _| {
            apply_filters(ctx, "rf_wp_filter_kses", v, &[])
        });
    }
    let mut data = wp_filter_comment(ctx, &Value::Object(merged));
    if filter_comment {
        rf_core::hooks::remove_filter(ctx, "pre_comment_content", "wp_filter_kses", Some(10));
    }
    let commentarr_filtered = data.clone();
    data["comment_content"] = apply_filters(ctx, "comment_save_pre", data["comment_content"].clone(), &[]);
    data["comment_date_gmt"] = json!(crate::posts::time::get_gmt_from_date(ctx, &vs(&data["comment_date"])));
    match data.get("comment_approved") {
        None | Some(Value::Null) => data["comment_approved"] = json!(1),
        Some(Value::String(s)) if s == "hold" => data["comment_approved"] = json!(0),
        Some(Value::String(s)) if s == "approve" => data["comment_approved"] = json!(1),
        _ => {}
    }
    let comment_id = absint(&data["comment_ID"]);
    let comment_post_id = absint(&data["comment_post_ID"]);
    let data = apply_filters(
        ctx,
        "wp_update_comment_data",
        data,
        &[get_comment_array(ctx, cid)?.unwrap_or(Value::Null), commentarr_filtered.clone()],
    );
    if let Some(e) = crate::terms::wp_error_from_value(&data) {
        return Ok(Err(e));
    }
    let keys = [
        "comment_post_ID", "comment_author", "comment_author_email", "comment_author_url", "comment_author_IP",
        "comment_date", "comment_date_gmt", "comment_content", "comment_karma", "comment_approved", "comment_agent",
        "comment_type", "comment_parent", "user_id",
    ];
    let sliced: Vec<(&str, String)> =
        keys.iter().filter_map(|k| data.get(*k).filter(|v| !v.is_null()).map(|v| (*k, to_php_string(v)))).collect();
    let db = ctx.db();
    let row: Vec<(&str, DbValue)> = sliced.iter().map(|(k, v)| (*k, DbValue::from(v.as_str()))).collect();
    let result = match db.update(&db.comments(), &row, &[("comment_ID", DbValue::from(comment_id))]) {
        Ok(n) => n,
        Err(e) => {
            return Ok(Err(WpError::with_data(
                "db_update_error",
                "Could not update comment in the database.",
                json!(e.to_string()),
            )));
        }
    };
    if let Some(Value::Object(meta)) = commentarr_filtered.get("comment_meta") {
        for (k, v) in meta {
            update_comment_meta(ctx, comment_id, k, v.clone(), &json!(""))?;
        }
    }
    clean_comment_cache(ctx, &[comment_id]);
    wp_update_comment_count(ctx, Some(comment_post_id), false)?;
    let mut sliced_v = Map::new();
    for (k, v) in &sliced {
        sliced_v.insert(k.to_string(), json!(v));
    }
    do_action(ctx, "edit_comment", &[json!(comment_id), Value::Object(sliced_v)]);
    if let Some(comment) = get_comment(ctx, comment_id)? {
        wp_transition_comment_status(ctx, &comment.comment_approved, &old_status, &comment);
    }
    Ok(Ok(result))
}

// ---------------------------------------------------------------------------------------
// Comment counts on posts
// ---------------------------------------------------------------------------------------

/// Per-request state of `wp_defer_comment_counting()` / `wp_update_comment_count()`.
#[derive(Default)]
pub struct CommentCountState {
    pub defer: bool,
    pub deferred: Vec<u64>,
}

/// `wp_defer_comment_counting( $defer )`.
pub fn wp_defer_comment_counting(ctx: &Ctx, defer: Option<bool>) -> RfResult<bool> {
    let st = ctx.st::<CommentCountState>();
    if let Some(d) = defer {
        st.borrow_mut().defer = d;
        if !d {
            wp_update_comment_count(ctx, None, true)?;
        }
    }
    let d = st.borrow().defer;
    Ok(d)
}

/// `wp_update_comment_count( $post_id, $do_deferred )`. `None` is PHP `false`/`null`.
pub fn wp_update_comment_count(ctx: &Ctx, post_id: Option<u64>, do_deferred: bool) -> RfResult<Option<bool>> {
    let post_id = post_id.filter(|p| *p != 0);
    if post_id.is_none() && !do_deferred {
        return Ok(Some(false));
    }
    let st = ctx.st::<CommentCountState>();
    if do_deferred {
        let mut list = std::mem::take(&mut st.borrow_mut().deferred);
        let mut seen = Vec::new();
        list.retain(|p| {
            if seen.contains(p) {
                false
            } else {
                seen.push(*p);
                true
            }
        });
        for p in list {
            wp_update_comment_count_now(ctx, p)?;
        }
    }
    if st.borrow().defer {
        st.borrow_mut().deferred.push(post_id.unwrap_or(0));
        return Ok(Some(true));
    }
    if let Some(p) = post_id {
        return Ok(Some(wp_update_comment_count_now(ctx, p)?));
    }
    Ok(None)
}

/// `wp_update_comment_count_now( $post_id )`.
pub fn wp_update_comment_count_now(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    if post_id == 0 {
        return Ok(false);
    }
    {
        let mut c = ctx.cache.borrow_mut();
        c.delete("comments-0", "counts");
        c.delete(&format!("comments-{post_id}"), "counts");
    }
    let Some(post) = crate::posts::get_post(ctx, post_id)? else { return Ok(false) };
    let old = post.comment_count;
    let pre = apply_filters(ctx, "pre_wp_update_comment_count_now", Value::Null, &[json!(old), json!(post_id)]);
    let db = ctx.db();
    let new = if pre.is_null() {
        db.get_var(
            &format!(
                "SELECT COUNT(*) FROM {} WHERE comment_post_ID = ? AND comment_approved = '1' AND comment_type != 'note'",
                db.comments()
            ),
            (post_id,),
        )?
        .map(|s| rf_core::php::intval(&s))
        .unwrap_or(0)
    } else {
        value_intval(&pre)
    };
    db.update(&db.posts(), &[("comment_count", DbValue::from(new))], &[("ID", DbValue::from(post_id))])?;
    crate::posts::clean_post_cache_for(ctx, &post);
    do_action(ctx, "wp_update_comment_count", &[json!(post_id), json!(new), json!(old)]);
    let pv = post.to_value();
    do_action(ctx, &format!("edit_post_{}", post.post_type), &[json!(post_id), pv.clone()]);
    do_action(ctx, "edit_post", &[json!(post_id), pv]);
    Ok(true)
}

// ---------------------------------------------------------------------------------------
// Caches
// ---------------------------------------------------------------------------------------

/// `wp_cache_set_comments_last_changed()`.
pub fn wp_cache_set_comments_last_changed(ctx: &Ctx) {
    wp_cache_set_last_changed(ctx, "comment");
}

/// `clean_comment_cache( $ids )`.
pub fn clean_comment_cache(ctx: &Ctx, ids: &[u64]) {
    {
        let mut c = ctx.cache.borrow_mut();
        for id in ids {
            c.delete(&id.to_string(), "comment");
        }
    }
    for id in ids {
        do_action(ctx, "clean_comment_cache", &[json!(id)]);
    }
    wp_cache_set_comments_last_changed(ctx);
}

/// `update_comment_cache( $comments, $update_meta_cache )`.
pub fn update_comment_cache(ctx: &Ctx, comments: &[Comment], update_meta_cache: bool) -> RfResult<()> {
    {
        let mut c = ctx.cache.borrow_mut();
        for cm in comments {
            c.add(&cm.comment_id.to_string(), comment_to_value(cm), "comment");
        }
    }
    if update_meta_cache {
        let ids: Vec<u64> = comments.iter().map(|c| c.comment_id).collect();
        crate::meta::update_meta_cache(ctx, "comment", &ids)?;
    }
    Ok(())
}

/// `_prime_comment_caches( $comment_ids, $update_meta_cache )`.
pub fn _prime_comment_caches(ctx: &Ctx, ids: &[u64], update_meta_cache: bool) -> RfResult<()> {
    let missing: Vec<u64> = {
        let c = ctx.cache.borrow();
        let mut m: Vec<u64> = Vec::new();
        for id in ids {
            if *id != 0 && !c.contains(&id.to_string(), "comment") && !m.contains(id) {
                m.push(*id);
            }
        }
        m
    };
    if !missing.is_empty() {
        let db = ctx.db();
        let list: Vec<String> = missing.iter().map(u64::to_string).collect();
        let c = db.comments();
        let rows = db.get_results(&format!("SELECT {c}.* FROM {c} WHERE comment_ID IN ({})", list.join(",")), ())?;
        let fresh: Vec<Comment> = rows.iter().map(Comment::from_row).collect();
        update_comment_cache(ctx, &fresh, false)?;
    }
    if update_meta_cache {
        wp_lazyload_comment_meta(ctx, ids);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Open / closed
// ---------------------------------------------------------------------------------------

/// `_close_comments_for_old_posts( $posts, $query )` (`is_singular` from the query).
pub fn _close_comments_for_old_posts(ctx: &Ctx, posts: &mut [Post], is_singular: bool) {
    if posts.is_empty() || !is_singular || !truthy(&get_option(ctx, "close_comments_for_old_posts")) {
        return;
    }
    let types = apply_filters(ctx, "close_comments_for_post_types", json!(["post"]), &[]);
    let types: Vec<String> = types.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
    if !types.contains(&posts[0].post_type) {
        return;
    }
    let days = value_intval(&get_option(ctx, "close_comments_days_old"));
    if days == 0 {
        return;
    }
    let t = crate::posts::time::strtotime_gmt(&posts[0].post_date_gmt).unwrap_or(0);
    if ctx.time() - t > days * 86400 {
        posts[0].comment_status = "closed".into();
        posts[0].ping_status = "closed".into();
    }
}

/// `_close_comments_for_old_post( $open, $post_id )`.
pub fn _close_comments_for_old_post(ctx: &Ctx, open: bool, post_id: u64) -> RfResult<bool> {
    if !open || !truthy(&get_option(ctx, "close_comments_for_old_posts")) {
        return Ok(open);
    }
    let days = value_intval(&get_option(ctx, "close_comments_days_old"));
    if days == 0 {
        return Ok(open);
    }
    let Some(post) = crate::posts::get_post(ctx, post_id)? else { return Ok(open) };
    let types = apply_filters(ctx, "close_comments_for_post_types", json!(["post"]), &[]);
    let types: Vec<String> = types.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
    if !types.contains(&post.post_type) || post.post_date_gmt == "0000-00-00 00:00:00" {
        return Ok(open);
    }
    let t = crate::posts::time::strtotime_gmt(&post.post_date_gmt).unwrap_or(0);
    if ctx.time() - t > days * 86400 {
        return Ok(false);
    }
    Ok(open)
}

/// `comments_open( $post )`.
pub fn comments_open(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let post = crate::posts::get_post(ctx, post_id)?;
    let id = post.as_ref().map(|p| p.id).unwrap_or(0);
    let open = post.is_some_and(|p| p.comment_status == "open");
    Ok(apply_filters_bool(ctx, "comments_open", open, &[json!(id)]))
}

/// `pings_open( $post )`.
pub fn pings_open(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let post = crate::posts::get_post(ctx, post_id)?;
    let id = post.as_ref().map(|p| p.id).unwrap_or(0);
    let open = post.is_some_and(|p| p.ping_status == "open");
    Ok(apply_filters_bool(ctx, "pings_open", open, &[json!(id)]))
}

// ---------------------------------------------------------------------------------------
// Submission
// ---------------------------------------------------------------------------------------

/// `is_email( $email )`: the address, or `None` (PHP `false`).
pub fn is_email(ctx: &Ctx, email: &str) -> Option<String> {
    let fail = |reason: &str| -> Option<String> {
        let v = apply_filters(ctx, "is_email", json!(false), &[json!(email), json!(reason)]);
        if truthy(&v) { Some(to_php_string(&v)) } else { None }
    };
    if email.len() < 6 {
        return fail("email_too_short");
    }
    if !email.get(1..).is_some_and(|s| s.contains('@')) {
        return fail("email_no_at");
    }
    let (local, domain) = email.split_once('@').unwrap_or((email, ""));
    static LOCAL: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-zA-Z0-9!#$%&'*+/=?^_`{|}~\.-]+$").unwrap());
    if !LOCAL.is_match(local) {
        return fail("local_invalid_chars");
    }
    if domain.contains("..") {
        return fail("domain_period_sequence");
    }
    let trim_set = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B');
    if domain.trim_matches(|c| trim_set(c) || c == '.') != domain {
        return fail("domain_period_limits");
    }
    let subs: Vec<&str> = domain.split('.').collect();
    if subs.len() < 2 {
        return fail("domain_no_periods");
    }
    static SUB: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+$").unwrap());
    for sub in subs {
        if sub.trim_matches(|c| trim_set(c) || c == '-') != sub {
            return fail("sub_hyphen_limits");
        }
        if !SUB.is_match(sub) {
            return fail("sub_invalid_chars");
        }
    }
    let v = apply_filters(ctx, "is_email", json!(email), &[json!(email), Value::Null]);
    if truthy(&v) { Some(to_php_string(&v)) } else { None }
}

/// `wp_handle_comment_submission( $comment_data )` (the `$_POST` of wp-comments-post.php).
/// The `_wp_unfiltered_html_comment` nonce check is delegated to the
/// `rf_verify_unfiltered_html_comment_nonce` filter (false by default, as without a nonce).
pub fn wp_handle_comment_submission(ctx: &Ctx, comment_data: &Value) -> RfResult<Result<Comment, WpError>> {
    let str_field = |k: &str| match comment_data.get(k) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let comment_post_id = comment_data.get("comment_post_ID").map(value_intval).unwrap_or(0).max(0) as u64;
    let mut comment_author =
        str_field("author").map(|s| crate::users::util::strip_tags(&s).trim().to_string()).unwrap_or_default();
    let mut comment_author_email = str_field("email").map(|s| s.trim().to_string()).unwrap_or_default();
    let mut comment_author_url = str_field("url").map(|s| s.trim().to_string()).unwrap_or_default();
    let comment_content = str_field("comment").map(|s| s.trim().to_string()).unwrap_or_default();
    let mut comment_parent = 0;
    let mut user_id = 0u64;
    if let Some(p) = comment_data.get("comment_parent").filter(|v| !v.is_null()) {
        comment_parent = absint(p);
        let parent = get_comment(ctx, comment_parent)?;
        if comment_parent != 0 && parent.as_ref().is_none_or(|c| rf_core::php::intval(&c.comment_approved) == 0) {
            do_action(ctx, "comment_reply_to_unapproved_comment", &[json!(comment_post_id), json!(comment_parent)]);
            return Ok(Err(WpError::with_data(
                "comment_reply_to_unapproved_comment",
                "Sorry, replies to unapproved comments are not allowed.",
                json!(403),
            )));
        }
    }
    let post = crate::posts::get_post(ctx, comment_post_id)?;
    let Some(post) = post.filter(|p| !p.comment_status.is_empty()) else {
        do_action(ctx, "comment_id_not_found", &[json!(comment_post_id)]);
        return Ok(Err(WpError::new("comment_id_not_found", "")));
    };
    let status = crate::posts::get_post_status_of(ctx, &post)?;
    let can_read = || crate::capabilities::current_user_can(ctx, "read_post", &[json!(comment_post_id)]);
    if status == "private" && !can_read() {
        return Ok(Err(WpError::new("comment_id_not_found", "")));
    }
    let (st_public, st_private) =
        crate::post_types::get_post_status_object(ctx, &status).map(|s| (s.public, s.private)).unwrap_or((false, false));
    if !comments_open(ctx, comment_post_id)? {
        do_action(ctx, "comment_closed", &[json!(comment_post_id)]);
        return Ok(Err(WpError::with_data("comment_closed", "Sorry, comments are closed for this item.", json!(403))));
    } else if status == "trash" {
        do_action(ctx, "comment_on_trash", &[json!(comment_post_id)]);
        return Ok(Err(WpError::new("comment_on_trash", "")));
    } else if !st_public && !st_private {
        do_action(ctx, "comment_on_draft", &[json!(comment_post_id)]);
        if can_read() {
            return Ok(Err(WpError::with_data("comment_on_draft", "Sorry, comments are not allowed for this item.", json!(403))));
        }
        return Ok(Err(WpError::new("comment_on_draft", "")));
    } else if crate::posts::post_password_required(ctx, comment_post_id)? {
        do_action(ctx, "comment_on_password_protected", &[json!(comment_post_id)]);
        return Ok(Err(WpError::new("comment_on_password_protected", "")));
    } else {
        do_action(ctx, "pre_comment_on_post", &[json!(comment_post_id)]);
    }
    let user = crate::users::wp_get_current_user(ctx);
    if user.exists() {
        comment_author = if user.display_name.is_empty() { user.user_login.clone() } else { user.display_name.clone() };
        comment_author_email = user.user_email.clone();
        comment_author_url = user.user_url.clone();
        user_id = user.id;
        if crate::capabilities::current_user_can(ctx, "unfiltered_html", &[]) {
            let nonce = comment_data.get("_wp_unfiltered_html_comment").cloned().unwrap_or(Value::Null);
            let ok = !nonce.is_null()
                && apply_filters_bool(
                    ctx,
                    "rf_verify_unfiltered_html_comment_nonce",
                    false,
                    &[nonce, json!(format!("unfiltered-html-comment_{comment_post_id}"))],
                );
            if !ok {
                do_action(ctx, "rf_kses_force_comment_filters", &[]);
            }
        }
    } else if truthy(&get_option(ctx, "comment_registration")) {
        return Ok(Err(WpError::with_data("not_logged_in", "Sorry, you must be logged in to comment.", json!(403))));
    }
    if truthy(&get_option(ctx, "require_name_email")) && !user.exists() {
        if comment_author_email.is_empty() || comment_author.is_empty() {
            return Ok(Err(WpError::with_data("require_name_email", "<strong>Error:</strong> Please fill the required fields.", json!(200))));
        } else if is_email(ctx, &comment_author_email).is_none() {
            return Ok(Err(WpError::with_data(
                "require_valid_email",
                "<strong>Error:</strong> Please enter a valid email address.",
                json!(200),
            )));
        }
    }
    let commentdata = json!({
        "comment_post_ID": comment_post_id,
        "comment_author": comment_author,
        "comment_author_email": comment_author_email,
        "comment_author_url": comment_author_url,
        "comment_content": comment_content,
        "comment_type": "comment",
        "comment_parent": comment_parent,
        "user_id": user_id,
    });
    let allow_empty = apply_filters_bool(ctx, "allow_empty_comment", false, std::slice::from_ref(&commentdata));
    if comment_content.is_empty() && !allow_empty {
        return Ok(Err(WpError::with_data("require_valid_comment", "<strong>Error:</strong> Please type your comment text.", json!(200))));
    }
    if let Err(e) = wp_check_comment_data_max_lengths(ctx, &commentdata) {
        return Ok(Err(e));
    }
    let id = match wp_new_comment(ctx, &commentdata, true)? {
        Ok(id) => id,
        Err(e) => return Ok(Err(e)),
    };
    if id == 0 {
        return Ok(Err(WpError::with_data(
            "comment_save_error",
            "<strong>Error:</strong> The comment could not be saved. Please try again later.",
            json!(500),
        )));
    }
    match get_comment(ctx, id)? {
        Some(c) => Ok(Ok(c)),
        None => Ok(Err(WpError::with_data(
            "comment_save_error",
            "<strong>Error:</strong> The comment could not be saved. Please try again later.",
            json!(500),
        ))),
    }
}

// ---------------------------------------------------------------------------------------
// Boot
// ---------------------------------------------------------------------------------------

/// `wp_create_initial_comment_meta()`: registers `_wp_note_status`.
pub fn wp_create_initial_comment_meta(b: &mut rf_core::AppBuilder) {
    let auth: crate::meta::MetaCallback = std::sync::Arc::new(|ctx: &Ctx, _allowed: Value, args: &[Value]| {
        let object_id = args.get(1).cloned().unwrap_or(Value::Null);
        json!(crate::capabilities::current_user_can(ctx, "edit_comment", &[object_id]))
    });
    crate::meta::register_meta(
        b,
        "comment",
        "_wp_note_status",
        crate::meta::RegisterMetaArgs {
            r#type: "string".into(),
            description: "Note resolution status".into(),
            single: true,
            show_in_rest: json!({"schema": {"type": "string", "enum": ["resolved", "reopen"]}}),
            auth_callback: Some(auth),
            ..Default::default()
        },
    );
}

/// Registers the default comment hooks of wp-includes/default-filters.php.
pub fn register(b: &mut rf_core::AppBuilder) {
    let h = &mut b.hooks;
    for tag in ["added_comment_meta", "updated_comment_meta", "deleted_comment_meta"] {
        h.add_action(tag, "wp_cache_set_comments_last_changed", 10, |ctx, _| wp_cache_set_comments_last_changed(ctx));
    }
    h.add_action("check_comment_flood", "check_comment_flood_db", 10, |ctx, _| check_comment_flood_db(ctx));
    h.add_filter("comment_flood_filter", "wp_throttle_comment_flood", 10, |_ctx, v, args| {
        let t = |i: usize| args.get(i).map(value_intval).unwrap_or(0);
        json!(wp_throttle_comment_flood(truthy(&v), t(0), t(1)))
    });
    for tag in ["comments_open", "pings_open"] {
        h.add_filter(tag, "_close_comments_for_old_post", 10, |ctx, v, args| {
            let pid = args.first().map(absint).unwrap_or(0);
            match _close_comments_for_old_post(ctx, truthy(&v), pid) {
                Ok(b) if !b && truthy(&v) => json!(false),
                _ => v,
            }
        });
    }
    h.add_action("transition_comment_status", "_clear_modified_cache_on_transition_comment_status", 10, |ctx, args| {
        let g = |i: usize| args.get(i).map(to_php_string).unwrap_or_default();
        _clear_modified_cache_on_transition_comment_status(ctx, &g(0), &g(1));
    });
    h.add_action("sanitize_comment_cookies", "sanitize_comment_cookies", 10, |ctx, _| sanitize_comment_cookies(ctx));
    wp_create_initial_comment_meta(b);
}
