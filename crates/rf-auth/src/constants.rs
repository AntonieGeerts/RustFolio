//! Time constants and the cookie constants of `wp_cookie_constants()`
//! (`default-constants.php`). wp-config.php `define()`s win, like in WordPress.

use crate::fmt::parse_url;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::Ctx;
use rf_core::options::get_option_str;
use std::rc::Rc;

/// `MINUTE_IN_SECONDS`.
pub const MINUTE_IN_SECONDS: i64 = 60;
/// `HOUR_IN_SECONDS`.
pub const HOUR_IN_SECONDS: i64 = 60 * MINUTE_IN_SECONDS;
/// `DAY_IN_SECONDS`.
pub const DAY_IN_SECONDS: i64 = 24 * HOUR_IN_SECONDS;
/// `WEEK_IN_SECONDS`.
pub const WEEK_IN_SECONDS: i64 = 7 * DAY_IN_SECONDS;
/// `MONTH_IN_SECONDS`.
pub const MONTH_IN_SECONDS: i64 = 30 * DAY_IN_SECONDS;
/// `YEAR_IN_SECONDS`.
pub const YEAR_IN_SECONDS: i64 = 365 * DAY_IN_SECONDS;

/// The cookie constants defined by `wp_cookie_constants()`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CookieConstants {
    /// `COOKIEHASH` = `md5( siteurl )`.
    pub cookiehash: String,
    /// `USER_COOKIE`.
    pub user_cookie: String,
    /// `PASS_COOKIE`.
    pub pass_cookie: String,
    /// `AUTH_COOKIE`.
    pub auth_cookie: String,
    /// `SECURE_AUTH_COOKIE`.
    pub secure_auth_cookie: String,
    /// `LOGGED_IN_COOKIE`.
    pub logged_in_cookie: String,
    /// `TEST_COOKIE`.
    pub test_cookie: String,
    /// `COOKIEPATH`.
    pub cookiepath: String,
    /// `SITECOOKIEPATH`.
    pub sitecookiepath: String,
    /// `ADMIN_COOKIE_PATH`.
    pub admin_cookie_path: String,
    /// `PLUGINS_COOKIE_PATH`.
    pub plugins_cookie_path: String,
    /// `COOKIE_DOMAIN` (empty = host-only).
    pub cookie_domain: String,
    /// `RECOVERY_MODE_COOKIE`.
    pub recovery_mode_cookie: String,
}

static SCHEME_HOST_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)https?://[^/]+").unwrap());

fn strip_scheme_host(url: &str) -> String {
    SCHEME_HOST_RE.replace_all(url, "").into_owned()
}

/// `get_option()` as a string, '' for apps without a database (unit tests).
pub(crate) fn option_str(ctx: &Ctx, name: &str) -> String {
    if ctx.app.has_db() {
        get_option_str(ctx, name)
    } else {
        String::new()
    }
}

/// `get_option( 'siteurl' )` including the `WP_SITEURL` override (`_config_wp_siteurl`).
pub fn siteurl_option(ctx: &Ctx) -> String {
    match ctx.cfg().constant("WP_SITEURL") {
        Some(c) if !c.is_empty() => rf_core::util::untrailingslashit(c),
        _ => option_str(ctx, "siteurl"),
    }
}

/// `get_option( 'home' )` including the `WP_HOME` override (`_config_wp_home`).
pub fn home_option(ctx: &Ctx) -> String {
    match ctx.cfg().constant("WP_HOME") {
        Some(c) if !c.is_empty() => rf_core::util::untrailingslashit(c),
        _ => option_str(ctx, "home"),
    }
}

/// `WP_CONTENT_URL` (default `siteurl . '/wp-content'`).
pub fn wp_content_url_constant(ctx: &Ctx) -> String {
    match ctx.cfg().constant("WP_CONTENT_URL") {
        Some(c) => c.to_string(),
        None => format!("{}/wp-content", siteurl_option(ctx)),
    }
}

