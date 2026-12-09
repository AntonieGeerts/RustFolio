//! Posts API — port of the core of wp-includes/post.php and `WP_Post`
//! (`get_post`, `WP_Post::get_instance`, `get_post_field`, `sanitize_post`,
//! `sanitize_post_field`, `get_post_status`, sticky posts, post cache helpers ...).
//! OWNER: content agent.
//!
//! Submodules:
//! * [`query`] — `get_posts` (a direct-SQL subset of `WP_Query`), `get_children`,
//!   `get_pages`, `get_page_by_path`, `get_page_children`, `get_post_ancestors` ...
//! * [`insert`] — `wp_insert_post`, `wp_update_post`, `wp_unique_post_slug`,
//!   `wp_publish_post`, `wp_transition_post_status` ...
//! * [`delete`] — `wp_delete_post`, `wp_trash_post`, `wp_untrash_post` ...
//! * [`formats`] — post formats; [`counts`] — `wp_count_posts`, mime types,
//!   `get_lastpostdate`; [`password`] — `post_password_required`.
//! * [`formatting`], [`time`], [`cron`] — local helpers (sanitizers, dates, cron events);
//!   [`terms_bridge`] — term relationships (overridable by the taxonomy module).

pub mod counts;
pub mod cron;
pub mod delete;
pub mod extras;
pub mod formats;
pub mod formatting;
pub mod insert;
pub mod password;
pub mod query;
pub mod site_editor;
pub mod terms_bridge;
pub mod time;

mod accents;

pub use counts::*;
pub use delete::*;
pub use extras::*;
pub use formats::*;
pub use insert::*;
pub use password::*;
pub use query::*;

use crate::meta::{get_post_meta, metadata_exists};
use crate::post_types::{
    get_post_type_object, is_post_status_viewable, is_post_type_viewable, post_type_exists, post_type_supports,
};
use crate::types::{Post, TaxonomyRegistry};
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, RfResult, Value, json};

const POSTS_GROUP: &str = "posts";

/// Field names of `WP_Post`, in property order.
pub const POST_FIELDS: &[&str] = &[
    "ID",
    "post_author",
    "post_date",
    "post_date_gmt",
    "post_content",
    "post_title",
    "post_excerpt",
    "post_status",
    "comment_status",
    "ping_status",
    "post_password",
    "post_name",
    "to_ping",
    "pinged",
    "post_modified",
    "post_modified_gmt",
    "post_content_filtered",
    "post_parent",
    "guid",
    "menu_order",
    "post_type",
    "post_mime_type",
    "comment_count",
    "filter",
];

/// `WP_Post::get_instance( $post_id )` — from the per-request cache or the database.
pub fn get_post_instance(ctx: &Ctx, id: u64) -> RfResult<Option<Post>> {
    if id == 0 {
        return Ok(None);
    }
    let key = id.to_string();
    if let Some(v) = ctx.cache.borrow_mut().get(&key, POSTS_GROUP)
        && let Ok(mut p) = serde_json::from_value::<Post>(v) {
            p.filter = "raw".into();
            return Ok(Some(p));
        }
    let sql = format!("SELECT * FROM {} WHERE ID = ? LIMIT 1", ctx.db().posts());
    let Some(row) = ctx.db().get_row(&sql, (id,))? else { return Ok(None) };
    let p = Post::from_row(&row);
    cache_add_post(ctx, &p);
    Ok(Some(p))
}

fn cache_add_post(ctx: &Ctx, p: &Post) {
    if let Ok(v) = serde_json::to_value(p) {
        ctx.cache.borrow_mut().add(&p.id.to_string(), v, POSTS_GROUP);
    }
}

/// `get_post( $id )` — cached per request. `None` if it doesn't exist.
///
/// Note: `get_post(ctx, 0)` returns `None` (`WP_Post::get_instance( 0 )` semantics), it does
/// **not** fall back to the global `$post` like PHP's `get_post()` / `get_post( 0 )`; use
/// [`get_post_or_global`] for that.
pub fn get_post(ctx: &Ctx, id: u64) -> RfResult<Option<Post>> {
    get_post_instance(ctx, id)
}

/// The global `$post` through [`ContentBridges::global_post`] (installed by rf-query).
pub fn global_post(ctx: &Ctx) -> Option<Post> {
    let f = ctx.reg::<ContentBridges>().and_then(|b| b.global_post.clone())?;
    f(ctx)
}

/// PHP `get_post( $post )` exactly: an empty `$post` (`0`) means the global `$post` (when
/// rf-query's loop state is installed in [`ContentBridges::global_post`]).
pub fn get_post_or_global(ctx: &Ctx, id: u64) -> RfResult<Option<Post>> {
    if id == 0 {
        return Ok(global_post(ctx));
    }
    get_post_instance(ctx, id)
}

