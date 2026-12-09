//! Creating and updating posts — ports of `wp_insert_post()`, `wp_update_post()`,
//! `wp_unique_post_slug()`, `_truncate_post_slug()`, `wp_resolve_post_date()`,
//! `wp_publish_post()`, `check_and_publish_future_post()`, `wp_transition_post_status()`,
//! `wp_after_insert_post()`, `wp_set_post_terms()` & friends, the default lifecycle hooks
//! (`_transition_post_status`, `_future_post_hook`, `_publish_post_hook`,
//! `wp_check_for_changed_slugs`, `wp_check_for_changed_dates`,
//! `wp_check_post_hierarchy_for_loops`) and the ping helpers.
//!
//! Inputs are PHP-like arrays ([`Value`] objects with the same keys as `$postarr`).
//! Errors that WordPress returns as `WP_Error` (with `$wp_error = true`) are returned as
//! `Ok(Err(WpError))`; database failures are `Err(RfError)`.

use super::formatting::{sanitize_title, sanitize_trackback_urls};
use super::time::{
    ZERO_DATE, current_time_mysql, get_date_from_gmt, get_gmt_from_date, gmdate_now, strtotime_gmt, wp_checkdate,
};
use super::{
    clean_post_cache, get_object_taxonomies, get_post, get_post_field_str, get_post_status_of, is_object_in_taxonomy,
    post_term_ids, post_term_names, sanitize_post_array, sanitize_post_field,
};
use crate::meta::{add_post_meta, delete_post_meta, get_post_meta, update_post_meta};
use crate::post_types::{get_post_stati, get_post_status_object, get_post_type_object, is_post_type_hierarchical, post_type_supports};
use crate::types::{Post, TaxonomyRegistry};
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use std::sync::Arc;

/// Default `$wp_rewrite->feeds`.
pub const DEFAULT_FEEDS: &[&str] = &["feed", "rdf", "rss", "rss2", "atom"];

/// `(ctx, post) -> get_permalink( $post )`.
pub type PermalinkFn = Arc<dyn Fn(&Ctx, &Post) -> String + Send + Sync>;
/// `(ctx, feature, args) -> current_theme_supports( $feature, ...$args )`.
pub type ThemeSupportsFn = Arc<dyn Fn(&Ctx, &str, &[Value]) -> bool + Send + Sync>;
/// `(ctx, post) -> array_keys( wp_get_theme()->get_page_templates( $post ) )`.
pub type PageTemplatesFn = Arc<dyn Fn(&Ctx, &Post) -> Vec<String> + Send + Sync>;
/// `(ctx, args) -> get_posts( $args )` (the raw `get_posts()` arguments, not yet parsed).
pub type GetPostsFn = Arc<dyn Fn(&Ctx, &Value) -> RfResult<Vec<Post>> + Send + Sync>;
/// `(ctx) -> $GLOBALS['post']`.
pub type GlobalPostFn = Arc<dyn Fn(&Ctx) -> Option<Post> + Send + Sync>;
/// `(ctx) -> $GLOBALS['content_width']` (`0` = unset).
pub type ContentWidthFn = Arc<dyn Fn(&Ctx) -> i64 + Send + Sync>;

/// Hooks other crates install at boot to complete the content layer: pretty permalinks
/// (also for the initial `guid`), theme support checks (`post-thumbnails`), page template
/// validation, the `WP_Query`-based `get_posts()`, the global `$post` and `$content_width`.
///
/// Every slot has two forms: the original `fn`-pointer fields (`get_permalink`,
/// `current_theme_supports`, `get_page_templates`; kept for existing callers) and closure
/// fields (`Arc<dyn Fn>`). When both are set, the closure wins. Read them through
/// [`ContentBridges::permalink_fn`] etc. (or the free functions of this module).
#[derive(Default, Clone)]
pub struct ContentBridges {
    /// `get_permalink( $post )` (rf-rewrite/rf-query). Fallback: the plain permalink.
    pub get_permalink: Option<fn(&Ctx, &Post) -> String>,
    /// `current_theme_supports( $feature, ...$args )`. Fallback: true for `post-thumbnails`.
    pub current_theme_supports: Option<fn(&Ctx, &str, &[Value]) -> bool>,
    /// `wp_get_theme()->get_page_templates( $post )` keys. Fallback: every template accepted.
    pub get_page_templates: Option<fn(&Ctx, &Post) -> Vec<String>>,
    /// Closure form of `get_permalink` (wins over the `fn` field).
    pub permalink: Option<PermalinkFn>,
    /// Closure form of `current_theme_supports` (wins over the `fn` field).
    pub theme_supports: Option<ThemeSupportsFn>,
    /// Closure form of `get_page_templates` (wins over the `fn` field).
    pub page_templates: Option<PageTemplatesFn>,
    /// `get_posts( $args )` through the full `WP_Query` (rf-query installs
    /// `rf_query::query::get_posts`). Fallback: [`super::query::PostQuery`] (direct SQL).
    pub get_posts: Option<GetPostsFn>,
    /// The global `$post` (rf-query's loop state), used by [`super::get_post_or_global`],
    /// `get_post_custom*( 0 )` and the other "defaults to the current post" functions.
    pub global_post: Option<GlobalPostFn>,
    /// The global `$content_width` (themes set it in `after_setup_theme`), used by
    /// `image_constrain_size_for_editor()`. Fallback: unset (0).
    pub content_width: Option<ContentWidthFn>,
}

impl ContentBridges {
    /// The installed permalink function (closure first, then the `fn` pointer).
    pub fn permalink_fn(&self) -> Option<PermalinkFn> {
        if let Some(f) = &self.permalink {
            return Some(f.clone());
        }
        self.get_permalink.map(|f| Arc::new(f) as PermalinkFn)
    }
    /// The installed `current_theme_supports` (closure first, then the `fn` pointer).
    pub fn theme_supports_fn(&self) -> Option<ThemeSupportsFn> {
        if let Some(f) = &self.theme_supports {
            return Some(f.clone());
        }
        self.current_theme_supports.map(|f| Arc::new(f) as ThemeSupportsFn)
    }
    /// The installed page-templates lookup (closure first, then the `fn` pointer).
    pub fn page_templates_fn(&self) -> Option<PageTemplatesFn> {
        if let Some(f) = &self.page_templates {
            return Some(f.clone());
        }
        self.get_page_templates.map(|f| Arc::new(f) as PageTemplatesFn)
    }
    /// Whether a pretty-permalink provider is installed.
    pub fn has_permalink(&self) -> bool {
        self.permalink.is_some() || self.get_permalink.is_some()
    }
}

pub(crate) fn bridges(ctx: &Ctx) -> ContentBridges {
    ctx.reg::<ContentBridges>().cloned().unwrap_or_default()
}

/// `current_theme_supports( $feature, ...$args )` through [`ContentBridges`].
pub fn current_theme_supports(ctx: &Ctx, feature: &str, args: &[Value]) -> bool {
    match bridges(ctx).theme_supports_fn() {
        Some(f) => f(ctx, feature, args),
        None => feature == "post-thumbnails",
    }
}

/// The global `$content_width` through [`ContentBridges::content_width`] (0 = unset).
pub fn content_width(ctx: &Ctx) -> i64 {
    match ctx.reg::<ContentBridges>().and_then(|b| b.content_width.clone()) {
        Some(f) => f(ctx),
        None => 0,
    }
}

/// `wp_force_plain_post_permalink( $post, $sample )`. `sample = None` means PHP's `null`:
/// a post whose `filter` is `sample` is then treated as a sample.
pub fn wp_force_plain_post_permalink_opt(ctx: &Ctx, post: &Post, sample: Option<bool>) -> RfResult<bool> {
    let sample = sample.unwrap_or(post.filter == "sample");
    let status = get_post_status_of(ctx, post)?;
    let (Some(so), Some(_)) = (get_post_status_object(ctx, &status), get_post_type_object(ctx, &post.post_type)) else {
        return Ok(true);
    };
    Ok(!(crate::post_types::is_post_status_viewable(ctx, &status)
        || (so.private && crate::capabilities::current_user_can(ctx, "read_post", &[json!(post.id)])) || (so.protected && sample)))
}

