//! Request-kind predicates WordPress derives from constants (`DOING_AJAX`, `REST_REQUEST`,
//! `XMLRPC_REQUEST`, `WP_ADMIN`, `WP_BLOG_ADMIN`) and request headers.
//!
//! The source of truth is rf-core's per-request [`rf_core::ReqEnv`] (`ctx.env()`), which the
//! bootstrap fills from the entry script and handlers update (`ctx.define()`,
//! `ctx.env_mut()`). [`RequestFlags`] (per-request state) holds explicit overrides that take
//! precedence when `Some`. When neither says "yes" and the request flags were never populated
//! (a bare `Ctx` without bootstrap, `ctx.env().pagenow` empty), the flag is derived from the
//! request path, mirroring which PHP entry point would have served it:
//! * `…/wp-admin/admin-ajax.php` → `DOING_AJAX`
//! * `…/xmlrpc.php` → `XMLRPC_REQUEST`
//! * `…/wp-admin/…` → `WP_ADMIN`; blog admin unless admin-ajax.php / admin-post.php /
//!   `wp-admin/network/` / `wp-admin/user/`.
//!
//! `REST_REQUEST` is never guessed from the URL: like PHP (where `rest_api_loaded()`
//! defines it during `parse_request`), [`wp_is_serving_rest_request`] is true only once the
//! flag is set.

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::Ctx;
use rf_core::hooks::{apply_filters_bool, has_filter};

/// Per-request overrides of the request kind (see module docs).
#[derive(Debug, Default, Clone)]
pub struct RequestFlags {
    /// `DOING_AJAX`.
    pub doing_ajax: Option<bool>,
    /// `REST_REQUEST` (`wp_is_serving_rest_request()`).
    pub rest_request: Option<bool>,
    /// `XMLRPC_REQUEST`.
    pub xmlrpc_request: Option<bool>,
    /// `WP_ADMIN` (`is_admin()`).
    pub is_admin: Option<bool>,
    /// `WP_BLOG_ADMIN` (`is_blog_admin()`).
    pub is_blog_admin: Option<bool>,
    /// The main query is a feed / comment feed / trackback (selects the XML `wp_die` handler).
    pub is_feed: bool,
}

/// Set the request flags for this request.
pub fn set_request_flags(ctx: &Ctx, flags: RequestFlags) {
    *ctx.st::<RequestFlags>().borrow_mut() = flags;
}

/// Read the request flags.
pub fn request_flags(ctx: &Ctx) -> RequestFlags {
    ctx.st::<RequestFlags>().borrow().clone()
}

/// Modify the request flags in place.
pub fn update_request_flags(ctx: &Ctx, f: impl FnOnce(&mut RequestFlags)) {
    f(&mut ctx.st::<RequestFlags>().borrow_mut());
}

fn path(ctx: &Ctx) -> &str {
    &ctx.req.path
}

/// Whether the bootstrap populated `ctx.env()` (it always sets `$pagenow`).
fn env_populated(ctx: &Ctx) -> bool {
    !ctx.env().pagenow.is_empty()
}

/// Override → `ReqEnv` flag → path fallback for never-bootstrapped contexts.
fn flag(
    ctx: &Ctx,
    over: Option<bool>,
    env: impl FnOnce(&rf_core::ReqEnv) -> bool,
    from_path: impl FnOnce(&str) -> bool,
) -> bool {
    if let Some(v) = over {
        return v;
    }
    if env(&ctx.env()) {
        return true;
    }
    !env_populated(ctx) && from_path(path(ctx))
}

/// `wp_doing_ajax()` with the `wp_doing_ajax` filter.
pub fn wp_doing_ajax(ctx: &Ctx) -> bool {
    let v = flag(ctx, request_flags(ctx).doing_ajax, |e| e.doing_ajax, |p| {
        p.ends_with("/wp-admin/admin-ajax.php")
    });
    apply_filters_bool(ctx, "wp_doing_ajax", v, &[])
}