/// `get_post( $id, OBJECT, $filter )` — the post sanitized for `filter`
/// (`raw`, `edit`, `db`, `display`, `attribute`, `js`).
pub fn get_post_filtered(ctx: &Ctx, id: u64, filter: &str) -> RfResult<Option<Post>> {
    let Some(p) = get_post_instance(ctx, id)? else { return Ok(None) };
    if filter == "raw" {
        return Ok(Some(p));
    }
    Ok(Some(sanitize_post(ctx, &p, filter)))
}

/// `get_post( $post_object )` for an already loaded post (`WP_Post::filter()` semantics).
pub fn post_filter(ctx: &Ctx, post: &Post, filter: &str) -> RfResult<Option<Post>> {
    if post.filter == filter {
        return Ok(Some(post.clone()));
    }
    if filter == "raw" {
        return get_post_instance(ctx, post.id);
    }
    Ok(Some(sanitize_post(ctx, post, filter)))
}

/// `get_post( $id, ARRAY_A )`.
pub fn get_post_array(ctx: &Ctx, id: u64) -> RfResult<Option<Value>> {
    Ok(get_post(ctx, id)?.map(|p| p.to_value()))
}

/// `update_post_cache( $posts )`.
pub fn update_post_cache(ctx: &Ctx, posts: &[Post]) {
    for p in posts {
        let mut p = p.clone();
        p.filter = "raw".into();
        cache_add_post(ctx, &p);
    }
}

/// `_prime_post_caches( $ids, $update_term_cache, $update_meta_cache )` (posts + optional meta).
pub fn _prime_post_caches(ctx: &Ctx, ids: &[u64], update_meta_cache: bool) -> RfResult<()> {
    let missing: Vec<u64> = {
        let c = ctx.cache.borrow();
        ids.iter().copied().filter(|id| !c.contains(&id.to_string(), POSTS_GROUP)).collect()
    };
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(u64::to_string).collect();
        let sql = format!("SELECT {}.* FROM {} WHERE ID IN ({})", ctx.db().posts(), ctx.db().posts(), list.join(","));
        let rows = ctx.db().get_results(&sql, ())?;
        let posts: Vec<Post> = rows.iter().map(Post::from_row).collect();
        update_post_cache(ctx, &posts);
    }
    if update_meta_cache {
        crate::meta::update_meta_cache(ctx, "post", ids)?;
    }
    Ok(())
}

/// `wp_cache_set_last_changed( $group )` — returns the new `microtime()` string.
pub fn wp_cache_set_last_changed(ctx: &Ctx, group: &str) -> String {
    let previous = ctx.cache.borrow_mut().get("last_changed", group).unwrap_or(Value::Bool(false));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let time = format!("0.{:08} {}", now.subsec_nanos() / 10, now.as_secs());
    ctx.cache.borrow_mut().set("last_changed", json!(time), group);
    do_action(ctx, "wp_cache_set_last_changed", &[json!(group), json!(time), previous]);
    time
}

/// `wp_cache_get_last_changed( $group )`.
pub fn wp_cache_get_last_changed(ctx: &Ctx, group: &str) -> String {
    let v = ctx.cache.borrow_mut().get("last_changed", group);
    match v {
        Some(v) if truthy(&v) => to_php_string(&v),
        _ => wp_cache_set_last_changed(ctx, group),
    }
}

/// `wp_cache_set_posts_last_changed()`.
pub fn wp_cache_set_posts_last_changed(ctx: &Ctx) {
    wp_cache_set_last_changed(ctx, "posts");
}

/// `clean_object_term_cache( $object_ids, $object_type )` for one post (term relationship caches).
pub fn clean_object_term_cache(ctx: &Ctx, object_id: u64, object_type: &str) {
    if let Some(reg) = ctx.reg::<TaxonomyRegistry>() {
        let mut c = ctx.cache.borrow_mut();
        for (name, tax) in &reg.taxonomies {
            if tax.object_type.iter().any(|t| t == object_type) {
                c.delete(&object_id.to_string(), &format!("{name}_relationships"));
            }
        }
    }
    wp_cache_set_last_changed(ctx, "terms");
    do_action(ctx, "clean_object_term_cache", &[json!([object_id]), json!(object_type)]);
}

/// `clean_post_cache( $post )`.
pub fn clean_post_cache(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(()) };
    clean_post_cache_for(ctx, &post);
    Ok(())
}

