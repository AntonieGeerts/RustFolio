//! Nonces and referer helpers: `wp_nonce_tick`, `wp_create_nonce`, `wp_verify_nonce`,
//! `wp_nonce_field`, `wp_nonce_url`, `wp_referer_field`, `wp_original_referer_field`,
//! `wp_get_referer`, `wp_get_raw_referer`, `wp_get_original_referer`,
//! `check_admin_referer`, `check_ajax_referer`, `wp_nonce_ays`, `wp_logout_url`,
//! `wp_lostpassword_url`.
//!
//! Actions are strings; WordPress' default action `-1` is [`NONCE_DEFAULT_ACTION`] (`"-1"`),
//! which hashes identically because PHP concatenates the int as `-1`.

use crate::constants::DAY_IN_SECONDS;
use crate::die::{DieArgs, die_text, wp_die};
use crate::fmt::{esc_url, sanitize_url};
use crate::redirect::wp_validate_redirect;
use crate::request::wp_doing_ajax;
use crate::salt::wp_hash;
use crate::sessions::wp_get_session_token;
use crate::users::get_userdata;
use rf_core::escape::{esc_attr, esc_html};
use rf_core::hooks::{apply_filters, apply_filters_i64, apply_filters_str, do_action, has_filter};
use rf_core::links::{admin_url, site_url_scheme};
use crate::fmt::{add_query_arg, remove_query_arg};
use rf_core::util::urlencode;
use rf_core::{Ctx, RfError, Value, json};

/// WordPress' default nonce action (`-1`).
pub const NONCE_DEFAULT_ACTION: &str = "-1";

/// The action as the hook argument WordPress would pass (`-1` stays an int).
fn action_value(action: &str) -> Value {
    if action == NONCE_DEFAULT_ACTION {
        json!(-1)
    } else {
        json!(action)
    }
}

/// `wp_nonce_tick( $action )`: `ceil( time() / ( nonce_life / 2 ) )`. Filter: `nonce_life`.
pub fn wp_nonce_tick(ctx: &Ctx, action: &str) -> i64 {
    let life = apply_filters_i64(ctx, "nonce_life", DAY_IN_SECONDS, &[action_value(action)]);
    let half = life as f64 / 2.0;
    if half <= 0.0 {
        return 0;
    }
    (ctx.time() as f64 / half).ceil() as i64
}

/// The user id used for nonces (with `nonce_user_logged_out` for visitors).
fn nonce_uid(ctx: &Ctx, action: &str) -> String {
    let uid = ctx.current_user_id();
    if uid != 0 {
        return uid.to_string();
    }
    if !has_filter(ctx, "nonce_user_logged_out") {
        return "0".into();
    }
    rf_core::php::to_php_string(&apply_filters(
        ctx,
        "nonce_user_logged_out",
        json!(0),
        &[action_value(action)],
    ))
}

fn nonce_for_tick(ctx: &Ctx, tick: i64, action: &str, uid: &str, token: &str) -> String {
    let h = wp_hash(ctx, &format!("{tick}|{action}|{uid}|{token}"), "nonce");
    // substr( $hash, -12, 10 )
    h[h.len() - 12..h.len() - 2].to_string()
}

/// `wp_create_nonce( $action )`.
pub fn wp_create_nonce(ctx: &Ctx, action: &str) -> String {
    let uid = nonce_uid(ctx, action);
    let token = wp_get_session_token(ctx);
    let i = wp_nonce_tick(ctx, action);
    nonce_for_tick(ctx, i, action, &uid, &token)
}

