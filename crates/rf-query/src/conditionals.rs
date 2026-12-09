//! wp-includes/query.php: the conditional tags, `get_query_var()` / `set_query_var()`,
//! `query_posts()`, `wp_reset_query()` / `wp_reset_postdata()`, the global loop functions
//! and `wp_old_slug_redirect()`.
//!
//! Conditional tags take their optional argument as a PHP value: pass `&Value::Null` (or
//! [`NO_ARG`]) for "no argument", a scalar, or a list.

use crate::query::{PostsResult, QueriedObject, WpQuery};
use crate::state::{main_query, set_wp_query, the_main_query};
use crate::util::{arr, vs};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{intval, truthy, value_intval};
use rf_core::{Ctx, RfResult, Value, json};
use rf_models::users::util::{wp_cache_get_salted, wp_cache_set_salted};

/// "No argument" for the conditional tags.
pub const NO_ARG: &Value = &Value::Null;

/// `get_query_var( $query_var, $default_value )`.
pub fn get_query_var(ctx: &Ctx, var: &str, default: Value) -> Value {
    main_query(ctx).get(var, default)
}

/// `get_query_var()` as a string (default `''`).
pub fn get_query_var_str(ctx: &Ctx, var: &str) -> String {
    vs(&get_query_var(ctx, var, json!("")))
}

/// `set_query_var( $query_var, $value )`.
pub fn set_query_var(ctx: &Ctx, var: &str, value: Value) {
    main_query(ctx).set(var, value);
}

/// `get_queried_object()`.
pub fn get_queried_object(ctx: &Ctx) -> Option<QueriedObject> {
    main_query(ctx).get_queried_object(ctx)
}

/// `get_queried_object_id()`.
pub fn get_queried_object_id(ctx: &Ctx) -> i64 {
    main_query(ctx).get_queried_object_id(ctx)
}

/// `query_posts( $query )`: replaces `$wp_query` with a new query.
pub fn query_posts(ctx: &Ctx, query: &Value) -> RfResult<PostsResult> {
    let q = WpQuery::empty();
    set_wp_query(ctx, q.clone());
    q.query(ctx, query)
}

/// `wp_reset_query()`.
pub fn wp_reset_query(ctx: &Ctx) {
    set_wp_query(ctx, the_main_query(ctx));
    wp_reset_postdata(ctx);
}

/// `wp_reset_postdata()`.
pub fn wp_reset_postdata(ctx: &Ctx) {
    main_query(ctx).reset_postdata(ctx);
}

pub fn is_archive(ctx: &Ctx) -> bool {
    main_query(ctx).is_archive()
}
pub fn is_post_type_archive(ctx: &Ctx, post_types: &Value) -> bool {
    main_query(ctx).is_post_type_archive(ctx, post_types)
}
pub fn is_attachment(ctx: &Ctx, attachment: &Value) -> bool {
    main_query(ctx).is_attachment(ctx, attachment)
}
pub fn is_author(ctx: &Ctx, author: &Value) -> bool {
    main_query(ctx).is_author(ctx, author)
}
pub fn is_category(ctx: &Ctx, category: &Value) -> bool {
    main_query(ctx).is_category(ctx, category)
}
pub fn is_tag(ctx: &Ctx, tag: &Value) -> bool {
    main_query(ctx).is_tag(ctx, tag)
}
pub fn is_tax(ctx: &Ctx, taxonomy: &Value, term: &Value) -> bool {
    main_query(ctx).is_tax(ctx, taxonomy, term)
}
pub fn is_date(ctx: &Ctx) -> bool {
    main_query(ctx).is_date()
}
pub fn is_day(ctx: &Ctx) -> bool {
    main_query(ctx).is_day()
}
pub fn is_feed(ctx: &Ctx, feeds: &Value) -> bool {
    main_query(ctx).is_feed(ctx, feeds)
}
pub fn is_comment_feed(ctx: &Ctx) -> bool {
    main_query(ctx).is_comment_feed()
}
pub fn is_front_page(ctx: &Ctx) -> bool {
    main_query(ctx).is_front_page(ctx)
}
pub fn is_home(ctx: &Ctx) -> bool {
    main_query(ctx).is_home()
}
pub fn is_privacy_policy(ctx: &Ctx) -> bool {
    main_query(ctx).is_privacy_policy(ctx)
}
pub fn is_month(ctx: &Ctx) -> bool {
    main_query(ctx).is_month()
}
pub fn is_page(ctx: &Ctx, page: &Value) -> bool {
    main_query(ctx).is_page(ctx, page)
}
pub fn is_paged(ctx: &Ctx) -> bool {
    main_query(ctx).is_paged()
}
pub fn is_preview(ctx: &Ctx) -> bool {
    main_query(ctx).is_preview()
}
pub fn is_robots(ctx: &Ctx) -> bool {
    main_query(ctx).is_robots()
}
pub fn is_favicon(ctx: &Ctx) -> bool {
    main_query(ctx).is_favicon()
}
pub fn is_sitemap(ctx: &Ctx) -> bool {
    main_query(ctx).is_sitemap()
}
pub fn is_search(ctx: &Ctx) -> bool {
    main_query(ctx).is_search()
}
pub fn is_single(ctx: &Ctx, post: &Value) -> bool {
    main_query(ctx).is_single(ctx, post)
}
pub fn is_singular(ctx: &Ctx, post_types: &Value) -> bool {
    main_query(ctx).is_singular(ctx, post_types)
}
pub fn is_time(ctx: &Ctx) -> bool {
    main_query(ctx).is_time()
}
pub fn is_trackback(ctx: &Ctx) -> bool {
    main_query(ctx).is_trackback()
}
pub fn is_year(ctx: &Ctx) -> bool {
    main_query(ctx).is_year()
}
pub fn is_404(ctx: &Ctx) -> bool {
    main_query(ctx).is_404()
}
pub fn is_embed(ctx: &Ctx) -> bool {
    main_query(ctx).is_embed()
}
/// `is_main_query()`.
pub fn is_main_query(ctx: &Ctx) -> bool {
    let q = main_query(ctx);
    q.is_main_query(ctx)
}