/// `clean_post_cache( $post )` for an already loaded post object.
pub fn clean_post_cache_for(ctx: &Ctx, post: &Post) {
    {
        let mut c = ctx.cache.borrow_mut();
        c.delete(&post.id.to_string(), POSTS_GROUP);
        c.delete(&format!("post_parent:{}", post.id), POSTS_GROUP);
        c.delete(&post.id.to_string(), "post_meta");
    }
    clean_object_term_cache(ctx, post.id, &post.post_type);
    ctx.cache.borrow_mut().delete("wp_get_archives", "general");
    do_action(ctx, "clean_post_cache", &[json!(post.id), post.to_value()]);
    if post.post_type == "page" {
        ctx.cache.borrow_mut().delete("all_page_ids", POSTS_GROUP);
        do_action(ctx, "clean_page_cache", &[json!(post.id)]);
    }
    wp_cache_set_posts_last_changed(ctx);
}

/// `clean_attachment_cache( $id, $clean_terms )`.
pub fn clean_attachment_cache(ctx: &Ctx, id: u64, clean_terms: bool) {
    {
        let mut c = ctx.cache.borrow_mut();
        c.delete(&id.to_string(), POSTS_GROUP);
        c.delete(&id.to_string(), "post_meta");
    }
    if clean_terms {
        clean_object_term_cache(ctx, id, "attachment");
    }
    do_action(ctx, "clean_attachment_cache", &[json!(id)]);
}

// ---------------------------------------------------------------------------------------
// Sanitization
// ---------------------------------------------------------------------------------------

/// Browser flags from `wp-includes/vars.php` ("Simple browser detection").
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct BrowserFlags {
    pub is_lynx: bool,
    pub is_gecko: bool,
    pub is_win_ie: bool,
    pub is_mac_ie: bool,
    pub is_opera: bool,
    pub is_ns4: bool,
    pub is_safari: bool,
    pub is_chrome: bool,
    pub is_iphone: bool,
    pub is_edge: bool,
}

impl BrowserFlags {
    /// `$is_IE`.
    pub fn is_ie(&self) -> bool {
        self.is_mac_ie || self.is_win_ie
    }
}

/// The `vars.php` browser globals computed from a User-Agent (`None` = header not sent).
/// `chromeframe` agents take the `use_google_chrome_frame` filter's default (`is_admin()`,
/// false here).
pub fn browser_flags(ctx: &Ctx, ua: Option<&str>) -> BrowserFlags {
    let mut f = BrowserFlags::default();
    let Some(ua) = ua else { return f };
    let lower = ua.to_lowercase();
    if ua.contains("Lynx") {
        f.is_lynx = true;
    } else if ua.contains("Edg") {
        f.is_edge = true;
    } else if ua.contains("Opera") || ua.contains("OPR/") {
        f.is_opera = true;
    } else if lower.contains("chrome") {
        if lower.contains("chromeframe") {
            f.is_chrome = apply_filters_bool(ctx, "use_google_chrome_frame", false, &[]);
            f.is_win_ie = !f.is_chrome;
        } else {
            f.is_chrome = true;
        }
    } else if lower.contains("safari") {
        f.is_safari = true;
    } else if (ua.contains("MSIE") || ua.contains("Trident")) && ua.contains("Win") {
        f.is_win_ie = true;
    } else if ua.contains("MSIE") && ua.contains("Mac") {
        f.is_mac_ie = true;
    } else if ua.contains("Gecko") {
        f.is_gecko = true;
    } else if ua.contains("Nav") && ua.contains("Mozilla/4.") {
        f.is_ns4 = true;
    }
    if f.is_safari && lower.contains("mobile") {
        f.is_iphone = true;
    }
    f
}

/// `wp_is_mobile()`.
pub fn wp_is_mobile(ctx: &Ctx) -> bool {
    let is_mobile = if let Some(ch) = ctx.req.header("sec-ch-ua-mobile") {
        ch == "?1"
    } else {
        let ua = ctx.req.user_agent();
        !ua.is_empty()
            && ["Mobile", "Android", "Silk/", "Kindle", "BlackBerry", "Opera Mini", "Opera Mobi"].iter().any(|m| ua.contains(m))
    };
    apply_filters_bool(ctx, "wp_is_mobile", is_mobile, &[])
}