/// `wp_force_plain_post_permalink( $post, $sample )`.
pub fn wp_force_plain_post_permalink(ctx: &Ctx, post: &Post, sample: bool) -> RfResult<bool> {
    wp_force_plain_post_permalink_opt(ctx, post, Some(sample))
}

/// `get_permalink( $post )`: delegates to the installed permalink provider
/// ([`ContentBridges`], rf-rewrite); otherwise WordPress' plain-permalink branches:
/// `get_page_link()` (front page → `home_url( '/' )`, `_get_page_link` / `page_link`
/// filters), `get_attachment_link()` (`?attachment_id=`), `get_post_permalink()` for
/// non-built-in types (`?{query_var}={slug}` unencoded, or `?post_type=&p=`) and `?p=` with
/// `pre_post_link` / `post_link` for every built-in type.
pub fn get_permalink(ctx: &Ctx, post: &Post) -> RfResult<String> {
    if let Some(f) = bridges(ctx).permalink_fn() {
        return Ok(f(ctx, post));
    }
    get_permalink_plain(ctx, post)
}

/// `get_permalink( $post_id )` — `None` for a missing post (PHP `false`).
pub fn get_permalink_by_id(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    let Some(post) = super::get_post_or_global(ctx, post_id)? else { return Ok(None) };
    if post.id == 0 {
        return Ok(None);
    }
    Ok(Some(get_permalink(ctx, &post)?))
}

/// `get_page_link( $post )` with plain permalinks (front page → `home_url( '/' )`).
pub fn get_page_link_plain(ctx: &Ctx, post: &Post, sample: bool) -> String {
    let link = if rf_core::options::get_option_str(ctx, "show_on_front") == "page"
        && rf_core::options::get_option_i64(ctx, "page_on_front") == post.id as i64
    {
        rf_core::links::home_url(ctx, "/")
    } else {
        _get_page_link_plain(ctx, post)
    };
    apply_filters_str(ctx, "page_link", link, &[json!(post.id), json!(sample)])
}

/// `_get_page_link( $post )` with plain permalinks (`?page_id=`, `_get_page_link` filter).
pub fn _get_page_link_plain(ctx: &Ctx, post: &Post) -> String {
    let link = rf_core::links::home_url(ctx, &format!("?page_id={}", post.id));
    apply_filters_str(ctx, "_get_page_link", link, &[json!(post.id)])
}

/// `get_post_permalink( $post )` (non-built-in post types) with plain permalinks.
pub fn get_post_permalink_plain(ctx: &Ctx, post: &Post, sample: bool) -> RfResult<String> {
    let force_plain = wp_force_plain_post_permalink_opt(ctx, post, None)?;
    let pt = get_post_type_object(ctx, &post.post_type);
    let mut slug = post.post_name.clone();
    if pt.is_some_and(|p| p.hierarchical) {
        slug = super::query::get_page_uri(ctx, post.id)?.unwrap_or_default();
    }
    let qv = pt.map(|p| p.query_var.clone()).unwrap_or(Value::Bool(false));
    // add_query_arg() builds the query with build_query() (no urlencoding).
    let l = if truthy(&qv) && !force_plain {
        format!("?{}={}", to_php_string(&qv), slug)
    } else {
        format!("?post_type={}&p={}", post.post_type, post.id)
    };
    let l = rf_core::links::home_url(ctx, &l);
    Ok(apply_filters_str(ctx, "post_type_link", l, &[post.to_value(), json!(false), json!(sample)]))
}

/// `get_permalink()` ignoring the permalink provider (plain permalinks).
pub fn get_permalink_plain(ctx: &Ctx, post: &Post) -> RfResult<String> {
    let sample = post.filter == "sample";
    if post.id == 0 {
        return Ok(String::new());
    }
    let link = match post.post_type.as_str() {
        "page" => get_page_link_plain(ctx, post, sample),
        "attachment" => {
            let l = rf_core::links::home_url(ctx, &format!("/?attachment_id={}", post.id));
            apply_filters_str(ctx, "attachment_link", l, &[json!(post.id)])
        }
        t if get_post_type_object(ctx, t).is_some_and(|p| !p.builtin) => get_post_permalink_plain(ctx, post, sample)?,
        _ => {
            let permalink = rf_core::options::get_option(ctx, "permalink_structure");
            if has_filter(ctx, "pre_post_link") {
                apply_filters(ctx, "pre_post_link", permalink, &[post.to_value(), json!(false)]);
            }
            let l = rf_core::links::home_url(ctx, &format!("?p={}", post.id));
            apply_filters_str(ctx, "post_link", l, &[post.to_value(), json!(false)])
        }
    };
    Ok(link)
}

/// `get_default_comment_status( $post_type, $comment_type )`.
pub fn get_default_comment_status(ctx: &Ctx, post_type: &str, comment_type: &str) -> String {
    let (supports, option) =
        if comment_type == "pingback" || comment_type == "trackback" { ("trackbacks", "ping") } else { ("comments", "comment") };
    let status = if post_type == "page" {
        "closed".to_string()
    } else if post_type_supports(ctx, post_type, supports) {
        rf_core::options::get_option_str(ctx, &format!("default_{option}_status"))
    } else {
        "closed".to_string()
    };
    apply_filters_str(ctx, "get_default_comment_status", status, &[json!(post_type), json!(comment_type)])
}

/// `wp_resolve_post_date( $post_date, $post_date_gmt )` — `None` for invalid dates.
pub fn wp_resolve_post_date(ctx: &Ctx, post_date: &str, post_date_gmt: &str) -> Option<String> {
    let mut date = post_date.to_string();
    if date.is_empty() || date == ZERO_DATE {
        if post_date_gmt.is_empty() || post_date_gmt == ZERO_DATE {
            date = current_time_mysql(ctx, false);
        } else {
            date = get_date_from_gmt(ctx, post_date_gmt);
        }
    }
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(\d{4})-(\d{1,2})-(\d{1,2})").unwrap());
    let c = RE.captures(&date)?;
    if !wp_checkdate(ctx, &c[2], &c[3], &c[1], &date) {
        return None;
    }
    Some(date)
}

/// `_truncate_post_slug( $slug, $length )`.
pub fn _truncate_post_slug(slug: &str, length: usize) -> String {
    let mut s = slug.to_string();
    if s.len() > length {
        let decoded = rf_core::util::urldecode(&s);
        if decoded == s {
            let mut end = length;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
        } else {
            s = super::formatting::utf8_uri_encode(&decoded, length, true);
        }
    }
    s.trim_end_matches('-').to_string()
}

/// PHP truthiness of a string (`''` and `'0'` are false).
fn php_truthy_str(s: &str) -> bool {
    !s.is_empty() && s != "0"
}

