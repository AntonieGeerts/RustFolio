//! Smaller post helpers other crates asked for: `get_page_template_slug()`
//! (post-template.php), `wp_check_post_lock()` and `get_default_post_to_edit()`
//! (wp-admin/includes/post.php), `wp_queue_posts_for_term_meta_lazyload()` (post.php) and
//! `update_menu_item_cache()` (nav-menu.php).

use super::insert::{get_default_comment_status, wp_after_insert_post, wp_insert_post};
use super::{get_object_taxonomies, get_post, get_post_or_global};
use crate::meta::get_post_meta;
use crate::post_types::post_type_supports;
use crate::types::Post;
use rf_core::hooks::{apply_filters, apply_filters_i64};
use rf_core::options::get_option;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};

/// `get_page_template_slug( $post )` — `None` for a missing post (PHP `false`), `""` for
/// the default template. `post_id = 0` means the global `$post`.
pub fn get_page_template_slug(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    let Some(post) = get_post_or_global(ctx, post_id)? else { return Ok(None) };
    let template = get_post_meta(ctx, post.id, "_wp_page_template", true)?;
    if !truthy(&template) || to_php_string(&template) == "default" {
        return Ok(Some(String::new()));
    }
    Ok(Some(to_php_string(&template)))
}

/// `wp_check_post_lock( $post )` — the id of the user editing the post, or `None` (PHP
/// `false`) when it is not locked by someone else.
pub fn wp_check_post_lock(ctx: &Ctx, post_id: u64) -> RfResult<Option<u64>> {
    let Some(post) = get_post_or_global(ctx, post_id)? else { return Ok(None) };
    let lock = to_php_string(&get_post_meta(ctx, post.id, "_edit_lock", true)?);
    if lock.is_empty() || lock == "0" {
        return Ok(None);
    }
    let mut parts = lock.split(':');
    let time = parts.next().unwrap_or("").to_string();
    let user = match parts.next() {
        Some(u) => rf_core::php::intval(u),
        None => value_intval(&get_post_meta(ctx, post.id, "_edit_last", true)?),
    };
    if user <= 0 || crate::users::get_userdata(ctx, user as u64)?.is_none() {
        return Ok(None);
    }
    let window = apply_filters_i64(ctx, "wp_check_post_lock_window", 150, &[]);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    // `$time && $time > time() - $time_window` (PHP compares the numeric string).
    let t = rf_core::php::floatval(&time);
    if !time.is_empty() && time != "0" && t > (now - window) as f64 && ctx.current_user_id() != user as u64 {
        return Ok(Some(user as u64));
    }
    Ok(None)
}

/// The result of [`get_default_post_to_edit`]: the post plus the dynamic properties PHP
/// sets on the in-memory default post (`post_pingback`, `post_category`, `page_template`;
/// empty when the post was created in the database).
#[derive(Debug, Clone, Default)]
pub struct DefaultPostToEdit {
    pub post: Post,
    pub extra: Map<String, Value>,
}

/// `get_default_post_to_edit( $post_type, $create_in_db )`.
///
/// With `create_in_db`, an `auto-draft` is inserted (title `Auto Draft` when the type
/// supports titles), the default post format is applied, `wp_after_insert_post` fires and
/// the daily `wp_scheduled_auto_draft_delete` event is scheduled. PHP `wp_die()`s when the
/// insert fails; this returns the `WP_Error` instead.
pub fn get_default_post_to_edit(ctx: &Ctx, post_type: &str, create_in_db: bool) -> RfResult<Result<DefaultPostToEdit, WpError>> {
    let req = |k: &str| -> String {
        match ctx.req.param_value(k) {
            Some(v) if truthy(v) => crate::users::util::esc_html(ctx, &to_php_string(v)),
            _ => String::new(),
        }
    };
    let post_title = req("post_title");
    let post_content = req("content");
    let post_excerpt = req("excerpt");
    let mut out = DefaultPostToEdit::default();
    if create_in_db {
        let title = if post_type_supports(ctx, post_type, "title") {
            rf_core::l10n::__(ctx, "Auto Draft", "default")
        } else {
            String::new()
        };
        let id = match wp_insert_post(
            ctx,
            &json!({"post_title": title, "post_type": post_type, "post_status": "auto-draft"}),
            false,
        )? {
            Ok(id) => id,
            Err(e) => return Ok(Err(e)),
        };
        let Some(post) = get_post(ctx, id)? else {
            return Ok(Err(WpError::new("invalid_post", "Invalid post ID.")));
        };
        let default_format = get_option(ctx, "default_post_format");
        if super::insert::current_theme_supports(ctx, "post-formats", &[])
            && post_type_supports(ctx, &post.post_type, "post-formats")
            && truthy(&default_format)
        {
            let _ = super::formats::set_post_format(ctx, post.id, &to_php_string(&default_format))?;
        }
        wp_after_insert_post(ctx, post.id, false, None)?;
        if rf_core::cron::wp_next_scheduled(ctx, "wp_scheduled_auto_draft_delete", &json!([]))?.is_none() {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            rf_core::cron::wp_schedule_event(ctx, &json!(now), "daily", "wp_scheduled_auto_draft_delete", &json!([]), false)?;
        }
        out.post = get_post(ctx, id)?.unwrap_or(post);
    } else {
        out.post = Post {
            id: 0,
            post_type: post_type.to_string(),
            post_status: "draft".into(),
            comment_status: get_default_comment_status(ctx, post_type, "comment"),
            ping_status: get_default_comment_status(ctx, post_type, "pingback"),
            // `new WP_Post( $stdclass )`: `$filter` stays null (see `DefaultPostToEdit::to_value`).
            filter: String::new(),
            ..Default::default()
        };
        out.extra.insert("post_pingback".into(), get_option(ctx, "default_pingback_flag"));
        out.extra.insert("post_category".into(), get_option(ctx, "default_category"));
        out.extra.insert("page_template".into(), json!("default"));
    }
    let pv = default_post_value(&out);
    out.post.post_content = to_php_string(&apply_filters(ctx, "default_content", json!(post_content), &[pv]));
    let pv = default_post_value(&out);
    out.post.post_title = to_php_string(&apply_filters(ctx, "default_title", json!(post_title), &[pv]));
    let pv = default_post_value(&out);
    out.post.post_excerpt = to_php_string(&apply_filters(ctx, "default_excerpt", json!(post_excerpt), &[pv]));
    Ok(Ok(out))
}