/// `user_can_richedit()` — the `rich_editing` user option (or logged out) plus a browser
/// that supports the visual editor, then the `user_can_richedit` filter. Without a
/// User-Agent (CLI) the visual editor is unavailable, like PHP.
pub fn user_can_richedit(ctx: &Ctx) -> bool {
    let uid = ctx.current_user_id();
    let opted_in = uid == 0 || {
        let v = crate::meta::get_metadata(ctx, "user", uid, "rich_editing", true).unwrap_or(Value::Null);
        to_php_string(&v) == "true"
    };
    let mut rich = false;
    if opted_in {
        let ua = ctx.req.header("user-agent");
        let f = browser_flags(ctx, ua);
        if f.is_safari {
            static WEBKIT: once_cell::sync::Lazy<regex::Regex> =
                once_cell::sync::Lazy::new(|| regex::Regex::new(r"AppleWebKit/(\d+)").unwrap());
            rich = !wp_is_mobile(ctx)
                || WEBKIT.captures(ua.unwrap_or("")).is_some_and(|c| rf_core::php::intval(&c[1]) >= 534);
        } else if f.is_ie() {
            rich = ua.unwrap_or("").contains("Trident/7.0;");
        } else if f.is_gecko || f.is_chrome || f.is_edge || (f.is_opera && !wp_is_mobile(ctx)) {
            rich = true;
        }
    }
    apply_filters_bool(ctx, "user_can_richedit", rich, &[])
}

/// `sanitize_post_field( $field, $value, $post_id, $context )`.
pub fn sanitize_post_field(ctx: &Ctx, field: &str, value: Value, post_id: u64, context: &str) -> Value {
    let int_fields = ["ID", "post_parent", "menu_order"];
    let is_int = int_fields.contains(&field);
    let mut value = if is_int { json!(rf_core::php::value_intval(&value)) } else { value };
    if field == "ancestors" {
        return match value {
            Value::Array(a) => Value::Array(a.iter().map(|v| json!(rf_core::php::absint(v))).collect()),
            Value::Null => json!([]),
            other => json!([rf_core::php::absint(&other)]),
        };
    }
    if context == "raw" {
        return value;
    }
    let prefixed = field.contains("post_");
    let no_prefix = field.replace("post_", "");
    match context {
        "edit" => {
            if prefixed {
                value = apply_filters(ctx, &format!("edit_{field}"), value, &[json!(post_id)]);
                value = apply_filters(ctx, &format!("{no_prefix}_edit_pre"), value, &[json!(post_id)]);
            } else {
                value = apply_filters(ctx, &format!("edit_post_{field}"), value, &[json!(post_id)]);
            }
            if ["post_content", "post_excerpt", "post_title", "post_password"].contains(&field) {
                let s = to_php_string(&value);
                let s = apply_filters_str(ctx, "format_to_edit", s, &[]);
                let rich = field == "post_content" && user_can_richedit(ctx);
                value = if rich { json!(s) } else { json!(formatting::esc_textarea(ctx, &s)) };
            } else if !value.is_array() && !value.is_object() {
                value = json!(formatting::esc_attr(ctx, &to_php_string(&value)));
            }
        }
        "db" => {
            if prefixed {
                value = apply_filters(ctx, &format!("pre_{field}"), value, &[]);
                value = apply_filters(ctx, &format!("{no_prefix}_save_pre"), value, &[]);
            } else {
                value = apply_filters(ctx, &format!("pre_post_{field}"), value, &[]);
                value = apply_filters(ctx, &format!("{field}_pre"), value, &[]);
            }
        }
        _ => {
            if prefixed {
                value = apply_filters(ctx, field, value, &[json!(post_id), json!(context)]);
            } else {
                value = apply_filters(ctx, &format!("post_{field}"), value, &[json!(post_id), json!(context)]);
            }
            if context == "attribute" {
                if !value.is_array() && !value.is_object() {
                    value = json!(formatting::esc_attr(ctx, &to_php_string(&value)));
                }
            } else if context == "js" && !value.is_array() && !value.is_object() {
                value = json!(formatting::esc_js(ctx, &to_php_string(&value)));
            }
        }
    }
    if is_int {
        value = json!(rf_core::php::value_intval(&value));
    }
    value
}

/// `sanitize_post( $post, $context )` for a [`Post`].
pub fn sanitize_post(ctx: &Ctx, post: &Post, context: &str) -> Post {
    if post.filter == context {
        return post.clone();
    }
    let id = post.id;
    let s = |f: &str, v: &str| to_php_string(&sanitize_post_field(ctx, f, json!(v), id, context));
    let n = |f: &str, v: i64| rf_core::php::value_intval(&sanitize_post_field(ctx, f, json!(v), id, context));
    Post {
        id: n("ID", id as i64).max(0) as u64,
        post_author: rf_core::php::intval(&s("post_author", &post.post_author.to_string())).max(0) as u64,
        post_date: s("post_date", &post.post_date),
        post_date_gmt: s("post_date_gmt", &post.post_date_gmt),
        post_content: s("post_content", &post.post_content),
        post_title: s("post_title", &post.post_title),
        post_excerpt: s("post_excerpt", &post.post_excerpt),
        post_status: s("post_status", &post.post_status),
        comment_status: s("comment_status", &post.comment_status),
        ping_status: s("ping_status", &post.ping_status),
        post_password: s("post_password", &post.post_password),
        post_name: s("post_name", &post.post_name),
        to_ping: s("to_ping", &post.to_ping),
        pinged: s("pinged", &post.pinged),
        post_modified: s("post_modified", &post.post_modified),
        post_modified_gmt: s("post_modified_gmt", &post.post_modified_gmt),
        post_content_filtered: s("post_content_filtered", &post.post_content_filtered),
        post_parent: n("post_parent", post.post_parent as i64).max(0) as u64,
        guid: s("guid", &post.guid),
        menu_order: n("menu_order", post.menu_order),
        post_type: s("post_type", &post.post_type),
        post_mime_type: s("post_mime_type", &post.post_mime_type),
        comment_count: rf_core::php::intval(&s("comment_count", &post.comment_count.to_string())),
        filter: {
            let _ = sanitize_post_field(ctx, "filter", json!(post.filter), id, context);
            context.to_string()
        },
    }
}

