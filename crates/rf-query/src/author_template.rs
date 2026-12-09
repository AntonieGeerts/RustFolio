//! wp-includes/author-template.php.
//!
//! The "current author" is the `$authordata` global ([`crate::state::global_authordata`]),
//! set by `WP_Query::setup_postdata()`.

use crate::links::{get_author_feed_link, get_author_posts_url};
use crate::state::global_authordata;
use crate::util::{empty, empty_key, get, get_s, sprintf, vs};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::truthy;
use rf_core::util::wp_parse_args;
use rf_core::{Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_url};
use rf_l10n::{__, _x};
use rf_models::{Post, User};

/// The `WP_User` object as a PHP-like value (the `data` fields plus `ID`), for filter args.
pub fn user_to_value(u: &User) -> Value {
    json!({
        "ID": u.id,
        "user_login": u.user_login,
        "user_pass": u.user_pass,
        "user_nicename": u.user_nicename,
        "user_email": u.user_email,
        "user_url": u.user_url,
        "user_registered": u.user_registered,
        "user_activation_key": u.user_activation_key,
        "user_status": u.user_status.to_string(),
        "display_name": u.display_name,
        "roles": u.roles,
    })
}

/// `$user->$field` (`WP_User::__get()`): the `data` columns, the back-compat keys and,
/// for anything else, the single user meta value.
pub fn user_field(ctx: &Ctx, u: &User, field: &str) -> Value {
    let s = |v: &str| Value::String(v.to_string());
    match field {
        "ID" | "id" => json!(u.id),
        "user_login" => s(&u.user_login),
        "user_pass" => s(&u.user_pass),
        "user_nicename" => s(&u.user_nicename),
        "user_email" => s(&u.user_email),
        "user_url" => s(&u.user_url),
        "user_registered" => s(&u.user_registered),
        "user_activation_key" => s(&u.user_activation_key),
        "user_status" => s(&u.user_status.to_string()),
        "display_name" => s(&u.display_name),
        _ => {
            let key = match field {
                "user_firstname" => "first_name".to_string(),
                "user_lastname" => "last_name".to_string(),
                "user_description" => "description".to_string(),
                "user_level" => format!("{}user_level", ctx.db().prefix),
                f => f.to_string(),
            };
            rf_models::users::get_user_meta(ctx, u.id, &key, true)
        }
    }
}

/// `get_the_author()`.
pub fn get_the_author(ctx: &Ctx) -> String {
    let name = global_authordata(ctx)
        .map(|u| u.display_name)
        .unwrap_or_default();
    apply_filters_str(ctx, "the_author", name, &[])
}

/// `the_author()` (echoes and returns).
pub fn the_author(ctx: &Ctx) -> String {
    let a = get_the_author(ctx);
    ctx.echo(&a);
    get_the_author(ctx)
}

/// `get_the_modified_author( $post )` (`None` = PHP `null`).
pub fn get_the_modified_author(ctx: &Ctx, post: Option<&Post>) -> Option<String> {
    let post = crate::post_template::resolve_post(ctx, post)?;
    let last =
        rf_models::meta::get_post_meta(ctx, post.id, "_edit_last", true).unwrap_or(Value::Null);
    if !truthy(&last) {
        return None;
    }
    let id = rf_core::php::value_intval(&last).max(0) as u64;
    let name = rf_models::users::get_userdata(ctx, id)
        .ok()
        .flatten()
        .map(|u| u.display_name)
        .unwrap_or_default();
    Some(apply_filters_str(ctx, "the_modified_author", name, &[]))
}

/// `the_modified_author()`.
pub fn the_modified_author(ctx: &Ctx) {
    ctx.echo(&get_the_modified_author(ctx, None).unwrap_or_default());
}

/// `get_the_author_meta( $field, $user_id )` as a raw value (`user_id` 0 = `false`).
pub fn get_the_author_meta_value(ctx: &Ctx, field: &str, user_id: u64) -> Value {
    let (uid, user) = if user_id == 0 {
        let a = global_authordata(ctx);
        (a.as_ref().map(|u| u.id).unwrap_or(0), a)
    } else {
        (
            user_id,
            rf_models::users::get_userdata(ctx, user_id).ok().flatten(),
        )
    };
    let field = if [
        "login",
        "pass",
        "nicename",
        "email",
        "url",
        "registered",
        "activation_key",
        "status",
    ]
    .contains(&field)
    {
        format!("user_{field}")
    } else {
        field.to_string()
    };
    let value = match &user {
        Some(u) => match user_field(ctx, u, &field) {
            Value::Null => Value::String(String::new()),
            v => v,
        },
        None => Value::String(String::new()),
    };
    let orig = if user_id == 0 {
        Value::Bool(false)
    } else {
        json!(user_id)
    };
    apply_filters(
        ctx,
        &format!("get_the_author_{field}"),
        value,
        &[json!(uid), orig],
    )
}

