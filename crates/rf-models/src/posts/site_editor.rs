//! Post hooks of the Site Editor data types (registered in default-filters.php):
//! `wp_filter_wp_template_unique_post_slug()` and
//! `wp_set_unique_slug_on_create_template_part()` (block-template-utils.php /
//! theme-templates.php), and the font library clean-up hooks `_wp_after_delete_font_family()`
//! and `_wp_before_delete_font_face()` with `wp_font_dir()` / `wp_get_font_dir()` (fonts.php).

use super::insert::{_truncate_post_slug, wp_set_post_terms, wp_update_post};
use super::{get_post, query::get_children};
use crate::attachments::{UploadDir, wp_delete_file, wp_upload_dir};
use crate::meta::get_post_meta;
use crate::post_types::{get_post_stati, get_post_type_object};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, RfResult, Value, json};

/// `get_stylesheet()`: the `stylesheet` option through the `stylesheet` filter.
pub fn get_stylesheet(ctx: &Ctx) -> String {
    let s = rf_core::options::get_option_str(ctx, "stylesheet");
    apply_filters_str(ctx, "stylesheet", s, &[])
}

/// PHP `uniqid()`: 8 hex digits of seconds + 5 of microseconds.
fn uniqid() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:08x}{:05x}", now.as_secs(), now.subsec_micros())
}

/// Names of the `wp_theme` terms of a post (`get_the_terms( $post_id, 'wp_theme' )`, name ASC).
fn wp_theme_term_names(ctx: &Ctx, post_id: u64) -> RfResult<Vec<String>> {
    let db = ctx.db();
    let sql = format!(
        "SELECT t.name FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id INNER JOIN {} AS tr ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy = 'wp_theme' AND tr.object_id = ? ORDER BY t.name ASC",
        db.terms(),
        db.term_taxonomy(),
        db.term_relationships()
    );
    db.get_col(&sql, (post_id,))
}

/// The post-status clause `WP_Query` builds when no `post_status` is given (front end):
/// public statuses, plus private ones the current user may read.
fn default_status_where(ctx: &Ctx, post_type: &str) -> String {
    let posts = ctx.db().posts();
    let mut parts = vec![format!("{posts}.post_status = 'publish'")];
    for st in get_post_stati(ctx, &json!({"public": true}), "and") {
        if st != "publish" {
            parts.push(format!("{posts}.post_status = '{st}'"));
        }
    }
    let uid = ctx.current_user_id();
    if uid > 0 {
        let cap = get_post_type_object(ctx, post_type)
            .map(|p| p.cap_of("read_private_posts").to_string())
            .unwrap_or_else(|| "read_private_posts".into());
        let can = crate::capabilities::current_user_can(ctx, &cap, &[]);
        for st in get_post_stati(ctx, &json!({"private": true}), "and") {
            parts.push(if can {
                format!("{posts}.post_status = '{st}'")
            } else {
                format!("{posts}.post_author = {uid} AND {posts}.post_status = '{st}'")
            });
        }
    }
    format!("({})", parts.join(" OR "))
}

/// Whether another `post_type` post of the theme uses `slug` (the `WP_Query` of
/// `wp_filter_wp_template_unique_post_slug()`).
fn template_slug_taken(ctx: &Ctx, slug: &str, post_id: u64, post_type: &str, theme: &str) -> RfResult<bool> {
    let db = ctx.db();
    let posts = db.posts();
    let sql = format!(
        "SELECT {posts}.ID FROM {posts} INNER JOIN {tr} AS tr ON {posts}.ID = tr.object_id INNER JOIN {tt} AS tt ON tt.term_taxonomy_id = tr.term_taxonomy_id INNER JOIN {t} AS t ON t.term_id = tt.term_id WHERE tt.taxonomy = 'wp_theme' AND t.name = ? AND {posts}.post_name = ? AND {posts}.post_type = ? AND {posts}.ID <> ? AND {} LIMIT 1",
        default_status_where(ctx, post_type),
        tr = db.term_relationships(),
        tt = db.term_taxonomy(),
        t = db.terms(),
    );
    Ok(db.get_var(&sql, (theme, slug, post_type, post_id))?.is_some())
}

/// `wp_filter_wp_template_unique_post_slug( $override_slug, $slug, $post_id, $post_status, $post_type )`
/// — template (part) slugs must be unique within a theme.
pub fn wp_filter_wp_template_unique_post_slug(
    ctx: &Ctx,
    override_slug: Value,
    slug: &str,
    post_id: u64,
    post_type: &str,
) -> RfResult<Value> {
    if post_type != "wp_template" && post_type != "wp_template_part" {
        return Ok(override_slug);
    }
    let mut over = if rf_core::php::truthy(&override_slug) { to_php_string(&override_slug) } else { slug.to_string() };
    let mut theme = get_stylesheet(ctx);
    if let Some(first) = wp_theme_term_names(ctx, post_id)?.into_iter().next() {
        theme = first;
    }
    if template_slug_taken(ctx, &over, post_id, post_type, &theme)? {
        let mut suffix = 2u64;
        loop {
            let alt = format!("{}-{suffix}", _truncate_post_slug(&over, 200 - (suffix.to_string().len() + 1)));
            suffix += 1;
            if !template_slug_taken(ctx, &alt, post_id, post_type, &theme)? {
                over = alt;
                break;
            }
        }
    }
    Ok(json!(over))
}