/// `sanitize_post( $postarr, $context )` for an array (`Value` object): every field is
/// passed through `sanitize_post_field()`; `ID` defaults to 0; `filter` is set.
pub fn sanitize_post_array(ctx: &Ctx, post: &Value, context: &str) -> Value {
    let mut m = post.as_object().cloned().unwrap_or_default();
    if m.get("filter").and_then(|f| f.as_str()) == Some(context) {
        return Value::Object(m);
    }
    if !m.contains_key("ID") {
        m.insert("ID".into(), json!(0));
    }
    let id = rf_core::php::value_intval(&m["ID"]).max(0) as u64;
    let keys: Vec<String> = m.keys().cloned().collect();
    for k in keys {
        let v = m.get(&k).cloned().unwrap_or(Value::Null);
        let nv = sanitize_post_field(ctx, &k, v, id, context);
        m.insert(k, nv);
    }
    m.insert("filter".into(), json!(context));
    Value::Object(m)
}

/// `get_post_field( $field, $post, $context )`. Returns `""` when the post or field
/// doesn't exist. Unknown fields are looked up as post meta (`WP_Post::__get`).
pub fn get_post_field(ctx: &Ctx, field: &str, post_id: u64, context: &str) -> RfResult<Value> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(json!("")) };
    let obj = post.to_value();
    let raw = match obj.get(field) {
        Some(v) => v.clone(),
        None => match field {
            "ancestors" => json!(get_post_ancestors(ctx, post.id)?),
            "page_template" => get_post_meta(ctx, post.id, "_wp_page_template", true)?,
            "post_category" => json!(post_term_ids(ctx, &post, "category")?),
            "tags_input" => json!(post_term_names(ctx, &post, "post_tag")?),
            _ => {
                if !metadata_exists(ctx, "post", post.id, field)? {
                    return Ok(json!(""));
                }
                get_post_meta(ctx, post.id, field, true)?
            }
        },
    };
    Ok(sanitize_post_field(ctx, field, raw, post.id, context))
}

/// `get_post_field()` as a string.
pub fn get_post_field_str(ctx: &Ctx, field: &str, post_id: u64, context: &str) -> RfResult<String> {
    Ok(to_php_string(&get_post_field(ctx, field, post_id, context)?))
}

/// Term ids of a post in a taxonomy (`$post->post_category`), via the term tables
/// (`get_the_terms()` ordering: name ASC).
pub fn post_term_ids(ctx: &Ctx, post: &Post, taxonomy: &str) -> RfResult<Vec<u64>> {
    if !is_object_in_taxonomy(ctx, &post.post_type, taxonomy) {
        return Ok(Vec::new());
    }
    let db = ctx.db();
    let sql = format!(
        "SELECT t.term_id FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id INNER JOIN {} AS tr ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy = ? AND tr.object_id = ? ORDER BY t.name ASC",
        db.terms(),
        db.term_taxonomy(),
        db.term_relationships()
    );
    Ok(db.get_col(&sql, (taxonomy, post.id))?.iter().map(|s| rf_core::php::intval(s) as u64).collect())
}

/// Term names of a post in a taxonomy (`$post->tags_input`).
pub fn post_term_names(ctx: &Ctx, post: &Post, taxonomy: &str) -> RfResult<Vec<String>> {
    if !is_object_in_taxonomy(ctx, &post.post_type, taxonomy) {
        return Ok(Vec::new());
    }
    let db = ctx.db();
    let sql = format!(
        "SELECT t.name FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id INNER JOIN {} AS tr ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy = ? AND tr.object_id = ? ORDER BY t.name ASC",
        db.terms(),
        db.term_taxonomy(),
        db.term_relationships()
    );
    db.get_col(&sql, (taxonomy, post.id))
}