/// `WP_PLUGIN_URL` (default `WP_CONTENT_URL . '/plugins'`).
pub fn wp_plugin_url_constant(ctx: &Ctx) -> String {
    match ctx.cfg().constant("WP_PLUGIN_URL") {
        Some(c) => c.to_string(),
        None => format!("{}/plugins", wp_content_url_constant(ctx)),
    }
}

/// `wp_cookie_constants()` — computes the constants (no caching; see [`cookie_constants`]).
pub fn wp_cookie_constants(ctx: &Ctx) -> CookieConstants {
    let cfg = ctx.cfg();
    let cookiehash = match cfg.constant("COOKIEHASH") {
        Some(c) => c.to_string(),
        None => {
            let siteurl = siteurl_option(ctx);
            if siteurl.is_empty() {
                String::new()
            } else {
                rf_core::util::md5_hex(siteurl.as_bytes())
            }
        }
    };
    let c = |name: &str, default: String| cfg.constant(name).map(str::to_string).unwrap_or(default);
    let sitecookiepath = c(
        "SITECOOKIEPATH",
        strip_scheme_host(&format!("{}/", siteurl_option(ctx))),
    );
    CookieConstants {
        user_cookie: c("USER_COOKIE", format!("wordpressuser_{cookiehash}")),
        pass_cookie: c("PASS_COOKIE", format!("wordpresspass_{cookiehash}")),
        auth_cookie: c("AUTH_COOKIE", format!("wordpress_{cookiehash}")),
        secure_auth_cookie: c("SECURE_AUTH_COOKIE", format!("wordpress_sec_{cookiehash}")),
        logged_in_cookie: c(
            "LOGGED_IN_COOKIE",
            format!("wordpress_logged_in_{cookiehash}"),
        ),
        test_cookie: c("TEST_COOKIE", "wordpress_test_cookie".into()),
        cookiepath: c(
            "COOKIEPATH",
            strip_scheme_host(&format!("{}/", home_option(ctx))),
        ),
        admin_cookie_path: c("ADMIN_COOKIE_PATH", format!("{sitecookiepath}wp-admin")),
        plugins_cookie_path: c(
            "PLUGINS_COOKIE_PATH",
            strip_scheme_host(&wp_plugin_url_constant(ctx)),
        ),
        cookie_domain: c("COOKIE_DOMAIN", String::new()),
        recovery_mode_cookie: c(
            "RECOVERY_MODE_COOKIE",
            format!("wordpress_rec_{cookiehash}"),
        ),
        sitecookiepath,
        cookiehash,
    }
}

#[derive(Default)]
struct CookieConstantsCache(Option<Rc<CookieConstants>>);

/// The cookie constants for this request (computed once per request, like PHP's `define()`).
pub fn cookie_constants(ctx: &Ctx) -> Rc<CookieConstants> {
    let st = ctx.st::<CookieConstantsCache>();
    if let Some(c) = &st.borrow().0 {
        return c.clone();
    }
    let c = Rc::new(wp_cookie_constants(ctx));
    st.borrow_mut().0 = Some(c.clone());
    c
}

/// `force_ssl_admin()` with the `wp_ssl_constants()` default (`FORCE_SSL_ADMIN` is true
/// when `siteurl` uses https and the constant isn't defined).
pub fn force_ssl_admin(ctx: &Ctx) -> bool {
    // FORCE_SSL_LOGIN (deprecated) forces SSL admin regardless of FORCE_SSL_ADMIN.
    if ctx.cfg().constant_bool("FORCE_SSL_LOGIN", false) {
        return true;
    }
    match ctx.cfg().constant("FORCE_SSL_ADMIN") {
        Some(_) => ctx.cfg().constant_bool("FORCE_SSL_ADMIN", false),
        None => {
            parse_url(&siteurl_option(ctx))
                .and_then(|p| p.scheme)
                .as_deref()
                == Some("https")
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn strip() {
        assert_eq!(super::strip_scheme_host("http://127.0.0.1:8081/"), "/");
        assert_eq!(
            super::strip_scheme_host("https://x.com/blog/wp-content/plugins"),
            "/blog/wp-content/plugins"
        );
    }
}
