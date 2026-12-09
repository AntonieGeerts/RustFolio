//! Link helpers from `link-template.php` / `post-template.php` that the admin needs and no
//! wave-1 crate provides: `get_dashboard_url()`, `get_edit_profile_url()`,
//! `get_edit_user_link()`, `get_edit_post_link()`, `get_edit_term_link()`,
//! `get_delete_post_link()`, `get_the_title()`, `get_term_link()` (slot),
//! `get_author_posts_url()` (slot), `get_post_type_archive_link()` (slot).

use crate::util::*;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::{Ctx, Value, json};

/// `get_dashboard_url( $user_id, $path, $scheme )` (single site).
pub fn get_dashboard_url(ctx: &Ctx, user_id: u64, path: &str, scheme: &str) -> String {
    let user_id = if user_id == 0 { current_user_id(ctx) } else { user_id };
    let url = rf_core::links::admin_url_scheme(ctx, path, scheme);
    apply_filters_str(ctx, "user_dashboard_url", url, &[json!(user_id), json!(path), json!(scheme)])
}

/// `user_admin_url( $path, $scheme )` (single site: `network_admin_url()` → `admin_url()`
/// is not used; WordPress builds `network_site_url('wp-admin/user/')`).
pub fn user_admin_url(ctx: &Ctx, path: &str, scheme: &str) -> String {
    let mut url = rf_core::links::site_url_scheme(ctx, "wp-admin/user/", Some(scheme));
    if !path.is_empty() {
        url.push_str(path.trim_start_matches('/'));
    }
    apply_filters_str(ctx, "user_admin_url", url, &[json!(path), json!(scheme)])
}

/// `get_edit_profile_url( $user_id, $scheme )`.
pub fn get_edit_profile_url(ctx: &Ctx, user_id: u64, scheme: &str) -> String {
    let user_id = if user_id == 0 { current_user_id(ctx) } else { user_id };
    let url = if ctx.env().is_user_admin {
        user_admin_url(ctx, "profile.php", scheme)
    } else {
        get_dashboard_url(ctx, user_id, "profile.php", scheme)
    };
    apply_filters_str(ctx, "edit_profile_url", url, &[json!(user_id), json!(scheme)])
}

/// `get_edit_user_link( $user_id )`.
pub fn get_edit_user_link(ctx: &Ctx, user_id: u64) -> String {
    let user_id = if user_id == 0 { current_user_id(ctx) } else { user_id };
    if user_id == 0 || !can_id(ctx, "edit_user", user_id) {
        return String::new();
    }
    let Ok(Some(user)) = rf_models::users::get_userdata(ctx, user_id) else {
        return String::new();
    };
    let link = if current_user_id(ctx) == user.id {
        get_edit_profile_url(ctx, user.id, "admin")
    } else {
        rf_core::util::add_query_arg(&[("user_id", Some(&user.id.to_string()))], &self_admin_url(ctx, "user-edit.php"))
    };
    apply_filters_str(ctx, "get_edit_user_link", link, &[json!(user.id)])
}

/// `get_edit_post_link( $post, $context )`. `None` = PHP `null` (no post / no permission).
pub fn get_edit_post_link(ctx: &Ctx, post_id: u64, context: &str) -> Option<String> {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten()?;
    let action = if post.post_type == "revision" {
        ""
    } else if context == "display" {
        "&amp;action=edit"
    } else {
        "&action=edit"
    };
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type)?.clone();
    if !can_id(ctx, "edit_post", post.id) {
        return None;
    }
    let link = if post.post_type == "wp_template" || post.post_type == "wp_template_part" {
        let slug = rf_core::util::urlencode(&format!("{}//{}", rf_themejson::theme_env::get_stylesheet(ctx), post.post_name));
        admin_url(ctx, &sprintf(&pto.edit_link, &[&post.post_type, &slug]))
    } else if post.post_type == "wp_navigation" {
        admin_url(ctx, &sprintf(&pto.edit_link, &[&post.id.to_string()]))
    } else if !pto.edit_link.is_empty() {
        admin_url(ctx, &sprintf(&format!("{}{}", pto.edit_link, action), &[&post.id.to_string()]))
    } else {
        String::new()
    };
    let r = apply_filters(ctx, "get_edit_post_link", json!(link), &[json!(post.id), json!(context)]);
    match r {
        Value::Null => None,
        v => Some(rf_core::php::to_php_string(&v)),
    }
}

/// `get_delete_post_link( $post, '', $force_delete )`.
pub fn get_delete_post_link(ctx: &Ctx, post_id: u64, force_delete: bool) -> Option<String> {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten()?;
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type)?.clone();
    if !can_id(ctx, "delete_post", post.id) {
        return None;
    }
    let action = if force_delete || !trash_enabled(ctx) { "delete" } else { "trash" };
    let link = admin_url(ctx, &sprintf(&format!("{}&amp;action={action}", pto.edit_link), &[&post.id.to_string()]));
    let link = rf_auth::nonces::wp_nonce_url(ctx, &link, &format!("{action}-post_{}", post.id), "_wpnonce");
    Some(apply_filters_str(ctx, "get_delete_post_link", link, &[json!(post.id), json!(force_delete)]))
}

/// `EMPTY_TRASH_DAYS` (default 30) > 0.
pub fn trash_enabled(ctx: &Ctx) -> bool {
    ctx.cfg().constant("EMPTY_TRASH_DAYS").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(30) > 0
}