/// `get_the_author_meta( $field, $user_id )` as a string.
pub fn get_the_author_meta(ctx: &Ctx, field: &str, user_id: u64) -> String {
    vs(&get_the_author_meta_value(ctx, field, user_id))
}

/// `the_author_meta( $field, $user_id )`.
pub fn the_author_meta(ctx: &Ctx, field: &str, user_id: u64) {
    let v = get_the_author_meta_value(ctx, field, user_id);
    let uid = if user_id == 0 {
        Value::Bool(false)
    } else {
        json!(user_id)
    };
    let v = apply_filters(ctx, &format!("the_author_{field}"), v, &[uid]);
    ctx.echo(&vs(&v));
}

/// `get_the_author_link( $use_title_attr )`.
pub fn get_the_author_link(ctx: &Ctx, use_title_attr: bool) -> String {
    if get_the_author_meta(ctx, "url", 0).is_empty() {
        return get_the_author(ctx);
    }
    let url = get_the_author_meta(ctx, "url", 0);
    let name = get_the_author(ctx);
    let title = sprintf(&__(ctx, "Visit %s&#8217;s website", "default"), &[&name]);
    let link = format!(
        "<a href=\"{}\"{} rel=\"author external\">{}</a>",
        esc_url(ctx, &url),
        if use_title_attr {
            format!(" title=\"{}\"", esc_attr(ctx, &title))
        } else {
            String::new()
        },
        name
    );
    let ad = global_authordata(ctx)
        .map(|u| user_to_value(&u))
        .unwrap_or(Value::Null);
    apply_filters_str(ctx, "the_author_link", link, &[json!(url), ad])
}

/// `the_author_link( $use_title_attr )`.
pub fn the_author_link(ctx: &Ctx, use_title_attr: bool) {
    ctx.echo(&get_the_author_link(ctx, use_title_attr));
}

/// `get_the_author_posts()`.
pub fn get_the_author_posts(ctx: &Ctx) -> i64 {
    let Some(post) = crate::state::global_post(ctx) else {
        return 0;
    };
    let n = rf_models::users::count_user_posts(
        ctx,
        post.post_author,
        &[post.post_type.as_str()],
        false,
    )
    .unwrap_or_default();
    rf_core::php::intval(&n)
}

/// `the_author_posts()`.
pub fn the_author_posts(ctx: &Ctx) {
    ctx.echo(&get_the_author_posts(ctx).to_string());
}

/// `get_the_author_posts_link()`.
pub fn get_the_author_posts_link(ctx: &Ctx) -> String {
    let Some(ad) = global_authordata(ctx) else {
        return String::new();
    };
    let author = get_the_author(ctx);
    let title = sprintf(&__(ctx, "Posts by %s", "default"), &[&author]);
    let link = format!(
        "<a href=\"{}\" rel=\"author\">{}</a>",
        esc_url(ctx, &get_author_posts_url(ctx, ad.id, &ad.user_nicename)),
        author
    );
    apply_filters_str(
        ctx,
        "the_author_posts_link",
        link,
        &[json!(author), json!(title)],
    )
}

/// `the_author_posts_link()`.
pub fn the_author_posts_link(ctx: &Ctx) {
    ctx.echo(&get_the_author_posts_link(ctx));
}