/// `wp_unique_post_slug( $slug, $post_id, $post_status, $post_type, $post_parent )`.
pub fn wp_unique_post_slug(
    ctx: &Ctx,
    slug: &str,
    post_id: u64,
    post_status: &str,
    post_type: &str,
    post_parent: u64,
) -> RfResult<String> {
    if ["draft", "pending", "auto-draft"].contains(&post_status)
        || (post_status == "inherit" && post_type == "revision")
        || post_type == "user_request"
    {
        return Ok(slug.to_string());
    }
    let ov = apply_filters(
        ctx,
        "pre_wp_unique_post_slug",
        Value::Null,
        &[json!(slug), json!(post_id), json!(post_status), json!(post_type), json!(post_parent)],
    );
    if !ov.is_null() {
        return Ok(to_php_string(&ov));
    }
    let db = ctx.db();
    let posts = db.posts();
    let original = slug.to_string();
    let mut slug = slug.to_string();
    let feeds = DEFAULT_FEEDS;
    let is_feed = |s: &str| feeds.contains(&s);
    let next_alt = |base: &str, check: &dyn Fn(&str) -> RfResult<bool>| -> RfResult<String> {
        let mut suffix = 2u64;
        loop {
            let alt = format!("{}-{suffix}", _truncate_post_slug(base, 200 - (suffix.to_string().len() + 1)));
            if !check(&alt)? {
                return Ok(alt);
            }
            suffix += 1;
        }
    };
    if post_type == "attachment" {
        let check = |s: &str| -> RfResult<bool> {
            Ok(db
                .get_var(&format!("SELECT post_name FROM {posts} WHERE post_name = ? AND ID != ? LIMIT 1"), (s, post_id))?
                .is_some_and(|v| php_truthy_str(&v)))
        };
        let bad = apply_filters_bool(ctx, "wp_unique_post_slug_is_bad_attachment_slug", false, &[json!(slug)]);
        if check(&slug)? || is_feed(&slug) || slug == "embed" || bad {
            slug = next_alt(&slug, &check)?;
        }
    } else if is_post_type_hierarchical(ctx, post_type) {
        if post_type == "nav_menu_item" {
            return Ok(slug);
        }
        let check = |s: &str| -> RfResult<bool> {
            Ok(db
                .get_var(
                    &format!(
                        "SELECT post_name FROM {posts} WHERE post_name = ? AND post_type IN ( ?, 'attachment' ) AND ID != ? AND post_parent = ? LIMIT 1"
                    ),
                    (s, post_type, post_id, post_parent),
                )?
                .is_some_and(|v| php_truthy_str(&v)))
        };
        let bad = apply_filters_bool(
            ctx,
            "wp_unique_post_slug_is_bad_hierarchical_slug",
            false,
            &[json!(slug), json!(post_type), json!(post_parent)],
        );
        static PAGED: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(page)?\d+$").unwrap());
        if check(&slug)? || is_feed(&slug) || slug == "embed" || PAGED.is_match(&slug) || bad {
            slug = next_alt(&slug, &check)?;
        }
    } else {
        let check = |s: &str| -> RfResult<bool> {
            Ok(db
                .get_var(
                    &format!("SELECT post_name FROM {posts} WHERE post_name = ? AND post_type = ? AND ID != ? LIMIT 1"),
                    (s, post_type, post_id),
                )?
                .is_some_and(|v| php_truthy_str(&v)))
        };
        let post = get_post(ctx, post_id)?;
        let mut conflicts_with_date_archive = false;
        if post_type == "post"
            && post.as_ref().is_none_or(|p| p.post_name != slug)
            && !slug.is_empty()
            && slug.bytes().all(|b| b.is_ascii_digit())
        {
            let slug_num = rf_core::php::intval(&slug);
            if slug_num != 0 {
                let ps = rf_core::options::get_option_str(ctx, "permalink_structure");
                let perm: Vec<&str> = ps.split('/').filter(|s| !s.is_empty() && *s != "0").collect();
                if let Some(idx) = perm.iter().position(|s| *s == "%postname%")
                    && (idx == 0
                        || (idx > 0 && perm[idx - 1] == "%year%" && slug_num < 13)
                        || (idx > 0 && perm[idx - 1] == "%monthnum%" && slug_num < 32))
                    {
                        conflicts_with_date_archive = true;
                    }
            }
        }
        let bad = apply_filters_bool(ctx, "wp_unique_post_slug_is_bad_flat_slug", false, &[json!(slug), json!(post_type)]);
        if check(&slug)? || is_feed(&slug) || slug == "embed" || conflicts_with_date_archive || bad {
            slug = next_alt(&slug, &check)?;
        }
    }
    Ok(apply_filters_str(
        ctx,
        "wp_unique_post_slug",
        slug,
        &[json!(post_id), json!(post_status), json!(post_type), json!(post_parent), json!(original)],
    ))
}

/// `wp_add_trashed_suffix_to_post_name_for_post( $post )` — returns the new post_name.
pub fn wp_add_trashed_suffix_to_post_name_for_post(ctx: &Ctx, post_id: u64) -> RfResult<String> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(String::new()) };
    if post.post_name.ends_with("__trashed") {
        return Ok(post.post_name);
    }
    add_post_meta(ctx, post.id, "_wp_desired_post_slug", json!(post.post_name), false)?;
    let name = format!("{}__trashed", _truncate_post_slug(&post.post_name, 191));
    ctx.db().update(&ctx.db().posts(), &[("post_name", DbValue::from(name.as_str()))], &[("ID", DbValue::from(post.id))])?;
    clean_post_cache(ctx, post.id)?;
    Ok(name)
}

/// `wp_add_trashed_suffix_to_post_name_for_trashed_posts( $post_name, $post_id )`.
pub fn wp_add_trashed_suffix_to_post_name_for_trashed_posts(ctx: &Ctx, post_name: &str, post_id: u64) -> RfResult<()> {
    let trashed = super::query::get_posts(
        ctx,
        &json!({"name": post_name, "post_status": "trash", "post_type": "any", "nopaging": true, "post__not_in": [post_id]}),
    )?;
    for p in trashed {
        wp_add_trashed_suffix_to_post_name_for_post(ctx, p.id)?;
    }
    Ok(())
}

fn val_str(m: &Map<String, Value>, k: &str) -> String {
    m.get(k).map(to_php_string).unwrap_or_default()
}

fn db_value(v: &Value) -> DbValue {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                DbValue::Int(i)
            } else if let Some(u) = n.as_u64() {
                DbValue::UInt(u)
            } else {
                DbValue::Bytes(to_php_string(v).into_bytes())
            }
        }
        Value::Null => DbValue::Bytes(Vec::new()),
        other => DbValue::Bytes(to_php_string(other).into_bytes()),
    }
}