/// `wp_is_serving_rest_request()` (`defined( 'REST_REQUEST' ) && REST_REQUEST`): the
/// [`RequestFlags::rest_request`] override, else `ReqEnv::rest_request`. Never derived from
/// the URL (PHP defines `REST_REQUEST` only in `rest_api_loaded()`).
pub fn wp_is_serving_rest_request(ctx: &Ctx) -> bool {
    if let Some(v) = request_flags(ctx).rest_request {
        return v;
    }
    ctx.env().rest_request
}

/// `defined( 'XMLRPC_REQUEST' ) && XMLRPC_REQUEST`.
pub fn is_xmlrpc_request(ctx: &Ctx) -> bool {
    flag(ctx, request_flags(ctx).xmlrpc_request, |e| e.xmlrpc_request, |p| {
        p.ends_with("/xmlrpc.php")
    })
}

/// `is_admin()` (`WP_ADMIN`).
pub fn is_admin(ctx: &Ctx) -> bool {
    flag(ctx, request_flags(ctx).is_admin, |e| e.is_admin, |p| {
        p.contains("/wp-admin/") || p.ends_with("/wp-admin")
    })
}

/// `is_blog_admin()` (`WP_BLOG_ADMIN`, defined by wp-admin/admin.php for the blog admin:
/// `WP_ADMIN` and not the network/user admin, admin-ajax.php, admin-post.php or
/// async-upload.php).
pub fn is_blog_admin(ctx: &Ctx) -> bool {
    if let Some(v) = request_flags(ctx).is_blog_admin {
        return v;
    }
    if env_populated(ctx) {
        let e = ctx.env();
        return e.is_admin
            && !e.is_network_admin
            && !e.is_user_admin
            && !e.doing_ajax
            && e.pagenow != "admin-post.php"
            && e.pagenow != "async-upload.php";
    }
    let p = path(ctx);
    let Some(i) = p.find("/wp-admin") else {
        return false;
    };
    let rest = &p[i + "/wp-admin".len()..];
    !(rest.starts_with("/admin-ajax.php")
        || rest.starts_with("/admin-post.php")
        || rest.starts_with("/network/")
        || rest.starts_with("/user/"))
}

/// `is_network_admin()` — always false (single site).
pub fn is_network_admin(_ctx: &Ctx) -> bool {
    false
}

/// `is_multisite()` — RustFolio is single-site.
pub fn is_multisite() -> bool {
    false
}

static JSON_MEDIA_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^|\s|,)application/([\w!#$&\-\^.+]+\+)?json(\+oembed)?($|\s|;|,)").unwrap()
});

/// `wp_is_json_media_type( $media_type )`.
pub fn wp_is_json_media_type(media_type: &str) -> bool {
    JSON_MEDIA_RE.is_match(media_type)
}

/// `wp_is_json_request()` (Accept or Content-Type is JSON).
pub fn wp_is_json_request(ctx: &Ctx) -> bool {
    if ctx.req.header("accept").is_some_and(wp_is_json_media_type) {
        return true;
    }
    ctx.req
        .header("content-type")
        .is_some_and(wp_is_json_media_type)
}

/// `wp_check_jsonp_callback( $callback )`.
pub fn wp_check_jsonp_callback(callback: &str) -> bool {
    !callback
        .chars()
        .any(|c| !(c.is_alphanumeric() || c == '_' || c == '.'))
}

/// `wp_is_jsonp_request()` with the `rest_jsonp_enabled` filter.
pub fn wp_is_jsonp_request(ctx: &Ctx) -> bool {
    let Some(cb) = ctx.req.query("_jsonp") else {
        return false;
    };
    if !wp_check_jsonp_callback(cb) {
        return false;
    }
    apply_filters_bool(ctx, "rest_jsonp_enabled", true, &[])
}

/// `wp_is_xml_request()`.
pub fn wp_is_xml_request(ctx: &Ctx) -> bool {
    const ACCEPTED: [&str; 6] = [
        "text/xml",
        "application/rss+xml",
        "application/atom+xml",
        "application/rdf+xml",
        "text/xml+oembed",
        "application/xml+oembed",
    ];
    if let Some(a) = ctx.req.header("accept")
        && ACCEPTED.iter().any(|t| a.contains(t)) {
            return true;
        }
    ctx.req
        .header("content-type")
        .is_some_and(|ct| ACCEPTED.contains(&ct))
}