/// `is_object_in_taxonomy( $object_type, $taxonomy )` from the taxonomy registry.
pub fn is_object_in_taxonomy(ctx: &Ctx, object_type: &str, taxonomy: &str) -> bool {
    ctx.reg::<TaxonomyRegistry>()
        .and_then(|r| r.taxonomies.get(taxonomy))
        .is_some_and(|t| t.object_type.iter().any(|o| o == object_type))
}

/// `get_object_taxonomies( $object_type )` (names) from the taxonomy registry.
pub fn get_object_taxonomies(ctx: &Ctx, object_type: &str) -> Vec<String> {
    ctx.reg::<TaxonomyRegistry>()
        .map(|r| {
            r.taxonomies
                .iter()
                .filter(|(_, t)| t.object_type.iter().any(|o| o == object_type))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// Simple accessors
// ---------------------------------------------------------------------------------------

/// `get_post_type( $post )`.
pub fn get_post_type(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    Ok(get_post(ctx, post_id)?.map(|p| p.post_type))
}

/// `get_post_mime_type( $post )`.
pub fn get_post_mime_type(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    Ok(get_post(ctx, post_id)?.map(|p| p.post_mime_type))
}

/// `get_post_status( $post )` by id (`None` = PHP false).
pub fn get_post_status(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    match get_post(ctx, post_id)? {
        Some(p) => Ok(Some(get_post_status_of(ctx, &p)?)),
        None => Ok(None),
    }
}

/// `get_post_status( $post )` for a loaded post.
pub fn get_post_status_of(ctx: &Ctx, post: &Post) -> RfResult<String> {
    let mut status = post.post_status.clone();
    if post.post_type == "attachment" && status == "inherit" {
        let parent = if post.post_parent == 0 || post.post_parent == post.id {
            None
        } else {
            get_post(ctx, post.post_parent)?
        };
        match parent {
            None => status = "publish".into(),
            Some(parent) => {
                let ps = get_post_status_of(ctx, &parent)?;
                if ps == "trash" {
                    let s = to_php_string(&get_post_meta(ctx, parent.id, "_wp_trash_meta_status", true)?);
                    status = if s.is_empty() { "publish".into() } else { s };
                } else {
                    status = ps;
                }
            }
        }
    } else if post.post_type == "attachment" && !["private", "trash", "auto-draft"].contains(&status.as_str()) {
        status = "publish".into();
    }
    if !has_filter(ctx, "get_post_status") {
        return Ok(status);
    }
    Ok(to_php_string(&apply_filters(ctx, "get_post_status", json!(status), &[post.to_value()])))
}

/// `wp_get_post_parent_id( $post )`.
pub fn wp_get_post_parent_id(ctx: &Ctx, post_id: u64) -> RfResult<Option<u64>> {
    Ok(get_post(ctx, post_id)?.map(|p| p.post_parent))
}

/// `set_post_type( $post_id, $post_type )`.
pub fn set_post_type(ctx: &Ctx, post_id: u64, post_type: &str) -> RfResult<u64> {
    let pt = to_php_string(&sanitize_post_field(ctx, "post_type", json!(post_type), post_id, "db"));
    let n = ctx.db().update(&ctx.db().posts(), &[("post_type", DbValue::from(pt))], &[("ID", DbValue::from(post_id))])?;
    clean_post_cache(ctx, post_id)?;
    Ok(n)
}

/// `get_extended( $post )` → (main, extended, more_text).
pub fn get_extended(post: &str) -> (String, String, String) {
    static MORE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"<!--more(.*?)?-->").unwrap());
    let (main, extended, more) = match MORE.captures(post) {
        Some(c) => {
            let whole = c.get(0).unwrap();
            let more = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
            (post[..whole.start()].to_string(), post[whole.end()..].to_string(), more)
        }
        None => (post.to_string(), String::new(), String::new()),
    };
    (get_extended_trim(&main), get_extended_trim(&extended), get_extended_trim(&more))
}

/// `preg_replace( '/^[\s]*(.*)[\s]*$/', '\\1', $s )`: without the `s`/`m` modifiers the
/// pattern only matches when everything after the first non-blank line is whitespace; the
/// result is then that line (leading whitespace stripped, trailing spaces of the line kept).
/// Otherwise the string is returned unchanged.
fn get_extended_trim(s: &str) -> String {
    let is_ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c');
    let rest = s.trim_start_matches(is_ws);
    let line_end = rest.find('\n').unwrap_or(rest.len());
    if rest[line_end..].chars().all(is_ws) {
        rest[..line_end].to_string()
    } else {
        s.to_string()
    }
}

/// `is_post_publicly_viewable( $post )`.
pub fn is_post_publicly_viewable(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    let status = get_post_status_of(ctx, &post)?;
    Ok(is_post_type_viewable(ctx, &post.post_type) && is_post_status_viewable(ctx, &status))
}

/// `is_post_embeddable( $post )`.
pub fn is_post_embeddable(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    let Some(pt) = get_post_type_object(ctx, &post.post_type) else { return Ok(false) };
    Ok(apply_filters_bool(ctx, "is_post_embeddable", pt.embeddable, &[post.to_value()]))
}

/// `use_block_editor_for_post_type( $post_type )`.
pub fn use_block_editor_for_post_type(ctx: &Ctx, post_type: &str) -> bool {
    if !post_type_exists(ctx, post_type) || !post_type_supports(ctx, post_type, "editor") {
        return false;
    }
    if get_post_type_object(ctx, post_type).is_some_and(|p| !p.show_in_rest) {
        return false;
    }
    apply_filters_bool(ctx, "use_block_editor_for_post_type", true, &[json!(post_type)])
}

/// `use_block_editor_for_post( $post )` (without the meta-box-loader admin special case).
pub fn use_block_editor_for_post(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    let v = use_block_editor_for_post_type(ctx, &post.post_type);
    Ok(apply_filters_bool(ctx, "use_block_editor_for_post", v, &[post.to_value()]))
}

// ---------------------------------------------------------------------------------------
// Sticky posts
// ---------------------------------------------------------------------------------------

fn sticky_ids(ctx: &Ctx) -> Option<Vec<i64>> {
    match rf_core::options::get_option(ctx, "sticky_posts") {
        Value::Array(a) => Some(a.iter().map(rf_core::php::value_intval).collect()),
        Value::Object(m) => Some(m.values().map(rf_core::php::value_intval).collect()),
        _ => None,
    }
}

/// `is_sticky( $post_id )`.
pub fn is_sticky(ctx: &Ctx, post_id: u64) -> bool {
    let sticky = sticky_ids(ctx).is_some_and(|s| s.contains(&(post_id as i64)));
    apply_filters_bool(ctx, "is_sticky", sticky, &[json!(post_id)])
}

/// `stick_post( $post_id )`.
pub fn stick_post(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let mut stickies = sticky_ids(ctx).unwrap_or_default();
    let mut seen = Vec::new();
    stickies.retain(|x| {
        if seen.contains(x) {
            false
        } else {
            seen.push(*x);
            true
        }
    });
    let id = post_id as i64;
    if !stickies.contains(&id) {
        stickies.push(id);
        let updated = rf_core::options::update_option(ctx, "sticky_posts", json!(stickies), None)?;
        if updated {
            do_action(ctx, "post_stuck", &[json!(post_id)]);
        }
    }
    Ok(())
}

/// `unstick_post( $post_id )`.
pub fn unstick_post(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(mut stickies) = sticky_ids(ctx) else { return Ok(()) };
    let mut seen = Vec::new();
    stickies.retain(|x| {
        if seen.contains(x) {
            false
        } else {
            seen.push(*x);
            true
        }
    });
    let id = post_id as i64;
    let Some(pos) = stickies.iter().position(|x| *x == id) else { return Ok(()) };
    stickies.remove(pos);
    if rf_core::options::update_option(ctx, "sticky_posts", json!(stickies), None)? {
        do_action(ctx, "post_unstuck", &[json!(post_id)]);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Default hooks
// ---------------------------------------------------------------------------------------

fn post_from_arg(v: Option<&Value>) -> Option<Post> {
    let v = v?;
    let m = v.as_object()?;
    let mut row = indexmap::IndexMap::new();
    for (k, val) in m {
        row.insert(k.clone(), if val.is_null() { None } else { Some(to_php_string(val)) });
    }
    let mut p = Post::from_row(&rf_core::DbRow(row));
    if let Some(f) = m.get("filter").and_then(|f| f.as_str()) {
        p.filter = f.to_string();
    }
    Some(p)
}

/// Converts a hook argument (a post object as produced by [`Post::to_value`]) back into a [`Post`].
pub fn post_from_value(v: &Value) -> Option<Post> {
    post_from_arg(Some(v))
}

fn log_err<T>(what: &str, r: RfResult<T>) {
    if let Err(e) = r {
        tracing::error!("{what}: {e}");
    }
}

/// `default-filters.php` hooks for posts.
pub(crate) fn register_default_hooks(b: &mut AppBuilder) {
    let h = &mut b.hooks;
    // Keys / mime types / guid sanitization (save + display).
    for tag in ["pre_post_type", "pre_post_status", "pre_post_comment_status", "pre_post_ping_status"] {
        h.add_filter(tag, "sanitize_key", 10, |ctx, v, _| json!(formatting::sanitize_key(ctx, &to_php_string(&v))));
    }
    for tag in ["pre_post_mime_type", "post_mime_type"] {
        h.add_filter(tag, "sanitize_mime_type", 10, |ctx, v, _| {
            json!(formatting::sanitize_mime_type(ctx, &to_php_string(&v)))
        });
    }
    // Places to balance tags on input (`balanceTags` only acts when the `use_balanceTags`
    // option is 1 and needs `force_balance_tags()` from the formatting layer, which a
    // higher crate can add on these hooks).
    for tag in ["content_save_pre", "excerpt_save_pre"] {
        h.add_filter(tag, "convert_invalid_entities", 10, |_, v, _| match v {
            Value::String(s) => json!(formatting::convert_invalid_entities(&s)),
            other => other,
        });
    }
    h.add_filter("pre_post_guid", "wp_strip_all_tags", 10, |_, v, _| {
        json!(formatting::wp_strip_all_tags(&to_php_string(&v), false))
    });
    h.add_filter("pre_post_guid", "sanitize_url", 10, |_, v, _| json!(formatting::esc_url_local(&to_php_string(&v), "db")));
    h.add_filter("post_guid", "esc_url", 10, |_, v, _| json!(formatting::esc_url_local(&to_php_string(&v), "display")));
    h.add_filter("sanitize_title", "sanitize_title_with_dashes", 10, |_, v, args| {
        let ctx_s = args.get(1).map(to_php_string).unwrap_or_else(|| "display".into());
        json!(formatting::sanitize_title_with_dashes(&to_php_string(&v), &ctx_s))
    });
    // Post lifecycle.
    h.add_filter("wp_insert_post_parent", "wp_check_post_hierarchy_for_loops", 10, |ctx, v, args| {
        let parent = rf_core::php::absint(&v);
        let post_id = args.first().map(rf_core::php::absint).unwrap_or(0);
        match insert::wp_check_post_hierarchy_for_loops(ctx, parent, post_id) {
            Ok(p) => json!(p),
            Err(e) => {
                tracing::error!("wp_check_post_hierarchy_for_loops: {e}");
                v
            }
        }
    });
    h.add_action("publish_future_post", "check_and_publish_future_post", 10, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        log_err("check_and_publish_future_post", insert::check_and_publish_future_post(ctx, id));
    });
    h.add_action("publish_post", "_publish_post_hook", 5, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        log_err("_publish_post_hook", insert::_publish_post_hook(ctx, id));
    });
    h.add_action("transition_post_status", "_transition_post_status", 5, |ctx, args| {
        let new = args.first().map(to_php_string).unwrap_or_default();
        let old = args.get(1).map(to_php_string).unwrap_or_default();
        if let Some(post) = post_from_arg(args.get(2)) {
            log_err("_transition_post_status", insert::_transition_post_status(ctx, &new, &old, &post));
        }
    });
    h.add_action("transition_post_status", "_update_term_count_on_transition_post_status", 10, |ctx, args| {
        let new = args.first().map(to_php_string).unwrap_or_default();
        let old = args.get(1).map(to_php_string).unwrap_or_default();
        if let Some(post) = post_from_arg(args.get(2)) {
            log_err(
                "_update_term_count_on_transition_post_status",
                insert::_update_term_count_on_transition_post_status(ctx, &new, &old, &post),
            );
        }
    });
    for (tag, prio) in [("post_updated", 12), ("attachment_updated", 12)] {
        h.add_action(tag, "wp_check_for_changed_slugs", prio, |ctx, args| {
            let id = args.first().map(rf_core::php::absint).unwrap_or(0);
            if let (Some(after), Some(before)) = (post_from_arg(args.get(1)), post_from_arg(args.get(2))) {
                log_err("wp_check_for_changed_slugs", insert::wp_check_for_changed_slugs(ctx, id, &after, &before));
            }
        });
        h.add_action(tag, "wp_check_for_changed_dates", prio, |ctx, args| {
            let id = args.first().map(rf_core::php::absint).unwrap_or(0);
            if let (Some(after), Some(before)) = (post_from_arg(args.get(1)), post_from_arg(args.get(2))) {
                log_err("wp_check_for_changed_dates", insert::wp_check_for_changed_dates(ctx, id, &after, &before));
            }
        });
    }
    h.add_action("before_delete_post", "_reset_front_page_settings_for_post", 10, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        log_err("_reset_front_page_settings_for_post", delete::_reset_front_page_settings_for_post(ctx, id));
    });
    h.add_action("before_delete_post", "_reset_privacy_policy_page_for_post", 10, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        log_err("_reset_privacy_policy_page_for_post", delete::_reset_privacy_policy_page_for_post(ctx, id));
    });
    h.add_action("wp_trash_post", "_reset_front_page_settings_for_post", 10, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        log_err("_reset_front_page_settings_for_post", delete::_reset_front_page_settings_for_post(ctx, id));
    });
}