/// `wp_insert_post( $postarr, true, $fire_after_hooks )`. Returns the post id.
pub fn wp_insert_post(ctx: &Ctx, postarr: &Value, fire_after_hooks: bool) -> RfResult<Result<u64, WpError>> {
    let unsanitized = postarr.clone();
    let user_id = ctx.current_user_id();
    let defaults = json!({
        "post_author": user_id, "post_content": "", "post_content_filtered": "", "post_title": "",
        "post_excerpt": "", "post_status": "draft", "post_type": "post", "comment_status": "",
        "ping_status": "", "post_password": "", "to_ping": "", "pinged": "", "post_parent": 0,
        "menu_order": 0, "guid": "", "import_id": 0, "context": "", "post_date": "", "post_date_gmt": ""
    });
    let mut parr = rf_core::util::wp_parse_args(postarr, &defaults).as_object().cloned().unwrap_or_default();
    parr.shift_remove("filter");
    let parr = sanitize_post_array(ctx, &Value::Object(parr), "db").as_object().cloned().unwrap_or_default();

    let mut post_id: u64 = 0;
    let mut update = false;
    let mut guid = val_str(&parr, "guid");
    let previous_status: String;
    let post_before: Option<Post>;
    if parr.get("ID").is_some_and(truthy) {
        update = true;
        post_id = rf_core::php::absint(&parr["ID"]);
        post_before = get_post(ctx, post_id)?;
        if post_before.is_none() {
            return Ok(Err(WpError::new("invalid_post", "Invalid post ID.")));
        }
        guid = get_post_field_str(ctx, "guid", post_id, "display")?;
        previous_status = get_post_field_str(ctx, "post_status", post_id, "display")?;
    } else {
        previous_status = "new".into();
        post_before = None;
    }
    let post_type = {
        let t = val_str(&parr, "post_type");
        if t.is_empty() { "post".to_string() } else { t }
    };
    let post_title = val_str(&parr, "post_title");
    let post_content = val_str(&parr, "post_content");
    let post_excerpt = val_str(&parr, "post_excerpt");
    let mut post_name: String = if parr.get("post_name").is_some_and(|v| !v.is_null()) {
        val_str(&parr, "post_name")
    } else if let Some(pb) = &post_before {
        pb.post_name.clone()
    } else {
        String::new()
    };
    let f = |s: &str| !truthy(&json!(s));
    let maybe_empty = post_type != "attachment"
        && f(&post_content)
        && f(&post_title)
        && f(&post_excerpt)
        && post_type_supports(ctx, &post_type, "editor")
        && post_type_supports(ctx, &post_type, "title")
        && post_type_supports(ctx, &post_type, "excerpt");
    if apply_filters_bool(ctx, "wp_insert_post_empty_content", maybe_empty, &[Value::Object(parr.clone())]) {
        return Ok(Err(WpError::new("empty_content", "Content, title, and excerpt are empty.")));
    }
    let mut post_status = {
        let s = val_str(&parr, "post_status");
        if s.is_empty() || s == "0" { "draft".to_string() } else { s }
    };
    if post_type == "attachment" && !["inherit", "private", "trash", "auto-draft"].contains(&post_status.as_str()) {
        post_status = "inherit".into();
    }
    let mut post_category: Vec<Value> = Vec::new();
    match parr.get("post_category") {
        Some(v) if truthy(v) => {
            let items: Vec<Value> = match v {
                Value::Array(a) => a.clone(),
                Value::Object(m) => m.values().cloned().collect(),
                other => vec![other.clone()],
            };
            post_category = items.into_iter().filter(truthy).collect();
        }
        None if update => {
            if let Some(pb) = &post_before {
                post_category = post_term_ids(ctx, pb, "category")?.into_iter().map(|i| json!(i)).collect();
            }
        }
        _ => {}
    }
    if post_category.is_empty() {
        if post_type == "post" && post_status != "auto-draft" {
            post_category = vec![rf_core::options::get_option(ctx, "default_category")];
        } else {
            post_category = Vec::new();
        }
    }
    if post_status == "pending" {
        let pt = get_post_type_object(ctx, &post_type);
        if !update && pt.is_some_and(|p| !crate::capabilities::current_user_can(ctx, p.cap_of("publish_posts"), &[])) {
            post_name = String::new();
        } else if update && !crate::capabilities::current_user_can(ctx, "publish_post", &[json!(post_id)]) {
            post_name = String::new();
        }
    }
    if post_name.is_empty() {
        if !["draft", "pending", "auto-draft"].contains(&post_status.as_str()) {
            post_name = sanitize_title(ctx, &post_title, "", "save");
        } else {
            post_name = String::new();
        }
    } else {
        let check_name = sanitize_title(ctx, &post_name, "", "old-save");
        if update
            && rf_core::util::urlencode(&post_name).to_lowercase() == check_name
            && get_post_field_str(ctx, "post_name", post_id, "display")? == check_name
        {
            post_name = check_name;
        } else {
            post_name = sanitize_title(ctx, &post_name, "", "save");
        }
    }
    let Some(post_date) = wp_resolve_post_date(ctx, &val_str(&parr, "post_date"), &val_str(&parr, "post_date_gmt")) else {
        return Ok(Err(WpError::new("invalid_date", "Invalid date.")));
    };
    let in_gmt = val_str(&parr, "post_date_gmt");
    let post_date_gmt = if in_gmt.is_empty() || in_gmt == "0" || in_gmt == ZERO_DATE {
        let floating = get_post_stati(ctx, &json!({"date_floating": true}), "and");
        if !floating.contains(&post_status) { get_gmt_from_date(ctx, &post_date) } else { ZERO_DATE.to_string() }
    } else {
        in_gmt
    };
    let (post_modified, post_modified_gmt) = if update || post_date == ZERO_DATE {
        (current_time_mysql(ctx, false), current_time_mysql(ctx, true))
    } else {
        (post_date.clone(), post_date_gmt.clone())
    };
    if post_type != "attachment" {
        let now = strtotime_gmt(&gmdate_now()).unwrap_or(0);
        let gmt = strtotime_gmt(&post_date_gmt);
        if post_status == "publish" {
            if gmt.is_some_and(|g| g - now >= 60) {
                post_status = "future".into();
            }
        } else if post_status == "future" && gmt.is_none_or(|g| g - now < 60) {
            post_status = "publish".into();
        }
    }
    let comment_status = {
        let c = val_str(&parr, "comment_status");
        if c.is_empty() || c == "0" {
            if update { "closed".to_string() } else { get_default_comment_status(ctx, &post_type, "comment") }
        } else {
            c
        }
    };
    let post_content_filtered = val_str(&parr, "post_content_filtered");
    let post_author = parr.get("post_author").filter(|v| !v.is_null()).cloned().unwrap_or(json!(user_id));
    let ping_status = {
        let p = val_str(&parr, "ping_status");
        if p.is_empty() || p == "0" { get_default_comment_status(ctx, &post_type, "pingback") } else { p }
    };
    let to_ping = match parr.get("to_ping") {
        Some(v) if !v.is_null() => sanitize_trackback_urls(ctx, &to_php_string(v)),
        _ => String::new(),
    };
    let pinged = val_str(&parr, "pinged");
    let import_id = parr.get("import_id").map(value_intval).unwrap_or(0);
    let menu_order = parr.get("menu_order").filter(|v| !v.is_null()).map(value_intval).unwrap_or(0);
    let mut post_password = val_str(&parr, "post_password");
    if post_status == "private" {
        post_password = String::new();
    }
    let post_parent_in = parr.get("post_parent").filter(|v| !v.is_null()).map(value_intval).unwrap_or(0);
    let new_postarr = json!({
        "ID": post_id, "post_author": post_author, "post_content": post_content,
        "post_content_filtered": post_content_filtered, "post_title": post_title, "post_excerpt": post_excerpt,
        "post_status": post_status, "post_type": post_type, "comment_status": comment_status,
        "ping_status": ping_status, "post_password": post_password, "to_ping": to_ping, "pinged": pinged,
        "post_parent": post_parent_in, "menu_order": menu_order, "guid": guid, "import_id": import_id,
        "post_date": post_date, "post_date_gmt": post_date_gmt
    });
    let post_parent = value_intval(&apply_filters(
        ctx,
        "wp_insert_post_parent",
        json!(post_parent_in),
        &[json!(post_id), new_postarr, Value::Object(parr.clone())],
    ))
    .max(0) as u64;
    if previous_status == "trash" && post_status != "trash" {
        let desired = to_php_string(&get_post_meta(ctx, post_id, "_wp_desired_post_slug", true)?);
        if !desired.is_empty() {
            delete_post_meta(ctx, post_id, "_wp_desired_post_slug", &json!(""))?;
            post_name = desired;
        }
    }
    if post_status != "trash" && !post_name.is_empty() {
        let add = apply_filters_bool(
            ctx,
            "add_trashed_suffix_to_trashed_posts",
            true,
            &[json!(post_name), json!(post_id)],
        );
        if add {
            wp_add_trashed_suffix_to_post_name_for_trashed_posts(ctx, &post_name, post_id)?;
        }
    }
    if post_status == "trash" && previous_status != "trash" && previous_status != "new" {
        post_name = wp_add_trashed_suffix_to_post_name_for_post(ctx, post_id)?;
    }
    post_name = wp_unique_post_slug(ctx, &post_name, post_id, &post_status, &post_type, post_parent)?;
    let post_mime_type = val_str(&parr, "post_mime_type");

    let mut data = Map::new();
    data.insert("post_author".into(), post_author);
    data.insert("post_date".into(), json!(post_date));
    data.insert("post_date_gmt".into(), json!(post_date_gmt));
    data.insert("post_content".into(), json!(post_content));
    data.insert("post_content_filtered".into(), json!(post_content_filtered));
    data.insert("post_title".into(), json!(post_title));
    data.insert("post_excerpt".into(), json!(post_excerpt));
    data.insert("post_status".into(), json!(post_status));
    data.insert("post_type".into(), json!(post_type));
    data.insert("comment_status".into(), json!(comment_status));
    data.insert("ping_status".into(), json!(ping_status));
    data.insert("post_password".into(), json!(post_password));
    data.insert("post_name".into(), json!(post_name));
    data.insert("to_ping".into(), json!(to_ping));
    data.insert("pinged".into(), json!(pinged));
    data.insert("post_modified".into(), json!(post_modified));
    data.insert("post_modified_gmt".into(), json!(post_modified_gmt));
    data.insert("post_parent".into(), json!(post_parent));
    data.insert("menu_order".into(), json!(menu_order));
    data.insert("post_mime_type".into(), json!(post_mime_type));
    data.insert("guid".into(), json!(guid));
    let filter = if post_type == "attachment" { "wp_insert_attachment_data" } else { "wp_insert_post_data" };
    let filtered = apply_filters(
        ctx,
        filter,
        Value::Object(data.clone()),
        &[Value::Object(parr.clone()), unsanitized.clone(), json!(update)],
    );
    if let Value::Object(m) = filtered {
        data = m;
    }
    let db = ctx.db();
    let posts_t = db.posts();
    let cols: Vec<(String, DbValue)> = data.iter().map(|(k, v)| (k.clone(), db_value(v))).collect();
    if update {
        do_action(ctx, "pre_post_update", &[json!(post_id), Value::Object(data.clone())]);
        let refs: Vec<(&str, DbValue)> = cols.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        if let Err(e) = db.update(&posts_t, &refs, &[("ID", DbValue::from(post_id))]) {
            let msg = if post_type == "attachment" {
                "Could not update attachment in the database."
            } else {
                "Could not update post in the database."
            };
            return Ok(Err(WpError::with_data("db_update_error", msg, json!(e.to_string()))));
        }
    } else {
        let mut cols = cols;
        if import_id > 0 {
            let exists = db.get_var(&format!("SELECT ID FROM {posts_t} WHERE ID = ?"), (import_id,))?;
            if exists.is_none() {
                cols.insert(0, ("ID".into(), DbValue::Int(import_id)));
                data.insert("ID".into(), json!(import_id));
            }
        }
        do_action(ctx, "pre_post_insert", &[Value::Object(data.clone())]);
        let refs: Vec<(&str, DbValue)> = cols.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        match db.insert(&posts_t, &refs) {
            Ok(id) => post_id = id,
            Err(e) => {
                let msg = if post_type == "attachment" {
                    "Could not insert attachment into the database."
                } else {
                    "Could not insert post into the database."
                };
                return Ok(Err(WpError::with_data("db_insert_error", msg, json!(e.to_string()))));
            }
        }
    }
    let data_status = val_str(&data, "post_status");
    if val_str(&data, "post_name").is_empty() && !["draft", "pending", "auto-draft"].contains(&data_status.as_str()) {
        let t = sanitize_title(ctx, &val_str(&data, "post_title"), &post_id.to_string(), "save");
        let name = wp_unique_post_slug(ctx, &t, post_id, &data_status, &post_type, post_parent)?;
        db.update(&posts_t, &[("post_name", DbValue::from(name.as_str()))], &[("ID", DbValue::from(post_id))])?;
        data.insert("post_name".into(), json!(name));
        clean_post_cache(ctx, post_id)?;
    }
    if is_object_in_taxonomy(ctx, &post_type, "category") {
        wp_set_post_categories(ctx, post_id, &Value::Array(post_category.clone()), false)?;
    }
    if let Some(tags) = parr.get("tags_input").filter(|v| !v.is_null())
        && is_object_in_taxonomy(ctx, &post_type, "post_tag") {
            wp_set_post_tags(ctx, post_id, tags, false)?;
        }
    let mut tax_input: Map<String, Value> = match parr.get("tax_input") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    if post_status != "auto-draft"
        && let Some(reg) = ctx.reg::<TaxonomyRegistry>() {
            for tax in get_object_taxonomies(ctx, &post_type) {
                let Some(t) = reg.taxonomies.get(&tax) else { continue };
                if !truthy(&t.default_term) {
                    continue;
                }
                if let Some(Value::Array(a)) = tax_input.get(&tax) {
                    let filtered: Vec<Value> = a.iter().filter(|v| truthy(v)).cloned().collect();
                    tax_input.insert(tax.clone(), Value::Array(filtered));
                }
                let terms = super::terms_bridge::get_object_term_ids(ctx, post_id, &tax)?;
                if !terms.is_empty() && !tax_input.get(&tax).is_some_and(truthy) {
                    tax_input.insert(tax.clone(), json!(terms));
                }
                if !tax_input.get(&tax).is_some_and(truthy) {
                    let def = rf_core::options::get_option(ctx, &format!("default_term_{tax}"));
                    if truthy(&def) {
                        tax_input.insert(tax.clone(), json!([value_intval(&def)]));
                    }
                }
            }
        }
    if !tax_input.is_empty() {
        for (tax, tags) in &tax_input {
            let Some(tobj) = ctx.reg::<TaxonomyRegistry>().and_then(|r| r.taxonomies.get(tax)).cloned() else {
                tracing::warn!("wp_insert_post: Invalid taxonomy: {tax}.");
                continue;
            };
            let tags = match tags {
                Value::Array(a) => Value::Array(a.iter().filter(|v| truthy(v)).cloned().collect()),
                other => other.clone(),
            };
            let assign = tobj.cap.get("assign_terms").cloned().unwrap_or_else(|| "assign_terms".into());
            if crate::capabilities::current_user_can(ctx, &assign, &[]) {
                wp_set_post_terms(ctx, post_id, &tags, tax, false)?;
            }
        }
    }
    if let Some(Value::Object(meta)) = parr.get("meta_input") {
        for (k, v) in meta {
            update_post_meta(ctx, post_id, k, v.clone(), &json!(""))?;
        }
    }
    let current_guid = get_post_field_str(ctx, "guid", post_id, "raw")?;
    if !update && current_guid.is_empty()
        && let Some(p) = get_post(ctx, post_id)? {
            let link = get_permalink(ctx, &p)?;
            db.update(&posts_t, &[("guid", DbValue::from(link.as_str()))], &[("ID", DbValue::from(post_id))])?;
        }
    if val_str(&parr, "post_type") == "attachment" {
        let file = val_str(&parr, "file");
        if !file.is_empty() && file != "0" {
            crate::attachments::update_attached_file(ctx, post_id, &file)?;
        }
        let context = val_str(&parr, "context");
        if !context.is_empty() && context != "0" {
            add_post_meta(ctx, post_id, "_wp_attachment_context", json!(context), true)?;
        }
    }
    if let Some(thumb) = parr.get("_thumbnail_id").filter(|v| !v.is_null()) {
        let mut support = (current_theme_supports(ctx, "post-thumbnails", &[json!(post_type)])
            && post_type_supports(ctx, &post_type, "thumbnail"))
            || post_type == "revision";
        if !support && post_type == "attachment" && !post_mime_type.is_empty() {
            if crate::attachments::wp_attachment_is(ctx, "audio", post_id)? {
                support = post_type_supports(ctx, "attachment:audio", "thumbnail")
                    || current_theme_supports(ctx, "post-thumbnails", &[json!("attachment:audio")]);
            } else if crate::attachments::wp_attachment_is(ctx, "video", post_id)? {
                support = post_type_supports(ctx, "attachment:video", "thumbnail")
                    || current_theme_supports(ctx, "post-thumbnails", &[json!("attachment:video")]);
            }
        }
        if support {
            let tid = value_intval(thumb);
            if tid == -1 {
                crate::attachments::delete_post_thumbnail(ctx, post_id)?;
            } else {
                crate::attachments::set_post_thumbnail(ctx, post_id, tid.max(0) as u64)?;
            }
        }
    }
    clean_post_cache(ctx, post_id)?;
    let Some(post) = get_post(ctx, post_id)? else {
        return Ok(Err(WpError::new("invalid_post", "Invalid post ID.")));
    };
    let page_template = val_str(&parr, "page_template");
    if !page_template.is_empty() && page_template != "0" {
        let valid = match bridges(ctx).page_templates_fn() {
            Some(f) => page_template == "default" || f(ctx, &post).contains(&page_template),
            None => true,
        };
        if !valid {
            return Ok(Err(WpError::new("invalid_page_template", "Invalid page template.")));
        }
        update_post_meta(ctx, post_id, "_wp_page_template", json!(page_template), &json!(""))?;
    }
    let pv = post.to_value();
    if val_str(&parr, "post_type") != "attachment" {
        wp_transition_post_status(ctx, &data_status, &previous_status, &post);
    } else {
        if update {
            do_action(ctx, "edit_attachment", &[json!(post_id)]);
            let after = get_post(ctx, post_id)?.map(|p| p.to_value()).unwrap_or(Value::Null);
            let before = post_before.as_ref().map(Post::to_value).unwrap_or(Value::Null);
            do_action(ctx, "attachment_updated", &[json!(post_id), after, before]);
        } else {
            do_action(ctx, "add_attachment", &[json!(post_id)]);
        }
        return Ok(Ok(post_id));
    }
    if update {
        do_action(ctx, &format!("edit_post_{}", post.post_type), &[json!(post_id), pv.clone()]);
        do_action(ctx, "edit_post", &[json!(post_id), pv.clone()]);
        let after = get_post(ctx, post_id)?.map(|p| p.to_value()).unwrap_or(Value::Null);
        let before = post_before.as_ref().map(Post::to_value).unwrap_or(Value::Null);
        do_action(ctx, "post_updated", &[json!(post_id), after, before]);
    }
    do_action(ctx, &format!("save_post_{}", post.post_type), &[json!(post_id), pv.clone(), json!(update)]);
    do_action(ctx, "save_post", &[json!(post_id), pv.clone(), json!(update)]);
    do_action(ctx, "wp_insert_post", &[json!(post_id), pv, json!(update)]);
    if fire_after_hooks {
        wp_after_insert_post(ctx, post_id, update, post_before.as_ref())?;
    }
    Ok(Ok(post_id))
}