/// `get_edit_term_link( $term, $taxonomy, $object_type )`.
pub fn get_edit_term_link(ctx: &Ctx, term_id: u64, taxonomy: &str, object_type: &str) -> Option<String> {
    let term = rf_models::terms::get_term(ctx, term_id, taxonomy).ok().flatten()?;
    let tax = rf_models::taxonomies::get_taxonomy(ctx, &term.taxonomy)?;
    let tid = term.term_id;
    if !can_id(ctx, "edit_term", tid) {
        return None;
    }
    let mut args: Vec<(&str, Option<String>)> = vec![("taxonomy", Some(term.taxonomy.clone())), ("tag_ID", Some(tid.to_string()))];
    let ot = if !object_type.is_empty() {
        object_type.to_string()
    } else {
        tax.object_type.first().cloned().unwrap_or_default()
    };
    if !ot.is_empty() {
        args.push(("post_type", Some(ot)));
    }
    let link = if tax.show_ui {
        let pairs: Vec<(&str, Option<&str>)> = args.iter().map(|(k, v)| (*k, v.as_deref())).collect();
        rf_core::util::add_query_arg(&pairs, &admin_url(ctx, "term.php"))
    } else {
        String::new()
    };
    Some(apply_filters_str(ctx, "get_edit_term_link", link, &[json!(tid), json!(term.taxonomy), json!(object_type)]))
}

/// `get_the_title( $post )`.
pub fn get_the_title(ctx: &Ctx, post_id: u64) -> String {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten();
    let (mut title, id) = match &post {
        Some(p) => (p.post_title.clone(), p.id),
        None => (String::new(), 0),
    };
    if let Some(p) = &post
        && !ctx.is_admin()
    {
        if !p.post_password.is_empty() {
            let f = apply_filters_str(ctx, "protected_title_format", __(ctx, "Protected: %s"), &[json!(p.id)]);
            title = sprintf(&f, &[&title]);
        } else if p.post_status == "private" {
            let f = apply_filters_str(ctx, "private_title_format", __(ctx, "Private: %s"), &[json!(p.id)]);
            title = sprintf(&f, &[&title]);
        }
    }
    apply_filters_str(ctx, "the_title", title, &[json!(id)])
}

/// `get_permalink( $post )` through rf-models (which defers to the integrator's bridge).
/// Without a bridge, built-in types other than pages/attachments (`wp_navigation`,
/// `wp_block`, `revision` ...) take the post branch (`?p=ID`) as in PHP, where only
/// non-built-in types go through `get_post_permalink()`.
pub fn get_permalink(ctx: &Ctx, post_id: u64) -> String {
    let Some(p) = rf_models::posts::get_post(ctx, post_id).ok().flatten() else { return String::new() };
    let bridged = ctx.reg::<rf_models::posts::insert::ContentBridges>().is_some_and(|b| b.get_permalink.is_some());
    if !bridged
        && !matches!(p.post_type.as_str(), "post" | "page" | "attachment")
        && rf_models::post_types::get_post_type_object(ctx, &p.post_type).is_some_and(|t| t.builtin)
    {
        let l = home_url(ctx, &format!("?p={}", p.id));
        return apply_filters_str(ctx, "post_link", l, &[p.to_value(), json!(false)]);
    }
    rf_models::posts::insert::get_permalink(ctx, &p).unwrap_or_default()
}

/// `get_term_link( $term )` — [`crate::slots::AdminSlots::term_link`] or the plain link.
pub fn get_term_link(ctx: &Ctx, term_id: u64, taxonomy: &str) -> String {
    if let Some(f) = crate::slots::slots(ctx).term_link {
        return f(ctx, term_id, taxonomy);
    }
    let Some(term) = rf_models::terms::get_term(ctx, term_id, taxonomy).ok().flatten() else {
        return String::new();
    };
    let link = match taxonomy {
        "category" => format!("?cat={}", term.term_id),
        "post_tag" => format!("?tag={}", term.slug),
        t => {
            let qv = rf_models::taxonomies::get_taxonomy(ctx, t).map(|x| x.query_var.clone()).unwrap_or(Value::Bool(false));
            match qv {
                Value::String(q) if !q.is_empty() => format!("?{q}={}", term.slug),
                _ => format!("?taxonomy={t}&term={}", term.slug),
            }
        }
    };
    home_url(ctx, &link)
}

/// `get_author_posts_url( $author_id )` — slot or `?author=ID`.
pub fn get_author_posts_url(ctx: &Ctx, author_id: u64) -> String {
    if let Some(f) = crate::slots::slots(ctx).author_posts_url {
        return f(ctx, author_id);
    }
    let link = home_url(ctx, &format!("?author={author_id}"));
    let nicename = rf_models::users::get_userdata(ctx, author_id).ok().flatten().map(|u| u.user_nicename).unwrap_or_default();
    apply_filters_str(ctx, "author_link", link, &[json!(author_id), json!(nicename)])
}

/// `get_post_type_archive_link( $post_type )` — slot or the plain-permalink rule.
pub fn get_post_type_archive_link(ctx: &Ctx, post_type: &str) -> String {
    if let Some(f) = crate::slots::slots(ctx).post_type_archive_link {
        return f(ctx, post_type);
    }
    let Some(pto) = rf_models::post_types::get_post_type_object(ctx, post_type) else {
        return String::new();
    };
    let link = if post_type == "post" {
        let show_on_front = opt(ctx, "show_on_front");
        let page_for_posts = opt(ctx, "page_for_posts");
        if show_on_front == "page" && page_for_posts != "0" && !page_for_posts.is_empty() {
            get_permalink(ctx, page_for_posts.parse().unwrap_or(0))
        } else {
            home_url(ctx, "")
        }
    } else if !rf_core::php::truthy(&pto.has_archive) {
        return String::new();
    } else {
        home_url(ctx, &format!("?post_type={post_type}"))
    };
    apply_filters_str(ctx, "post_type_archive_link", link, &[json!(post_type)])
}