/// `wp_get_environment_type()`: `WP_ENVIRONMENT_TYPE` env var, then the constant;
/// one of local/development/staging/production (default production).
pub fn wp_get_environment_type(ctx: &Ctx) -> String {
    let mut env = std::env::var("WP_ENVIRONMENT_TYPE").unwrap_or_default();
    if let Some(c) = ctx.cfg().constant("WP_ENVIRONMENT_TYPE")
        && !c.is_empty() {
            env = c.to_string();
        }
    if !["local", "development", "staging", "production"].contains(&env.as_str()) {
        env = "production".into();
    }
    env
}

/// `wp_is_rest_endpoint()` with the `wp_is_rest_endpoint` filter.
pub fn wp_is_rest_endpoint(ctx: &Ctx) -> bool {
    let v = wp_is_serving_rest_request(ctx);
    if !has_filter(ctx, "wp_is_rest_endpoint") {
        return v;
    }
    apply_filters_bool(ctx, "wp_is_rest_endpoint", v, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::Request;

    fn ctx(path: &str) -> Ctx {
        Ctx::new(rf_core::testing::offline_app(), Request::get(path))
    }

    #[test]
    fn detection() {
        assert!(wp_doing_ajax(&ctx("/wp-admin/admin-ajax.php")));
        assert!(!wp_doing_ajax(&ctx("/wp-admin/index.php")));
        assert!(is_blog_admin(&ctx("/wp-admin/index.php")));
        assert!(is_blog_admin(&ctx("/blog/wp-admin/")));
        assert!(!is_blog_admin(&ctx("/wp-admin/admin-ajax.php")));
        assert!(!is_blog_admin(&ctx("/")));
        assert!(is_admin(&ctx("/wp-admin/admin-ajax.php")));
        // REST_REQUEST is only set by the REST server, never guessed from the URL.
        assert!(!wp_is_serving_rest_request(&ctx("/wp-json/wp/v2/posts")));
        assert!(!wp_is_serving_rest_request(&ctx("/?rest_route=/wp/v2/posts")));
        let r = ctx("/wp-json/wp/v2/posts");
        r.env_mut().rest_request = true;
        assert!(wp_is_serving_rest_request(&r));
        update_request_flags(&r, |f| f.rest_request = Some(false));
        assert!(!wp_is_serving_rest_request(&r));
        // Bootstrapped requests: ReqEnv wins over the path.
        let c = ctx("/wp-admin/load-styles.php");
        c.env_mut().pagenow = "load-styles.php".into();
        assert!(!is_admin(&c));
        assert!(!is_blog_admin(&c));
        let c = ctx("/wp-admin/admin-ajax.php");
        {
            let mut e = c.env_mut();
            e.pagenow = "admin-ajax.php".into();
            e.is_admin = true;
            e.doing_ajax = true;
        }
        assert!(is_admin(&c) && wp_doing_ajax(&c) && !is_blog_admin(&c));
        let c = ctx("/wp-admin/edit.php");
        {
            let mut e = c.env_mut();
            e.pagenow = "edit.php".into();
            e.is_admin = true;
        }
        assert!(is_blog_admin(&c));
        let c = ctx("/xmlrpc.php");
        c.env_mut().pagenow = "xmlrpc.php".into();
        assert!(!is_xmlrpc_request(&c));
        c.env_mut().xmlrpc_request = true;
        assert!(is_xmlrpc_request(&c));
        assert!(is_xmlrpc_request(&ctx("/xmlrpc.php")));
        let c = ctx("/x");
        update_request_flags(&c, |f| f.doing_ajax = Some(true));
        assert!(wp_doing_ajax(&c));
        assert!(wp_is_json_media_type("application/json; charset=utf-8"));
        assert!(wp_is_json_media_type("text/html, application/vnd.api+json"));
        assert!(!wp_is_json_media_type("text/html"));
        assert!(wp_check_jsonp_callback("jQuery_123.cb"));
        assert!(!wp_check_jsonp_callback("alert(1)"));
        assert_eq!(wp_get_environment_type(&c), "production");
    }
}