/// `WP_Post::to_array()` — the post fields plus `ancestors`, `page_template`,
/// `post_category` and `tags_input`.
pub fn post_to_array(ctx: &Ctx, post: &Post) -> RfResult<Map<String, Value>> {
    let mut m = post.to_value().as_object().cloned().unwrap_or_default();
    m.insert("ancestors".into(), json!(super::query::get_post_ancestors(ctx, post.id)?));
    m.insert("page_template".into(), get_post_meta(ctx, post.id, "_wp_page_template", true)?);
    m.insert("post_category".into(), json!(post_term_ids(ctx, post, "category")?));
    m.insert("tags_input".into(), json!(post_term_names(ctx, post, "post_tag")?));
    Ok(m)
}

/// `wp_update_post( $postarr, true, $fire_after_hooks )`.
pub fn wp_update_post(ctx: &Ctx, postarr: &Value, fire_after_hooks: bool) -> RfResult<Result<u64, WpError>> {
    let parr = postarr.as_object().cloned().unwrap_or_default();
    let id = parr.get("ID").map(rf_core::php::absint).unwrap_or(0);
    let Some(current) = get_post(ctx, id)? else {
        return Ok(Err(WpError::new("invalid_post", "Invalid post ID.")));
    };
    let post = post_to_array(ctx, &current)?;
    let post_cats = match parr.get("post_category") {
        Some(Value::Array(a)) if !a.is_empty() => Value::Array(a.clone()),
        _ => post.get("post_category").cloned().unwrap_or(json!([])),
    };
    let clear_date = ["draft", "pending", "auto-draft"].contains(&current.post_status.as_str())
        && !parr.get("edit_date").is_some_and(truthy)
        && current.post_date_gmt == ZERO_DATE;
    let mut merged = post.clone();
    for (k, v) in parr {
        merged.insert(k, v);
    }
    merged.insert("post_category".into(), post_cats);
    if clear_date {
        merged.insert("post_date".into(), json!(current_time_mysql(ctx, false)));
        merged.insert("post_date_gmt".into(), json!(""));
    }
    if val_str(&merged, "post_type") == "attachment" {
        return crate::attachments::wp_insert_attachment(ctx, &Value::Object(merged), None, 0, fire_after_hooks);
    }
    if merged.get("tags_input").is_some_and(|v| !v.is_null()) && is_object_in_taxonomy(ctx, &val_str(&merged, "post_type"), "post_tag") {
        let names = post_term_names(ctx, &current, "post_tag")?;
        if merged["tags_input"] == json!(names) {
            merged.shift_remove("tags_input");
        }
    }
    wp_insert_post(ctx, &Value::Object(merged), fire_after_hooks)
}