/// `wp_list_authors( $args )` — always returns the markup (echoes it too when `echo` is
/// truthy, like PHP; the return value is then still the markup for convenience).
pub fn wp_list_authors(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({
        "orderby": "name", "order": "ASC", "number": "", "optioncount": false,
        "exclude_admin": true, "show_fullname": false, "hide_empty": true, "feed": "",
        "feed_image": "", "feed_type": "", "echo": true, "style": "list", "html": true,
        "exclude": "", "include": "",
    });
    let pa = wp_parse_args(args, &defaults);
    let pam = pa.as_object().cloned().unwrap_or_default();
    let mut qa = Map::new();
    for k in ["orderby", "order", "number", "exclude", "include"] {
        if let Some(v) = pam.get(k) {
            qa.insert(k.into(), v.clone());
        }
    }
    qa.insert("fields".into(), json!("ids"));
    let qa = apply_filters(
        ctx,
        "wp_list_authors_args",
        Value::Object(qa),
        std::slice::from_ref(&pa),
    );
    let authors: Vec<u64> = match rf_models::users::query::get_users(ctx, &qa) {
        Ok(rf_models::users::query::UserQueryResult::Col(c)) => {
            c.iter().filter_map(|s| s.parse().ok()).collect()
        }
        Ok(rf_models::users::query::UserQueryResult::Users(u)) => u.iter().map(|u| u.id).collect(),
        Ok(rf_models::users::query::UserQueryResult::UsersById(m)) => m.keys().copied().collect(),
        _ => Vec::new(),
    };
    let pre = apply_filters(
        ctx,
        "pre_wp_list_authors_post_counts_query",
        Value::Bool(false),
        std::slice::from_ref(&pa),
    );
    let mut counts: Map<String, Value> = Map::new();
    match pre {
        Value::Object(m) => counts = m,
        Value::Array(a) => {
            for (i, v) in a.into_iter().enumerate() {
                counts.insert(i.to_string(), v);
            }
        }
        _ => {
            let where_ = rf_models::users::get_posts_by_author_sql(
                ctx,
                &["post".to_string()],
                false,
                None,
                false,
            );
            let sql = format!(
                "SELECT DISTINCT post_author, COUNT(ID) AS count\n\t\t\tFROM {}\n\t\t\tWHERE {where_}\n\t\t\tGROUP BY post_author",
                ctx.db().posts()
            );
            for r in ctx.db().get_results(&sql, ()).unwrap_or_default() {
                counts.insert(r.s("post_author").to_string(), json!(r.s("count")));
            }
        }
    }
    let feed = get_s(&pam, "feed");
    let feed_image = get_s(&pam, "feed_image");
    let list = get_s(&pam, "style") == "list";
    let mut ret = String::new();
    for aid in authors {
        let posts = counts.get(&aid.to_string()).cloned().unwrap_or(json!(0));
        if !truthy(&posts) && truthy(&get(&pam, "hide_empty")) {
            continue;
        }
        let Some(author) = rf_models::users::get_userdata(ctx, aid).ok().flatten() else {
            continue;
        };
        if truthy(&get(&pam, "exclude_admin")) && author.display_name == "admin" {
            continue;
        }
        let first = vs(&user_field(ctx, &author, "first_name"));
        let last = vs(&user_field(ctx, &author, "last_name"));
        let mut name =
            if truthy(&get(&pam, "show_fullname")) && truthy(&json!(first)) && truthy(&json!(last))
            {
                sprintf(
                    &_x(
                        ctx,
                        "%1$s %2$s",
                        "Display name based on first name and last name",
                        "default",
                    ),
                    &[&first, &last],
                )
            } else {
                author.display_name.clone()
            };
        if !truthy(&get(&pam, "html")) {
            ret.push_str(&name);
            ret.push_str(", ");
            continue;
        }
        if list {
            ret.push_str("<li>");
        }
        let mut link = format!(
            "<a href=\"{}\">{}</a>",
            esc_url(
                ctx,
                &get_author_posts_url(ctx, author.id, &author.user_nicename)
            ),
            name
        );
        if !empty_key(&pam, "feed_image") || !empty_key(&pam, "feed") {
            link.push(' ');
            if empty(&json!(feed_image)) {
                link.push('(');
            }
            link.push_str(&format!(
                "<a href=\"{}\"",
                get_author_feed_link(ctx, author.id, &get_s(&pam, "feed_type"))
            ));
            let mut alt = String::new();
            if !empty(&json!(feed)) {
                alt = format!(" alt=\"{}\"", esc_attr(ctx, &feed));
                name = feed.clone();
            }
            link.push('>');
            if !empty(&json!(feed_image)) {
                link.push_str(&format!(
                    "<img src=\"{}\" style=\"border: none;\"{alt} />",
                    esc_url(ctx, &feed_image)
                ));
            } else {
                link.push_str(&name);
            }
            link.push_str("</a>");
            if empty(&json!(feed_image)) {
                link.push(')');
            }
        }
        if truthy(&get(&pam, "optioncount")) {
            link.push_str(&format!(" ({})", vs(&posts)));
        }
        ret.push_str(&link);
        ret.push_str(if list { "</li>" } else { ", " });
    }
    let ret = ret.trim_end_matches([',', ' ']).to_string();
    if truthy(&get(&pam, "echo")) {
        ctx.echo(&ret);
    }
    ret
}

/// `is_multi_author()`.
pub fn is_multi_author(ctx: &Ctx) -> bool {
    let mut v = rf_core::options::get_transient(ctx, "is_multi_author");
    if v == Value::Bool(false) {
        let sql = format!(
            "SELECT DISTINCT post_author FROM {} WHERE post_type = 'post' AND post_status = 'publish' LIMIT 2",
            ctx.db().posts()
        );
        let rows = ctx.db().get_col(&sql, ()).unwrap_or_default();
        v = json!(if rows.len() > 1 { 1 } else { 0 });
        let _ = rf_core::options::set_transient(ctx, "is_multi_author", v.clone(), 0);
    }
    rf_core::hooks::apply_filters_bool(ctx, "is_multi_author", truthy(&v), &[])
}

/// `__clear_multi_author_cache()` (hooked to `transition_post_status`).
pub fn clear_multi_author_cache(ctx: &Ctx) {
    let _ = rf_core::options::delete_transient(ctx, "is_multi_author");
}