/// `wp_verify_nonce( $nonce, $action )` → `Some(1)` (0–12 h old), `Some(2)` (12–24 h old) or
/// `None` (invalid; fires `wp_verify_nonce_failed`).
pub fn wp_verify_nonce(ctx: &Ctx, nonce: &str, action: &str) -> Option<u8> {
    let uid = nonce_uid(ctx, action);
    if nonce.is_empty() || nonce == "0" {
        return None;
    }
    let token = wp_get_session_token(ctx);
    let i = wp_nonce_tick(ctx, action);
    if crate::crypto::hash_equals(&nonce_for_tick(ctx, i, action, &uid, &token), nonce) {
        return Some(1);
    }
    if crate::crypto::hash_equals(&nonce_for_tick(ctx, i - 1, action, &uid, &token), nonce) {
        return Some(2);
    }
    let user = match get_userdata(ctx, ctx.current_user_id()) {
        Ok(Some(u)) => u.to_value(),
        _ => json!({"__class": "WP_User", "ID": 0}),
    };
    do_action(
        ctx,
        "wp_verify_nonce_failed",
        &[json!(nonce), action_value(action), user, json!(token)],
    );
    None
}

/// `wp_nonce_url( $actionurl, $action, $name )`.
pub fn wp_nonce_url(ctx: &Ctx, actionurl: &str, action: &str, name: &str) -> String {
    let url = actionurl.replace("&amp;", "&");
    let nonce = wp_create_nonce(ctx, action);
    esc_html(&add_query_arg(&[(name, Some(&nonce))], &url))
}

/// `wp_nonce_field( $action, $name, $referer, false )` — returns the markup.
pub fn wp_nonce_field(ctx: &Ctx, action: &str, name: &str, referer: bool) -> String {
    let name = esc_attr(name);
    let mut field = format!(
        "<input type=\"hidden\" id=\"{name}\" name=\"{name}\" value=\"{}\" />",
        wp_create_nonce(ctx, action)
    );
    if referer {
        field.push_str(&wp_referer_field(ctx));
    }
    field
}

/// `wp_referer_field( false )` — hidden `_wp_http_referer` with the current request URI.
pub fn wp_referer_field(ctx: &Ctx) -> String {
    let request_url = remove_query_arg(&["_wp_http_referer"], &ctx.request_uri());
    format!(
        "<input type=\"hidden\" name=\"_wp_http_referer\" value=\"{}\" />",
        esc_url(ctx, &request_url)
    )
}

/// `wp_original_referer_field( false, $jump_back_to )` (`current` or `previous`).
pub fn wp_original_referer_field(ctx: &Ctx, jump_back_to: &str) -> String {
    let r = match wp_get_original_referer(ctx) {
        Some(r) => r,
        None => {
            if jump_back_to == "previous" {
                wp_get_referer(ctx).unwrap_or_default()
            } else {
                ctx.request_uri()
            }
        }
    };
    format!(
        "<input type=\"hidden\" name=\"_wp_original_http_referer\" value=\"{}\" />",
        esc_attr(&r)
    )
}

/// `wp_get_raw_referer()` — `_wp_http_referer` request var or the `Referer` header.
pub fn wp_get_raw_referer(ctx: &Ctx) -> Option<String> {
    if let Some(r) = ctx
        .req
        .param_value("_wp_http_referer")
        .and_then(Value::as_str)
        && !r.is_empty() && r != "0" {
            return Some(r.to_string());
        }
    match ctx.req.header("referer") {
        Some(r) if !r.is_empty() && r != "0" => Some(r.to_string()),
        _ => None,
    }
}

/// `wp_get_referer()` — the validated referer unless it is the current page.
pub fn wp_get_referer(ctx: &Ctx) -> Option<String> {
    let r = wp_get_raw_referer(ctx)?;
    let uri = ctx.request_uri();
    if r != uri && format!("{}{}", rf_core::links::home_url(ctx, ""), uri) != r {
        let v = wp_validate_redirect(ctx, &r, "");
        return if v.is_empty() { None } else { Some(v) };
    }
    None
}

/// `wp_get_original_referer()`.
pub fn wp_get_original_referer(ctx: &Ctx) -> Option<String> {
    let r = ctx
        .req
        .param_value("_wp_original_http_referer")
        .and_then(Value::as_str)?;
    if r.is_empty() || r == "0" {
        return None;
    }
    let v = wp_validate_redirect(ctx, r, "");
    if v.is_empty() { None } else { Some(v) }
}