/// `wp_transition_post_status( $new_status, $old_status, $post )`.
pub fn wp_transition_post_status(ctx: &Ctx, new_status: &str, old_status: &str, post: &Post) {
    let pv = post.to_value();
    do_action(ctx, "transition_post_status", &[json!(new_status), json!(old_status), pv.clone()]);
    let new_ok = get_post_status_object(ctx, new_status).is_some();
    let old_ok = get_post_status_object(ctx, old_status).is_some() || old_status == "new";
    if new_ok && old_ok {
        do_action(ctx, &format!("{old_status}_to_{new_status}"), std::slice::from_ref(&pv));
    }
    if new_ok && get_post_type_object(ctx, &post.post_type).is_some() {
        do_action(ctx, &format!("{new_status}_{}", post.post_type), &[json!(post.id), pv, json!(old_status)]);
    }
}

/// `wp_after_insert_post( $post, $update, $post_before )`.
pub fn wp_after_insert_post(ctx: &Ctx, post_id: u64, update: bool, post_before: Option<&Post>) -> RfResult<()> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(()) };
    let before = post_before.map(Post::to_value).unwrap_or(Value::Null);
    do_action(ctx, "wp_after_insert_post", &[json!(post.id), post.to_value(), json!(update), before]);
    Ok(())
}

/// `wp_publish_post( $post )`.
pub fn wp_publish_post(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(mut post) = get_post(ctx, post_id)? else { return Ok(()) };
    if post.post_status == "publish" {
        return Ok(());
    }
    let post_before = post.clone();
    if let Some(reg) = ctx.reg::<TaxonomyRegistry>() {
        for tax in get_object_taxonomies(ctx, &post.post_type) {
            let Some(t) = reg.taxonomies.get(&tax) else { continue };
            if tax != "category" && !truthy(&t.default_term) {
                continue;
            }
            if !super::terms_bridge::get_object_term_ids(ctx, post.id, &tax)?.is_empty() {
                continue;
            }
            let def = if tax == "category" {
                value_intval(&rf_core::options::get_option_or(ctx, "default_category", json!(0)))
            } else {
                value_intval(&rf_core::options::get_option_or(ctx, &format!("default_term_{tax}"), json!(0)))
            };
            if def == 0 {
                continue;
            }
            wp_set_post_terms(ctx, post.id, &json!([def]), &tax, false)?;
        }
    }
    ctx.db().update(&ctx.db().posts(), &[("post_status", DbValue::from("publish"))], &[("ID", DbValue::from(post.id))])?;
    clean_post_cache(ctx, post.id)?;
    let old = post.post_status.clone();
    post.post_status = "publish".into();
    wp_transition_post_status(ctx, "publish", &old, &post);
    let pv = post.to_value();
    do_action(ctx, &format!("edit_post_{}", post.post_type), &[json!(post.id), pv.clone()]);
    do_action(ctx, "edit_post", &[json!(post.id), pv.clone()]);
    do_action(ctx, &format!("save_post_{}", post.post_type), &[json!(post.id), pv.clone(), json!(true)]);
    do_action(ctx, "save_post", &[json!(post.id), pv.clone(), json!(true)]);
    do_action(ctx, "wp_insert_post", &[json!(post.id), pv, json!(true)]);
    wp_after_insert_post(ctx, post.id, true, Some(&post_before))
}