/// `have_posts()`.
pub fn have_posts(ctx: &Ctx) -> bool {
    main_query(ctx).have_posts(ctx)
}
/// `in_the_loop()`.
pub fn in_the_loop(ctx: &Ctx) -> bool {
    main_query(ctx).data().in_the_loop
}
/// `rewind_posts()`.
pub fn rewind_posts(ctx: &Ctx) {
    main_query(ctx).rewind_posts();
}
/// `the_post()`.
pub fn the_post(ctx: &Ctx) {
    main_query(ctx).the_post(ctx);
}
/// `have_comments()`.
pub fn have_comments(ctx: &Ctx) -> bool {
    main_query(ctx).have_comments()
}
/// `the_comment()`.
pub fn the_comment(ctx: &Ctx) {
    main_query(ctx).the_comment(ctx);
}

/// `setup_postdata( $post )`.
pub fn setup_postdata(ctx: &Ctx, post: &rf_models::Post) -> bool {
    main_query(ctx).setup_postdata(ctx, post)
}

/// `generate_postdata( $post )`.
pub fn generate_postdata(ctx: &Ctx, post: &rf_models::Post) -> crate::query::PostData {
    main_query(ctx).generate_postdata(ctx, post)
}

fn first_id(ctx: &Ctx, sql: &str) -> RfResult<i64> {
    Ok(ctx.db().get_var(sql, ())?.map(|s| intval(&s)).unwrap_or(0))
}

fn cached_id(
    ctx: &Ctx,
    prefix: &str,
    sql: &str,
    compute: impl FnOnce() -> RfResult<i64>,
) -> RfResult<i64> {
    let key = format!("{prefix}:{}", rf_core::util::md5_hex(sql.as_bytes()));
    let lc = vec![rf_models::posts::wp_cache_get_last_changed(ctx, "posts")];
    if let Some(v) = wp_cache_get_salted(ctx, &key, "post-queries", &lc) {
        return Ok(value_intval(&v));
    }
    let id = compute()?;
    wp_cache_set_salted(ctx, &key, json!(id), "post-queries", &lc);
    Ok(id)
}

/// `_find_post_by_old_slug( $post_type )`.
pub fn find_post_by_old_slug(ctx: &Ctx, post_type: &str) -> RfResult<i64> {
    let db = ctx.db();
    let mut sql = format!(
        "SELECT post_id FROM {}, {} WHERE ID = post_id AND post_type = {} AND meta_key = '_wp_old_slug' AND meta_value = {}",
        db.postmeta(),
        db.posts(),
        crate::util::q(post_type),
        crate::util::q(&get_query_var_str(ctx, "name"))
    );
    for (var, f) in [
        ("year", "YEAR"),
        ("monthnum", "MONTH"),
        ("day", "DAYOFMONTH"),
    ] {
        let v = get_query_var(ctx, var, json!(""));
        if truthy(&v) {
            sql.push_str(&format!(" AND {f}(post_date) = {}", value_intval(&v)));
        }
    }
    cached_id(ctx, "find_post_by_old_slug", &sql.clone(), || {
        first_id(ctx, &sql)
    })
}

