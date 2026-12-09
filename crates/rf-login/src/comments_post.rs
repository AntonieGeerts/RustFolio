//! `wp-comments-post.php` and `get_comment_link()`.

use crate::bridges::{bridges, comments_pagination_base, user_trailingslashit, using_permalinks};
use crate::util::{__, post_isset, post_str};
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::options::get_option;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Response, RfResult, Value, json};
use rf_models::comments::{comment_to_value, get_comment, get_page_of_comment, wp_get_comment_status};

/// `get_comment_link( $comment, $args )`. `args` accepts the keys `type`, `page`,
/// `per_page`, `max_depth` and `cpage`. Hook: `get_comment_link`. The
/// [`crate::bridges::LoginBridges::comment_link`] slot replaces the whole function.
pub fn get_comment_link(ctx: &Ctx, comment_id: u64, args: &Value) -> RfResult<String> {
    if let Some(f) = bridges(ctx).comment_link {
        return Ok(f(ctx, comment_id));
    }
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(String::new()) };
    let defaults = json!({"type": "all", "page": "", "per_page": "", "max_depth": "", "cpage": null});
    let mut args = match rf_core::util::wp_parse_args(args, &defaults) {
        Value::Object(m) => m,
        _ => rf_core::Map::new(),
    };
    let mut comment_link = match rf_models::posts::get_post(ctx, comment.comment_post_id)? {
        Some(p) => rf_models::posts::insert::get_permalink(ctx, &p)?,
        None => String::new(),
    };
    let page_comments = get_option(ctx, "page_comments");
    let cpage: Value = if args.get("cpage").is_some_and(|v| !v.is_null()) {
        args["cpage"].clone()
    } else {
        if args.get("per_page").is_some_and(|v| v == "") && truthy(&page_comments) {
            args.insert("per_page".into(), get_option(ctx, "comments_per_page"));
        }
        if !args.get("per_page").is_some_and(truthy) {
            args.insert("per_page".into(), json!(0));
            args.insert("page".into(), json!(0));
        }
        let mut cpage = args.get("page").cloned().unwrap_or(json!(""));
        if cpage == "" {
            // Not in a comment loop: compute the page (a database hit).
            cpage = match get_page_of_comment(ctx, comment.comment_id, &Value::Object(args.clone()))? {
                Some(n) => json!(n),
                None => Value::Null,
            };
        }
        // When the first page shows the oldest comments, permalinks for comments on the
        // first page don't need a page number.
        if rf_core::options::get_option_str(ctx, "default_comments_page") == "oldest" && cpage == json!(1) {
            cpage = json!("");
        }
        cpage
    };
    if truthy(&cpage) && truthy(&page_comments) {
        let cp = to_php_string(&cpage);
        if using_permalinks(ctx) {
            comment_link = format!("{}{}-{}", rf_core::util::trailingslashit(&comment_link), comments_pagination_base(ctx), cp);
        } else {
            comment_link = rf_core::util::add_query_arg(&[("cpage", Some(cp.as_str()))], &comment_link);
        }
    }
    if using_permalinks(ctx) {
        comment_link = user_trailingslashit(ctx, &comment_link, "comment");
    }
    comment_link = format!("{}#comment-{}", comment_link, comment.comment_id);
    Ok(apply_filters_str(
        ctx,
        "get_comment_link",
        comment_link,
        &[comment_to_value(&comment), Value::Object(args), cpage],
    ))
}

/// The `wp-comments-post.php` handler.
pub fn wp_comments_post_php(ctx: &Ctx) -> RfResult<Response> {
    if ctx.req.method != "POST" {
        let mut r = Response::new(405);
        r.headers.push(("Allow".into(), "POST".into()));
        // PHP appends the default charset to text/* types set with header().
        r.headers.push(("Content-Type".into(), "text/plain;charset=UTF-8".into()));
        return Ok(r);
    }
    let r = comments_post_inner(ctx);
    crate::util::respond(ctx, r)
}

fn comments_post_inner(ctx: &Ctx) -> RfResult<Response> {
    rf_auth::redirect::nocache_headers(ctx);
    let post = ctx.req.post.clone();
    let comment = match rf_models::comments::wp_handle_comment_submission(ctx, &post)? {
        Ok(c) => c,
        Err(e) => {
            let data = e.get_error_data(None).map(value_intval).unwrap_or(0);
            if data != 0 {
                return Err(rf_auth::wp_die(
                    ctx,
                    format!("<p>{}</p>", e.get_error_message()),
                    &__(ctx, "Comment Submission Failure"),
                    rf_auth::DieArgs::status(data as u16).with_back_link(),
                ));
            }
            return Err(rf_auth::redirect::exit());
        }
    };
    let user_id = ctx.current_user_id();
    let user_v = match crate::user::auth_user(ctx, user_id)? {
        Some(u) => u.to_value(),
        None => json!({"__class": "WP_User", "ID": 0}),
    };
    let cookies_consent = post_isset(ctx, "wp-comment-cookies-consent");
    do_action(ctx, "set_comment_cookies", &[comment_to_value(&comment), user_v, json!(cookies_consent)]);

    let mut location = match post_str(ctx, "redirect_to").filter(|s| !s.is_empty() && *s != "0") {
        Some(r) => format!("{}#comment-{}", r, comment.comment_id),
        None => get_comment_link(ctx, comment.comment_id, &json!({}))?,
    };
    if !cookies_consent
        && wp_get_comment_status(ctx, comment.comment_id)? == Some("unapproved")
        && !comment.comment_author_email.is_empty()
        && comment.comment_author_email != "0"
    {
        let id = comment.comment_id.to_string();
        let hash = rf_auth::salt::wp_hash(ctx, &comment.comment_date_gmt, "auth");
        location = rf_core::util::add_query_arg(
            &[("unapproved", Some(id.as_str())), ("moderation-hash", Some(hash.as_str()))],
            &location,
        );
    }
    let location = to_php_string(&apply_filters(
        ctx,
        "comment_post_redirect",
        json!(location),
        &[comment_to_value(&comment)],
    ));
    rf_auth::redirect::wp_safe_redirect(ctx, &location, 302)?;
    Err(rf_auth::redirect::exit())
}

/// Default `set_comment_cookies` callback: `wp_set_comment_cookies( $comment, $user, $cookies_consent )`.
pub fn set_comment_cookies_action(ctx: &Ctx, args: &[Value]) {
    let comment_id = args.first().and_then(|c| c.get("comment_ID")).map(value_intval).unwrap_or(0).max(0) as u64;
    let Ok(Some(comment)) = get_comment(ctx, comment_id) else { return };
    let user_id = args.get(1).and_then(|u| u.get("ID")).map(value_intval).unwrap_or(0).max(0) as u64;
    let user = rf_models::users::get_userdata(ctx, user_id).ok().flatten().unwrap_or_default();
    let consent = args.get(2).is_some_and(truthy);
    rf_models::comments::wp_set_comment_cookies(ctx, &comment, &user, consent);
}