/// `check_and_publish_future_post( $post )`.
pub fn check_and_publish_future_post(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(()) };
    if post.post_status != "future" {
        return Ok(());
    }
    let time = strtotime_gmt(&post.post_date_gmt).unwrap_or(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    if time > now {
        super::cron::wp_clear_scheduled_hook(ctx, "publish_future_post", &json!([post.id]))?;
        super::cron::wp_schedule_single_event(ctx, time, "publish_future_post", json!([post.id]))?;
        return Ok(());
    }
    wp_publish_post(ctx, post.id)
}

/// `_transition_post_status( $new_status, $old_status, $post )` (default hook).
pub fn _transition_post_status(ctx: &Ctx, new_status: &str, old_status: &str, post: &Post) -> RfResult<()> {
    if old_status != "publish" && new_status == "publish" {
        let guid = get_post_field_str(ctx, "guid", post.id, "raw")?;
        if guid.is_empty()
            && let Some(p) = get_post(ctx, post.id)? {
                let link = get_permalink(ctx, &p)?;
                ctx.db().update(&ctx.db().posts(), &[("guid", DbValue::from(link.as_str()))], &[("ID", DbValue::from(post.id))])?;
            }
        do_action(ctx, "private_to_published", &[json!(post.id)]);
    }
    if new_status == "publish" || old_status == "publish" {
        let mut c = ctx.cache.borrow_mut();
        for tz in ["server", "gmt", "blog"] {
            c.delete(&format!("lastpostmodified:{tz}"), "timeinfo");
            c.delete(&format!("lastpostdate:{tz}"), "timeinfo");
            c.delete(&format!("lastpostdate:{tz}:{}", post.post_type), "timeinfo");
        }
    }
    if new_status != old_status {
        let k1 = super::counts::_count_posts_cache_key(ctx, &post.post_type, "");
        let k2 = super::counts::_count_posts_cache_key(ctx, &post.post_type, "readable");
        let mut c = ctx.cache.borrow_mut();
        c.delete(&k1, "counts");
        c.delete(&k2, "counts");
    }
    super::cron::wp_clear_scheduled_hook(ctx, "publish_future_post", &json!([post.id]))?;
    Ok(())
}

/// `_future_post_hook( $deprecated, $post )` — schedules `publish_future_post`.
pub fn _future_post_hook(ctx: &Ctx, post_id: u64) {
    let r = (|| -> RfResult<()> {
        let Some(post) = get_post(ctx, post_id)? else { return Ok(()) };
        super::cron::wp_clear_scheduled_hook(ctx, "publish_future_post", &json!([post.id]))?;
        let ts = strtotime_gmt(&get_gmt_from_date(ctx, &post.post_date)).unwrap_or(0);
        super::cron::wp_schedule_single_event(ctx, ts, "publish_future_post", json!([post.id]))?;
        Ok(())
    })();
    if let Err(e) = r {
        tracing::error!("_future_post_hook: {e}");
    }
}

/// `_publish_post_hook( $post_id )`.
pub fn _publish_post_hook(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    // `defined( 'XMLRPC_REQUEST' )`: `Ctx::defined` covers the request flag
    // (`ReqEnv::xmlrpc_request`), `ctx.define()` and wp-config.php constants.
    if ctx.defined("XMLRPC_REQUEST") {
        do_action(ctx, "xmlrpc_publish_post", &[json!(post_id)]);
    }
    if ctx.defined("WP_IMPORTING") {
        return Ok(());
    }
    if rf_core::options::get_option_bool(ctx, "default_pingback_flag") {
        add_post_meta(ctx, post_id, "_pingme", json!("1"), true)?;
    }
    add_post_meta(ctx, post_id, "_encloseme", json!("1"), true)?;
    if get_to_ping(ctx, post_id)?.is_some_and(|v| !v.is_empty()) {
        add_post_meta(ctx, post_id, "_trackbackme", json!("1"), false)?;
    }
    if rf_core::cron::wp_next_scheduled(ctx, "do_pings", &json!([]))?.is_none() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        rf_core::cron::wp_schedule_single_event(ctx, &json!(now), "do_pings", &json!([]), false)?;
    }
    Ok(())
}

/// `_update_term_count_on_transition_post_status()`.
pub fn _update_term_count_on_transition_post_status(ctx: &Ctx, new: &str, old: &str, post: &Post) -> RfResult<()> {
    if new == old {
        return Ok(());
    }
    for tax in get_object_taxonomies(ctx, &post.post_type) {
        let counted = apply_filters(ctx, "update_post_term_count_statuses", json!(["publish"]), &[json!(tax)]);
        let counted: Vec<String> = counted.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
        let o = counted.iter().any(|s| s == old);
        let n = counted.iter().any(|s| s == new);
        if o == n {
            continue;
        }
        let tt_ids = super::terms_bridge::get_object_tt_ids(ctx, post.id, &tax)?;
        super::terms_bridge::update_term_count(ctx, &tt_ids, &tax)?;
    }
    Ok(())
}

/// `wp_check_for_changed_slugs( $post_id, $post, $post_before )`.
pub fn wp_check_for_changed_slugs(ctx: &Ctx, post_id: u64, post: &Post, before: &Post) -> RfResult<()> {
    if post.post_name == before.post_name {
        return Ok(());
    }
    if !(post.post_status == "publish" || (post.post_type == "attachment" && post.post_status == "inherit"))
        || is_post_type_hierarchical(ctx, &post.post_type)
    {
        return Ok(());
    }
    let old: Vec<String> = get_post_meta(ctx, post_id, "_wp_old_slug", false)?
        .as_array()
        .map(|a| a.iter().map(to_php_string).collect())
        .unwrap_or_default();
    if !before.post_name.is_empty() && !old.contains(&before.post_name) {
        add_post_meta(ctx, post_id, "_wp_old_slug", json!(before.post_name), false)?;
    }
    if old.contains(&post.post_name) {
        delete_post_meta(ctx, post_id, "_wp_old_slug", &json!(post.post_name))?;
    }
    Ok(())
}

/// `wp_check_for_changed_dates( $post_id, $post, $post_before )`.
pub fn wp_check_for_changed_dates(ctx: &Ctx, post_id: u64, post: &Post, before: &Post) -> RfResult<()> {
    let d = |s: &str| super::time::parse_mysql_date(s).map(|n| n.format("%Y-%m-%d").to_string()).unwrap_or_default();
    let previous = d(&before.post_date);
    let new = d(&post.post_date);
    if new == previous {
        return Ok(());
    }
    if !(post.post_status == "publish" || (post.post_type == "attachment" && post.post_status == "inherit"))
        || is_post_type_hierarchical(ctx, &post.post_type)
    {
        return Ok(());
    }
    let old: Vec<String> = get_post_meta(ctx, post_id, "_wp_old_date", false)?
        .as_array()
        .map(|a| a.iter().map(to_php_string).collect())
        .unwrap_or_default();
    if !previous.is_empty() && !old.contains(&previous) {
        add_post_meta(ctx, post_id, "_wp_old_date", json!(previous), false)?;
    }
    if old.contains(&new) {
        delete_post_meta(ctx, post_id, "_wp_old_date", &json!(new))?;
    }
    Ok(())
}

fn find_loop_tortoise_hare(
    ctx: &Ctx,
    start: u64,
    override_: &[(u64, u64)],
    return_loop: bool,
) -> RfResult<(Option<u64>, Vec<u64>)> {
    let next = |id: u64| -> RfResult<u64> {
        if let Some((_, p)) = override_.iter().find(|(k, _)| *k == id) {
            return Ok(*p);
        }
        Ok(super::wp_get_post_parent_id(ctx, id)?.unwrap_or(0))
    };
    let mut tortoise = start;
    let mut hare = start;
    let mut ret: Vec<u64> = Vec::new();
    let mut steps = 0;
    while tortoise != 0 {
        let evanescent = next(hare)?;
        if evanescent == 0 {
            break;
        }
        hare = next(evanescent)?;
        if hare == 0 {
            break;
        }
        if return_loop {
            for x in [tortoise, evanescent, hare] {
                if !ret.contains(&x) {
                    ret.push(x);
                }
            }
        }
        if tortoise == evanescent || tortoise == hare {
            return Ok((Some(tortoise), ret));
        }
        tortoise = next(tortoise)?;
        steps += 1;
        if steps > 100_000 {
            break;
        }
    }
    Ok((None, ret))
}