/// `wp_logout_url( $redirect )` (filter `logout_url`).
pub fn wp_logout_url(ctx: &Ctx, redirect: &str) -> String {
    let base = site_url_scheme(ctx, "wp-login.php?action=logout", Some("login"));
    let url = if redirect.is_empty() {
        base
    } else {
        add_query_arg(&[("redirect_to", Some(&urlencode(redirect)))], &base)
    };
    let url = wp_nonce_url(ctx, &url, "log-out", "_wpnonce");
    apply_filters_str(ctx, "logout_url", url, &[json!(redirect)])
}

/// `wp_lostpassword_url( $redirect )` (filter `lostpassword_url`).
pub fn wp_lostpassword_url(ctx: &Ctx, redirect: &str) -> String {
    let mut args: Vec<(&str, Option<String>)> = vec![("action", Some("lostpassword".into()))];
    if !redirect.is_empty() {
        args.push(("redirect_to", Some(urlencode(redirect))));
    }
    let a: Vec<(&str, Option<&str>)> = args.iter().map(|(k, v)| (*k, v.as_deref())).collect();
    let url = add_query_arg(&a, &site_url_scheme(ctx, "wp-login.php", Some("login")));
    apply_filters_str(ctx, "lostpassword_url", url, &[json!(redirect)])
}

/// `wp_nonce_ays( $action )` — the "link you followed has expired" / log-out confirmation
/// `wp_die()` page (status 403).
pub fn wp_nonce_ays(ctx: &Ctx, action: &str) -> RfError {
    let mut title = "An error occurred.".to_string();
    
    let html = if action == "log-out" {
        let blogname = if ctx.app.has_db() {
            rf_core::options::get_option_str(ctx, "blogname")
        } else {
            String::new()
        };
        // get_bloginfo( 'name' ) (raw: no `bloginfo` filter)
        title = format!("You are attempting to log out of {blogname}");
        let redirect_to = ctx.req.param("redirect_to").unwrap_or("");
        format!(
            "{title}</p><p>Do you really want to <a href=\"{}\">log out</a>?",
            wp_logout_url(ctx, redirect_to)
        )
    } else {
        let mut h = "The link you followed has expired.".to_string();
        if let Some(r) = wp_get_referer(ctx) {
            let r = remove_query_arg(&["updated"], &r);
            let r = wp_validate_redirect(ctx, &sanitize_url(ctx, &r), "");
            h.push_str("</p><p>");
            h.push_str(&format!(
                "<a href=\"{}\">Please try again.</a>",
                esc_url(ctx, &r)
            ));
        }
        h
    };
    wp_die(ctx, html, &title, DieArgs::status(403))
}

/// `check_admin_referer( $action, $query_arg )`. Valid → `Ok(Some(1|2))`; invalid →
/// `Err(wp_nonce_ays())`, except for action `-1` with an admin referer (`Ok(None)`).
pub fn check_admin_referer(
    ctx: &Ctx,
    action: &str,
    query_arg: &str,
) -> Result<Option<u8>, RfError> {
    if action == NONCE_DEFAULT_ACTION {
        tracing::warn!(
            "check_admin_referer(): You should specify an action to be verified by using the first parameter."
        );
    }
    let adminurl = admin_url(ctx, "").to_lowercase();
    let referer = wp_get_referer(ctx).unwrap_or_default().to_lowercase();
    let result = ctx
        .req
        .param(query_arg)
        .and_then(|n| wp_verify_nonce(ctx, n, action));
    do_action(
        ctx,
        "check_admin_referer",
        &[
            action_value(action),
            result.map(|r| json!(r)).unwrap_or(json!(false)),
        ],
    );
    if result.is_none() && !(action == NONCE_DEFAULT_ACTION && referer.starts_with(&adminurl)) {
        return Err(wp_nonce_ays(ctx, action));
    }
    Ok(result)
}