/// `wp_set_unique_slug_on_create_template_part( $post_id )` (on `save_post_wp_template_part`).
pub fn wp_set_unique_slug_on_create_template_part(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(()) };
    if post.post_status != "auto-draft" {
        return Ok(());
    }
    if post.post_name.is_empty() {
        let _ = wp_update_post(ctx, &json!({"ID": post_id, "post_name": format!("custom_slug_{}", uniqid())}), true)?;
    }
    if wp_theme_term_names(ctx, post_id)?.is_empty() {
        wp_set_post_terms(ctx, post_id, &json!(get_stylesheet(ctx)), "wp_theme", false)?;
    }
    Ok(())
}

/// `_wp_filter_font_directory()` applied to an upload dir (then the `font_dir` filter).
fn filter_font_directory(ctx: &Ctx, up: UploadDir) -> UploadDir {
    let base = up.basedir.trim_end_matches(['/', '\\']).to_string();
    let baseurl = up.baseurl.trim_end_matches(['/', '\\']).to_string();
    let dir = UploadDir {
        path: format!("{base}/fonts"),
        url: format!("{baseurl}/fonts"),
        subdir: String::new(),
        basedir: format!("{base}/fonts"),
        baseurl: format!("{baseurl}/fonts"),
        error: None,
    };
    UploadDir::from_value(&apply_filters(ctx, "font_dir", dir.to_value(), &[]))
}

/// `wp_font_dir( $create_dir )`: the uploads directory moved to `/fonts`.
pub fn wp_font_dir(ctx: &Ctx, create_dir: bool) -> UploadDir {
    let up = filter_font_directory(ctx, wp_upload_dir(ctx, None, false));
    if create_dir && std::fs::create_dir_all(&up.path).is_err() {
        let mut up = up;
        up.error = Some(format!(
            "Unable to create directory {}. Is its parent directory writable by the server?",
            super::formatting::htmlspecialchars(&up.path)
        ));
        return up;
    }
    up
}

/// `wp_get_font_dir()`.
pub fn wp_get_font_dir(ctx: &Ctx) -> UploadDir {
    wp_font_dir(ctx, false)
}

/// `_wp_after_delete_font_family( $post_id, $post )`: deletes the family's font faces.
pub fn _wp_after_delete_font_family(ctx: &Ctx, post_id: u64, post_type: &str) -> RfResult<()> {
    if post_type != "wp_font_family" {
        return Ok(());
    }
    let faces = get_children(ctx, &json!({"post_parent": post_id, "post_type": "wp_font_face"}))?;
    for id in faces.keys() {
        super::delete::wp_delete_post(ctx, *id, true)?;
    }
    Ok(())
}

/// `_wp_before_delete_font_face( $post_id, $post )`: deletes the face's font files.
pub fn _wp_before_delete_font_face(ctx: &Ctx, post_id: u64, post_type: &str) -> RfResult<()> {
    if post_type != "wp_font_face" {
        return Ok(());
    }
    let files = get_post_meta(ctx, post_id, "_wp_font_face_file", false)?;
    let dir = wp_get_font_dir(ctx).basedir;
    let dir = dir.trim_end_matches(['/', '\\']);
    if let Value::Array(files) = files {
        for f in files {
            wp_delete_file(ctx, &format!("{dir}/{}", to_php_string(&f)));
        }
    }
    Ok(())
}

fn log_err<T>(what: &str, r: RfResult<T>) {
    if let Err(e) = r {
        tracing::error!("{what}: {e}");
    }
}

fn arg_id(args: &[Value], i: usize) -> u64 {
    args.get(i).map(rf_core::php::absint).unwrap_or(0)
}

fn arg_type(args: &[Value], i: usize) -> String {
    args.get(i).and_then(|p| p.get("post_type")).map(to_php_string).unwrap_or_default()
}

/// default-filters.php registrations for the hooks above.
pub(crate) fn register_default_hooks(b: &mut AppBuilder) {
    let h = &mut b.hooks;
    h.add_filter("pre_wp_unique_post_slug", "wp_filter_wp_template_unique_post_slug", 10, |ctx, v, args| {
        let slug = args.first().map(to_php_string).unwrap_or_default();
        let post_id = arg_id(args, 1);
        let post_type = args.get(3).map(to_php_string).unwrap_or_default();
        match wp_filter_wp_template_unique_post_slug(ctx, v.clone(), &slug, post_id, &post_type) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!("wp_filter_wp_template_unique_post_slug: {e}");
                v
            }
        }
    });
    h.add_action("save_post_wp_template_part", "wp_set_unique_slug_on_create_template_part", 10, |ctx, args| {
        log_err("wp_set_unique_slug_on_create_template_part", wp_set_unique_slug_on_create_template_part(ctx, arg_id(args, 0)));
    });
    h.add_action("deleted_post", "_wp_after_delete_font_family", 10, |ctx, args| {
        log_err("_wp_after_delete_font_family", _wp_after_delete_font_family(ctx, arg_id(args, 0), &arg_type(args, 1)));
    });
    h.add_action("before_delete_post", "_wp_before_delete_font_face", 10, |ctx, args| {
        log_err("_wp_before_delete_font_face", _wp_before_delete_font_face(ctx, arg_id(args, 0), &arg_type(args, 1)));
    });
}