/// `wp_find_hierarchy_loop( 'wp_get_post_parent_id', $start, $start_parent )` — loop members.
pub fn wp_find_post_hierarchy_loop(ctx: &Ctx, start: u64, start_parent: u64) -> RfResult<Vec<u64>> {
    let ov = [(start, start_parent)];
    let (member, _) = find_loop_tortoise_hare(ctx, start, &ov, false)?;
    let Some(m) = member else { return Ok(Vec::new()) };
    Ok(find_loop_tortoise_hare(ctx, m, &ov, true)?.1)
}

/// `wp_check_post_hierarchy_for_loops( $post_parent, $post_id )`.
pub fn wp_check_post_hierarchy_for_loops(ctx: &Ctx, post_parent: u64, post_id: u64) -> RfResult<u64> {
    if post_parent == 0 {
        return Ok(0);
    }
    if post_id == 0 {
        return Ok(post_parent);
    }
    if post_parent == post_id {
        return Ok(0);
    }
    let lp = wp_find_post_hierarchy_loop(ctx, post_id, post_parent)?;
    if lp.is_empty() {
        return Ok(post_parent);
    }
    if lp.contains(&post_id) {
        return Ok(0);
    }
    for m in lp {
        let _ = wp_update_post(ctx, &json!({"ID": m, "post_parent": 0}), true)?;
    }
    Ok(post_parent)
}

// ---------------------------------------------------------------------------------------
// Terms (post.php wrappers)
// ---------------------------------------------------------------------------------------

/// `wp_set_post_terms( $post_id, $terms, $taxonomy, $append )`. `terms`: array of ids /
/// names, or a comma separated string. Returns the term_taxonomy ids (an empty list is
/// PHP's falsy `array()` / `false`).
pub fn wp_set_post_terms(ctx: &Ctx, post_id: u64, terms: &Value, taxonomy: &str, append: bool) -> RfResult<Vec<u64>> {
    if post_id == 0 {
        return Ok(Vec::new());
    }
    let mut list: Vec<Value> = match terms {
        Value::Null | Value::Bool(false) => Vec::new(),
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        Value::String(s) if s.is_empty() => Vec::new(),
        other => {
            let s = to_php_string(other);
            s.trim_matches(|c| " \n\t\r\0\x0B,".contains(c)).split(',').map(|p| json!(p)).collect()
        }
    };
    let hierarchical = ctx
        .reg::<TaxonomyRegistry>()
        .and_then(|r| r.taxonomies.get(taxonomy))
        .is_some_and(|t| t.hierarchical);
    if hierarchical {
        let mut ids: Vec<i64> = Vec::new();
        for v in &list {
            let n = value_intval(v);
            if !ids.contains(&n) {
                ids.push(n);
            }
        }
        list = ids.into_iter().map(|i| json!(i)).collect();
    }
    super::terms_bridge::set_object_terms(ctx, post_id, &list, taxonomy, append)
}

/// `wp_set_post_tags( $post_id, $tags, $append )` — term_taxonomy ids.
pub fn wp_set_post_tags(ctx: &Ctx, post_id: u64, tags: &Value, append: bool) -> RfResult<Vec<u64>> {
    wp_set_post_terms(ctx, post_id, tags, "post_tag", append)
}

/// `wp_add_post_tags( $post_id, $tags )` — term_taxonomy ids.
pub fn wp_add_post_tags(ctx: &Ctx, post_id: u64, tags: &Value) -> RfResult<Vec<u64>> {
    wp_set_post_tags(ctx, post_id, tags, true)
}

/// `wp_set_post_categories( $post_id, $post_categories, $append )` — the truthiness of
/// the PHP return value (`true` for the single-empty-string early return, otherwise
/// whether any term_taxonomy id was set).
pub fn wp_set_post_categories(ctx: &Ctx, post_id: u64, cats: &Value, append: bool) -> RfResult<bool> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    let status = get_post_status_of(ctx, &post)?;
    let mut cats: Vec<Value> = match cats {
        Value::Array(a) => a.clone(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    };
    let mut append = append;
    if cats.is_empty() {
        let types = apply_filters(ctx, "default_category_post_types", json!([]), &[]);
        let mut types: Vec<String> = types.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
        types.push("post".into());
        if types.contains(&post.post_type) && is_object_in_taxonomy(ctx, &post.post_type, "category") && status != "auto-draft" {
            cats = vec![rf_core::options::get_option(ctx, "default_category")];
            append = false;
        }
    } else if cats.len() == 1 && cats[0] == json!("") {
        return Ok(true);
    }
    Ok(!wp_set_post_terms(ctx, post_id, &Value::Array(cats), "category", append)?.is_empty())
}

// ---------------------------------------------------------------------------------------
// Pings
// ---------------------------------------------------------------------------------------

fn split_ws(s: &str) -> Vec<String> {
    s.split(|c: char| c.is_whitespace()).map(str::to_string).collect()
}

/// `add_ping( $post, $uri )`.
pub fn add_ping(ctx: &Ctx, post_id: u64, uris: &[&str]) -> RfResult<bool> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    let mut pung = split_ws(post.pinged.trim());
    pung.extend(uris.iter().map(|s| s.to_string()));
    let new = apply_filters_str(ctx, "add_ping", pung.join("\n"), &[]);
    let n = ctx.db().update(&ctx.db().posts(), &[("pinged", DbValue::from(new.as_str()))], &[("ID", DbValue::from(post.id))])?;
    clean_post_cache(ctx, post.id)?;
    Ok(n > 0)
}

/// `get_pung( $post )`.
pub fn get_pung(ctx: &Ctx, post_id: u64) -> RfResult<Option<Vec<String>>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    let pung = split_ws(post.pinged.trim());
    if !has_filter(ctx, "get_pung") {
        return Ok(Some(pung));
    }
    let v = apply_filters(ctx, "get_pung", json!(pung), &[]);
    Ok(Some(v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default()))
}

/// `get_to_ping( $post )`.
pub fn get_to_ping(ctx: &Ctx, post_id: u64) -> RfResult<Option<Vec<String>>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    let s = sanitize_trackback_urls(ctx, &post.to_ping);
    let list: Vec<String> = s.split(|c: char| c.is_whitespace()).filter(|x| !x.is_empty()).map(str::to_string).collect();
    if !has_filter(ctx, "get_to_ping") {
        return Ok(Some(list));
    }
    let v = apply_filters(ctx, "get_to_ping", json!(list), &[]);
    Ok(Some(v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default()))
}

/// `get_enclosed( $post_id )`.
pub fn get_enclosed(ctx: &Ctx, post_id: u64) -> RfResult<Vec<String>> {
    let custom = crate::meta::get_post_custom(ctx, post_id)?;
    let mut pung = Vec::new();
    if let Some(Value::Array(vals)) = custom.get("enclosure") {
        for enc in vals {
            let s = to_php_string(enc);
            pung.push(s.split('\n').next().unwrap_or("").trim().to_string());
        }
    }
    let v = apply_filters(ctx, "get_enclosed", json!(pung), &[json!(post_id)]);
    Ok(v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default())
}

/// `sanitize_post_field( 'post_type', ... 'db' )` convenience used by callers.
pub fn sanitize_post_type_db(ctx: &Ctx, post_type: &str, post_id: u64) -> String {
    to_php_string(&sanitize_post_field(ctx, "post_type", json!(post_type), post_id, "db"))
}