/// `check_ajax_referer( $action, $query_arg, $stop )`. Looks in `$query_arg`, then
/// `_ajax_nonce`, then `_wpnonce`. On failure with `stop`: Ajax → `wp_die( -1, 403 )`,
/// otherwise `die( '-1' )`.
pub fn check_ajax_referer(
    ctx: &Ctx,
    action: &str,
    query_arg: Option<&str>,
    stop: bool,
) -> Result<Option<u8>, RfError> {
    if action == NONCE_DEFAULT_ACTION {
        tracing::warn!(
            "check_ajax_referer(): You should specify an action to be verified by using the first parameter."
        );
    }
    let mut nonce = "";
    if let Some(q) = query_arg
        .filter(|q| !q.is_empty())
        .and_then(|q| ctx.req.param(q))
    {
        nonce = q;
    } else if let Some(n) = ctx.req.param("_ajax_nonce") {
        nonce = n;
    } else if let Some(n) = ctx.req.param("_wpnonce") {
        nonce = n;
    }
    let result = wp_verify_nonce(ctx, nonce, action);
    do_action(
        ctx,
        "check_ajax_referer",
        &[
            action_value(action),
            result.map(|r| json!(r)).unwrap_or(json!(false)),
        ],
    );
    if stop && result.is_none() {
        if wp_doing_ajax(ctx) {
            return Err(wp_die(ctx, -1, "", DieArgs::status(403)));
        }
        return Err(die_text("-1"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_at(time: i64) -> Ctx {
        let mut c = Ctx::cli(rf_core::testing::offline_app());
        c.request_time = time;
        c
    }

    #[test]
    fn tick_and_logged_out_nonce_match_wp_php() {
        // wp-php (logged out, time 1796703877): wp_create_nonce("my-action") = fdf52fb710
        let c = ctx_at(1796703877);
        assert_eq!(wp_nonce_tick(&c, "my-action"), 41591);
        assert_eq!(wp_create_nonce(&c, "my-action"), "fdf52fb710");
        assert_eq!(wp_verify_nonce(&c, "fdf52fb710", "my-action"), Some(1));
        assert_eq!(wp_verify_nonce(&c, "fdf52fb711", "my-action"), None);
        assert_eq!(wp_verify_nonce(&c, "", "my-action"), None);
        // 12 hours later the same nonce is in its second half-life
        let c2 = ctx_at(1796703877 + 43200);
        assert_eq!(wp_verify_nonce(&c2, "fdf52fb710", "my-action"), Some(2));
        let c3 = ctx_at(1796703877 + 86400);
        assert_eq!(wp_verify_nonce(&c3, "fdf52fb710", "my-action"), None);
    }

    #[test]
    fn logged_in_nonce_with_session_matches_wp_php() {
        // wp-php as user 1 with a logged-in cookie whose token is abcdef…ABCDEFG, at time
        // 1796703877: wp_create_nonce("my-action") = 2148578e28, wp_create_nonce() = b962729a3e.
        // The offline app has no siteurl, so COOKIEHASH is '' and the cookie is "wordpress_logged_in_".
        let mut req = rf_core::Request::get("/");
        req.cookies.insert(
            "wordpress_logged_in_".into(),
            "admin|1893456000|abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG|x".into(),
        );
        let mut c = Ctx::new(rf_core::testing::offline_app(), req);
        c.request_time = 1796703877;
        c.set_current_user_id(1);
        assert_eq!(
            wp_get_session_token(&c),
            "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG"
        );
        assert_eq!(wp_create_nonce(&c, "my-action"), "2148578e28");
        assert_eq!(wp_create_nonce(&c, NONCE_DEFAULT_ACTION), "b962729a3e");
        assert_eq!(wp_verify_nonce(&c, "2148578e28", "my-action"), Some(1));
        assert_eq!(wp_verify_nonce(&c, "fdf52fb710", "my-action"), None);
    }

    #[test]
    fn nonce_life_filter_and_logged_out_uid() {
        let c = ctx_at(1796703877);
        rf_core::hooks::add_filter(&c, "nonce_life", "t", 10, |_, _, a| {
            json!(if a[0] == json!("short") { 3600 } else { 86400 })
        });
        assert_eq!(
            wp_nonce_tick(&c, "short"),
            (1796703877f64 / 1800.0).ceil() as i64
        );
        assert_eq!(wp_nonce_tick(&c, NONCE_DEFAULT_ACTION), 41591);
        rf_core::hooks::add_filter(&c, "nonce_user_logged_out", "t", 10, |_, _, _| json!(77));
        let n = wp_create_nonce(&c, "my-action");
        assert_ne!(n, "fdf52fb710");
        assert_eq!(n, nonce_for_tick(&c, 41591, "my-action", "77", ""));
        assert_eq!(wp_verify_nonce(&c, &n, "my-action"), Some(1));
    }

    #[test]
    fn nonce_url_and_field() {
        let c = ctx_at(1796703877);
        assert_eq!(
            wp_nonce_url(
                &c,
                "http://x.com/a.php?x=1&amp;y=2",
                "my-action",
                "_wpnonce"
            ),
            "http://x.com/a.php?x=1&amp;y=2&amp;_wpnonce=fdf52fb710"
        );
        assert_eq!(
            wp_nonce_field(&c, "my-action", "_wpnonce", true),
            "<input type=\"hidden\" id=\"_wpnonce\" name=\"_wpnonce\" value=\"fdf52fb710\" /><input type=\"hidden\" name=\"_wp_http_referer\" value=\"/\" />"
        );
        let c = Ctx::new(
            rf_core::testing::offline_app(),
            rf_core::Request::get("/wp-admin/post.php?post=1&action=edit&_wp_http_referer=zz"),
        );
        // wp-php output for the same REQUEST_URI
        assert_eq!(
            wp_referer_field(&c),
            "<input type=\"hidden\" name=\"_wp_http_referer\" value=\"/wp-admin/post.php?post=1&#038;action=edit\" />"
        );
    }

    #[test]
    fn ajax_referer_failure() {
        let c = Ctx::new(
            rf_core::testing::offline_app(),
            rf_core::Request::get("/wp-admin/admin-ajax.php?_ajax_nonce=bad"),
        );
        match check_ajax_referer(&c, "x", None, true) {
            Err(RfError::Halt(r)) => {
                assert_eq!(r.status, 403);
                assert_eq!(r.body_str(), "-1");
            }
            other => panic!("unexpected {other:?}"),
        }
        let c = Ctx::new(
            rf_core::testing::offline_app(),
            rf_core::Request::get("/x?_wpnonce=bad"),
        );
        match check_ajax_referer(&c, "x", None, true) {
            Err(RfError::Halt(r)) => {
                assert_eq!(r.status, 200);
                assert_eq!(r.body_str(), "-1");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(check_ajax_referer(&c, "x", None, false).unwrap(), None);
    }

    #[test]
    fn referer_field_with_array_args_matches_wp_php() {
        // wp-php: $_SERVER['REQUEST_URI'] = '/wp-admin/edit.php?s[x]=1&post_status=all&_wp_http_referer=%2Ffoo&a=b%20c';
        // wp_referer_field( false )
        let c = Ctx::new(
            rf_core::testing::offline_app(),
            rf_core::Request::get(
                "/wp-admin/edit.php?s[x]=1&post_status=all&_wp_http_referer=%2Ffoo&a=b%20c",
            ),
        );
        assert_eq!(
            wp_referer_field(&c),
            "<input type=\"hidden\" name=\"_wp_http_referer\" value=\"/wp-admin/edit.php?s%5Bx%5D=1&#038;post_status=all&#038;a=b+c\" />"
        );
    }
}