/// `_find_post_by_old_date( $post_type )`.
pub fn find_post_by_old_date(ctx: &Ctx, post_type: &str) -> RfResult<i64> {
    let db = ctx.db();
    let mut date_query = String::new();
    for (var, f) in [
        ("year", "YEAR"),
        ("monthnum", "MONTH"),
        ("day", "DAYOFMONTH"),
    ] {
        let v = get_query_var(ctx, var, json!(""));
        if truthy(&v) {
            date_query.push_str(&format!(
                " AND {f}(pm_date.meta_value) = {}",
                value_intval(&v)
            ));
        }
    }
    if date_query.is_empty() {
        return Ok(0);
    }
    let name = crate::util::q(&get_query_var_str(ctx, "name"));
    let pt = crate::util::q(post_type);
    let sql = format!(
        "SELECT post_id FROM {} AS pm_date, {} WHERE ID = post_id AND post_type = {pt} AND meta_key = '_wp_old_date' AND post_name = {name}{date_query}",
        db.postmeta(),
        db.posts()
    );
    cached_id(ctx, "find_post_by_old_date", &sql.clone(), || {
        let id = first_id(ctx, &sql)?;
        if id != 0 {
            return Ok(id);
        }
        first_id(
            ctx,
            &format!(
                "SELECT ID FROM {}, {} AS pm_slug, {} AS pm_date WHERE ID = pm_slug.post_id AND ID = pm_date.post_id AND post_type = {pt} AND pm_slug.meta_key = '_wp_old_slug' AND pm_slug.meta_value = {name} AND pm_date.meta_key = '_wp_old_date'{date_query}",
                db.posts(),
                db.postmeta(),
                db.postmeta()
            ),
        )
    })
}

/// The redirect target `wp_old_slug_redirect()` would use (`None` = no redirect).
pub fn old_slug_redirect_url(ctx: &Ctx) -> RfResult<Option<String>> {
    if !(is_404(ctx) && !get_query_var_str(ctx, "name").is_empty()) {
        return Ok(None);
    }
    let pt_v = get_query_var(ctx, "post_type", json!(""));
    let mut post_type = if truthy(&pt_v) {
        pt_v
    } else if truthy(&get_query_var(ctx, "attachment", json!(""))) {
        json!("attachment")
    } else if truthy(&get_query_var(ctx, "pagename", json!(""))) {
        json!("page")
    } else {
        json!("post")
    };
    if crate::util::is_array(&post_type) {
        let a = arr(&post_type);
        if a.len() > 1 {
            return Ok(None);
        }
        post_type = a.into_iter().next().unwrap_or(json!(false));
    }
    let post_type = vs(&post_type);
    if rf_models::post_types::is_post_type_hierarchical(ctx, &post_type) {
        return Ok(None);
    }
    let mut id = find_post_by_old_slug(ctx, &post_type)?;
    if id == 0 {
        id = find_post_by_old_date(ctx, &post_type)?;
    }
    let id = value_intval(&apply_filters(
        ctx,
        "old_slug_redirect_post_id",
        json!(id),
        &[],
    ));
    if id <= 0 {
        return Ok(None);
    }
    let Some(mut link) = crate::links::get_permalink_by_id(ctx, id as u64) else {
        return Ok(None);
    };
    let paged = value_intval(&get_query_var(ctx, "paged", json!("")));
    if paged > 1 {
        link = crate::links::user_trailingslashit(
            ctx,
            &format!("{}page/{paged}", rf_core::util::trailingslashit(&link)),
            "",
        );
    } else if is_embed(ctx) {
        link = crate::links::user_trailingslashit(
            ctx,
            &format!("{}embed", rf_core::util::trailingslashit(&link)),
            "",
        );
    }
    let link = apply_filters_str(ctx, "old_slug_redirect_url", link, &[]);
    Ok(if link.is_empty() { None } else { Some(link) })
}

/// `wp_old_slug_redirect()`: issues the 301 redirect and exits the request when an old
/// slug matches. Returns whether it redirected.
pub fn wp_old_slug_redirect(ctx: &Ctx) -> RfResult<bool> {
    let Some(link) = old_slug_redirect_url(ctx)? else {
        return Ok(false);
    };
    if rf_auth::redirect::wp_redirect(ctx, &link, 301)? {
        ctx.exit(None);
        return Ok(true);
    }
    Ok(false)
}