impl DefaultPostToEdit {
    /// The `WP_Post` PHP returns: the post's properties plus, for the in-memory post,
    /// `post_author = ''`, `filter = null` and the dynamic `post_pingback` /
    /// `post_category` / `page_template`.
    pub fn to_value(&self) -> Value {
        default_post_value(self)
    }
}

/// The default post as the PHP object passed to the `default_*` filters.
fn default_post_value(d: &DefaultPostToEdit) -> Value {
    let mut v = d.post.to_value();
    if let Some(m) = v.as_object_mut().filter(|_| d.post.id == 0) {
        m.insert("post_author".into(), json!(""));
        if d.post.filter.is_empty() {
            m.insert("filter".into(), Value::Null);
        }
        for (k, x) in &d.extra {
            m.insert(k.clone(), x.clone());
        }
    }
    v
}

/// `wp_queue_posts_for_term_meta_lazyload( $posts )`: queue the meta of every term already
/// cached for these posts' relationships.
pub fn wp_queue_posts_for_term_meta_lazyload(ctx: &Ctx, posts: &[Post]) {
    let mut type_taxes: indexmap::IndexMap<String, Vec<String>> = indexmap::IndexMap::new();
    let mut prime: indexmap::IndexMap<String, Vec<u64>> = indexmap::IndexMap::new();
    for p in posts {
        let taxes = type_taxes.entry(p.post_type.clone()).or_insert_with(|| get_object_taxonomies(ctx, &p.post_type)).clone();
        for t in taxes {
            prime.entry(t).or_default().push(p.id);
        }
    }
    let mut term_ids: Vec<u64> = Vec::new();
    for (tax, ids) in &prime {
        let group = format!("{tax}_relationships");
        for id in ids {
            let cached = ctx.cache.borrow_mut().get(&id.to_string(), &group);
            let Some(v) = cached.filter(truthy) else { continue };
            let list: Vec<Value> = match v {
                Value::Array(a) => a,
                Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
                _ => continue,
            };
            for t in list {
                let tid = match &t {
                    Value::Object(m) => m.get("term_id").map(value_intval),
                    other if rf_core::php::is_numeric(&to_php_string(other)) => Some(value_intval(other)),
                    _ => None,
                };
                if let Some(tid) = tid.filter(|t| *t > 0 && !term_ids.contains(&(*t as u64))) {
                    term_ids.push(tid as u64);
                }
            }
        }
    }
    crate::terms::wp_lazyload_term_meta(ctx, &term_ids);
}

/// `update_menu_item_cache( $menu_items )`: prime the caches of the posts and terms that
/// `nav_menu_item` posts point to.
pub fn update_menu_item_cache(ctx: &Ctx, menu_items: &[Post]) -> RfResult<()> {
    let mut post_ids: Vec<u64> = Vec::new();
    let mut term_ids: Vec<u64> = Vec::new();
    for item in menu_items {
        if item.post_type != "nav_menu_item" {
            continue;
        }
        let object_id = value_intval(&get_post_meta(ctx, item.id, "_menu_item_object_id", true)?);
        let ty = to_php_string(&get_post_meta(ctx, item.id, "_menu_item_type", true)?);
        if ty == "post_type" {
            post_ids.push(object_id.max(0) as u64);
        } else if ty == "taxonomy" {
            term_ids.push(object_id.max(0) as u64);
        }
    }
    if !post_ids.is_empty() {
        super::_prime_post_caches(ctx, &post_ids, false)?;
    }
    if !term_ids.is_empty() {
        crate::terms::_prime_term_caches(ctx, &term_ids, true)?;
    }
    Ok(())
}
