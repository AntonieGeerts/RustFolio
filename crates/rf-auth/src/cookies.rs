//! Authentication cookies: `wp_generate_auth_cookie`, `wp_parse_auth_cookie`,
//! `wp_validate_auth_cookie`, `wp_set_auth_cookie`, `wp_clear_auth_cookie`.

use crate::constants::{
    DAY_IN_SECONDS, HOUR_IN_SECONDS, YEAR_IN_SECONDS, cookie_constants, home_option,
};
use crate::crypto::{hash_equals, hmac_sha256};
use crate::fmt::parse_url;
use crate::request::wp_doing_ajax;
use crate::salt::wp_hash;
use crate::sessions::SessionTokens;
use crate::users::{AuthUser, get_user_by, get_userdata};
use rf_core::hooks::{
    apply_filters, apply_filters_bool, apply_filters_i64, apply_filters_str, do_action, has_filter,
};
use rf_core::links::is_ssl;
use rf_core::{Ctx, RfResult, Value, json};

/// The components of an auth cookie (`wp_parse_auth_cookie()` result).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AuthCookie {
    pub username: String,
    pub expiration: String,
    pub token: String,
    pub hmac: String,
    pub scheme: String,
}

impl AuthCookie {
    /// The `string[] $cookie_elements` array passed to the `auth_cookie_*` actions.
    pub fn to_value(&self) -> Value {
        json!({
            "username": self.username,
            "expiration": self.expiration,
            "token": self.token,
            "hmac": self.hmac,
            "scheme": self.scheme,
        })
    }
}

/// Per-request auth globals (`$login_grace_period`, `$auth_secure_cookie`).
#[derive(Debug, Default, Clone)]
pub struct AuthGlobals {
    /// `$GLOBALS['login_grace_period']` — set when a cookie validated only thanks to the
    /// POST/Ajax one-hour grace period.
    pub login_grace_period: bool,
    /// `$auth_secure_cookie` (set by `wp_signon()` for `wp_authenticate_cookie()`).
    pub auth_secure_cookie: bool,
}

/// `$pass_frag`: 4 characters of the password hash bound into the cookie HMAC.
fn pass_frag(user_pass: &str) -> String {
    if user_pass.starts_with("$P$") || user_pass.starts_with("$2y$") {
        user_pass
            .get(8..12)
            .unwrap_or_else(|| user_pass.get(8..).unwrap_or(""))
            .to_string()
    } else {
        let n = user_pass.len();
        user_pass
            .get(n.saturating_sub(4)..)
            .unwrap_or("")
            .to_string()
    }
}

/// HMAC for a cookie (`hash_hmac( 'sha256', "$login|$expiration|$token", wp_hash( "$login|$frag|$expiration|$token", $scheme ) )`).
fn cookie_hmac(
    ctx: &Ctx,
    login: &str,
    user_pass: &str,
    expiration: &str,
    token: &str,
    scheme: &str,
) -> String {
    let key = wp_hash(
        ctx,
        &format!("{login}|{}|{expiration}|{token}", pass_frag(user_pass)),
        scheme,
    );
    hmac_sha256(&format!("{login}|{expiration}|{token}"), &key)
}

/// `wp_generate_auth_cookie( $user_id, $expiration, $scheme, $token )`.
/// Creates a session when `token` is empty. Returns '' if the user doesn't exist.
/// Filter: `auth_cookie`.
pub fn wp_generate_auth_cookie(
    ctx: &Ctx,
    user_id: u64,
    expiration: i64,
    scheme: &str,
    token: &str,
) -> RfResult<String> {
    let Some(user) = get_userdata(ctx, user_id)? else {
        return Ok(String::new());
    };
    let token = if token.is_empty() {
        SessionTokens::get_instance(ctx, user_id).create(ctx, expiration)?
    } else {
        token.to_string()
    };
    Ok(generate_auth_cookie_for(
        ctx, &user, expiration, scheme, &token,
    ))
}

/// [`wp_generate_auth_cookie`] for an already-loaded user and token (no DB access).
pub fn generate_auth_cookie_for(
    ctx: &Ctx,
    user: &AuthUser,
    expiration: i64,
    scheme: &str,
    token: &str,
) -> String {
    let exp = expiration.to_string();
    let hash = cookie_hmac(ctx, &user.user_login, &user.user_pass, &exp, token, scheme);
    let cookie = format!("{}|{exp}|{token}|{hash}", user.user_login);
    if !has_filter(ctx, "auth_cookie") {
        return cookie;
    }
    apply_filters_str(
        ctx,
        "auth_cookie",
        cookie,
        &[
            json!(user.id),
            json!(expiration),
            json!(scheme),
            json!(token),
        ],
    )
}

/// `wp_parse_auth_cookie( $cookie, $scheme )`. With an empty `cookie` the value is read
/// from the request cookie for `scheme` (`auth`, `secure_auth`, `logged_in`, or '' =
/// `secure_auth` on SSL else `auth`). Returns None for missing/malformed cookies.
pub fn wp_parse_auth_cookie(ctx: &Ctx, cookie: &str, scheme: &str) -> Option<AuthCookie> {
    let mut scheme = scheme.to_string();
    let value: String = if cookie.is_empty() {
        let cc = cookie_constants(ctx);
        let name = match scheme.as_str() {
            "auth" => cc.auth_cookie.clone(),
            "secure_auth" => cc.secure_auth_cookie.clone(),
            "logged_in" => cc.logged_in_cookie.clone(),
            _ => {
                if is_ssl(ctx) {
                    scheme = "secure_auth".into();
                    cc.secure_auth_cookie.clone()
                } else {
                    scheme = "auth".into();
                    cc.auth_cookie.clone()
                }
            }
        };
        match ctx.req.cookie(&name) {
            Some(v) if !v.is_empty() && v != "0" => v.to_string(),
            _ => return None,
        }
    } else {
        cookie.to_string()
    };
    let parts: Vec<&str> = value.split('|').collect();
    if parts.len() != 4 {
        return None;
    }
    Some(AuthCookie {
        username: parts[0].to_string(),
        expiration: parts[1].to_string(),
        token: parts[2].to_string(),
        hmac: parts[3].to_string(),
        scheme,
    })
}

/// `wp_validate_auth_cookie( $cookie, $scheme )` → user ID or None.
///
/// Checks expiry (with a one-hour grace period for POST and Ajax requests), the user,
/// the HMAC and the session token. Actions: `auth_cookie_malformed`, `auth_cookie_expired`,
/// `auth_cookie_bad_username`, `auth_cookie_bad_hash`, `auth_cookie_bad_session_token`,
/// `auth_cookie_valid`.
pub fn wp_validate_auth_cookie(ctx: &Ctx, cookie: &str, scheme: &str) -> RfResult<Option<u64>> {
    let Some(el) = wp_parse_auth_cookie(ctx, cookie, scheme) else {
        do_action(
            ctx,
            "auth_cookie_malformed",
            &[json!(cookie), json!(scheme)],
        );
        return Ok(None);
    };
    let exp_int = rf_core::php::intval(&el.expiration);
    let mut expired = exp_int;
    if wp_doing_ajax(ctx) || ctx.req.method == "POST" {
        expired += HOUR_IN_SECONDS;
    }
    if expired < ctx.time() {
        do_action(ctx, "auth_cookie_expired", &[el.to_value()]);
        return Ok(None);
    }
    let Some(user) = get_user_by(ctx, "login", &el.username)? else {
        do_action(ctx, "auth_cookie_bad_username", &[el.to_value()]);
        return Ok(None);
    };
    let hash = cookie_hmac(
        ctx,
        &el.username,
        &user.user_pass,
        &el.expiration,
        &el.token,
        &el.scheme,
    );
    if !hash_equals(&hash, &el.hmac) {
        do_action(ctx, "auth_cookie_bad_hash", &[el.to_value()]);
        return Ok(None);
    }
    if !SessionTokens::get_instance(ctx, user.id).verify(ctx, &el.token)? {
        do_action(ctx, "auth_cookie_bad_session_token", &[el.to_value()]);
        return Ok(None);
    }
    // PHP compares the raw string with time(): numeric strings compare numerically.
    if rf_core::php::floatval(&el.expiration) < ctx.time() as f64 {
        ctx.st::<AuthGlobals>().borrow_mut().login_grace_period = true;
    }
    do_action(ctx, "auth_cookie_valid", &[el.to_value(), user.to_value()]);
    Ok(Some(user.id))
}

/// Computed auth cookie expirations for [`wp_set_auth_cookie`].
fn expirations(ctx: &Ctx, user_id: u64, remember: bool) -> (i64, i64) {
    if remember {
        let len = apply_filters_i64(
            ctx,
            "auth_cookie_expiration",
            14 * DAY_IN_SECONDS,
            &[json!(user_id), json!(remember)],
        );
        let expiration = ctx.time() + len;
        (expiration, expiration + 12 * HOUR_IN_SECONDS)
    } else {
        let len = apply_filters_i64(
            ctx,
            "auth_cookie_expiration",
            2 * DAY_IN_SECONDS,
            &[json!(user_id), json!(remember)],
        );
        (ctx.time() + len, 0)
    }
}

/// `wp_set_auth_cookie( $user_id, $remember, $secure, $token )`.
///
/// Sets the auth (or secure auth) cookie on `PLUGINS_COOKIE_PATH` and `ADMIN_COOKIE_PATH`
/// and the logged-in cookie on `COOKIEPATH` (and `SITECOOKIEPATH` if different).
/// `remember` → 14 days persistent cookies (+12h browser grace); otherwise session cookies
/// whose login expires after 2 days. `secure = None` means `is_ssl()`.
/// Filters/actions: `auth_cookie_expiration`, `secure_auth_cookie`, `secure_logged_in_cookie`,
/// `set_auth_cookie`, `set_logged_in_cookie`, `send_auth_cookies`.
pub fn wp_set_auth_cookie(
    ctx: &Ctx,
    user_id: u64,
    remember: bool,
    secure: Option<bool>,
    token: &str,
) -> RfResult<()> {
    let (expiration, expire) = expirations(ctx, user_id, remember);
    let secure = secure.unwrap_or_else(|| is_ssl(ctx));
    let home_https = parse_url(&home_option(ctx))
        .and_then(|p| p.scheme)
        .as_deref()
        == Some("https");
    let secure_logged_in_cookie = secure && home_https;
    let secure = apply_filters_bool(ctx, "secure_auth_cookie", secure, &[json!(user_id)]);
    let secure_logged_in_cookie = apply_filters_bool(
        ctx,
        "secure_logged_in_cookie",
        secure_logged_in_cookie,
        &[json!(user_id), json!(secure)],
    );
    let cc = cookie_constants(ctx);
    let (auth_cookie_name, scheme) = if secure {
        (cc.secure_auth_cookie.clone(), "secure_auth")
    } else {
        (cc.auth_cookie.clone(), "auth")
    };
    let token = if token.is_empty() {
        SessionTokens::get_instance(ctx, user_id).create(ctx, expiration)?
    } else {
        token.to_string()
    };
    let auth_cookie = wp_generate_auth_cookie(ctx, user_id, expiration, scheme, &token)?;
    let logged_in_cookie = wp_generate_auth_cookie(ctx, user_id, expiration, "logged_in", &token)?;
    do_action(
        ctx,
        "set_auth_cookie",
        &[
            json!(auth_cookie),
            json!(expire),
            json!(expiration),
            json!(user_id),
            json!(scheme),
            json!(token),
        ],
    );
    do_action(
        ctx,
        "set_logged_in_cookie",
        &[
            json!(logged_in_cookie),
            json!(expire),
            json!(expiration),
            json!(user_id),
            json!("logged_in"),
            json!(token),
        ],
    );
    let send = apply_filters(
        ctx,
        "send_auth_cookies",
        json!(true),
        &[
            json!(expire),
            json!(expiration),
            json!(user_id),
            json!(scheme),
            json!(token),
        ],
    );
    if !rf_core::php::truthy(&send) {
        return Ok(());
    }
    ctx.set_cookie(
        &auth_cookie_name,
        &auth_cookie,
        expire,
        &cc.plugins_cookie_path,
        &cc.cookie_domain,
        secure,
        true,
    );
    ctx.set_cookie(
        &auth_cookie_name,
        &auth_cookie,
        expire,
        &cc.admin_cookie_path,
        &cc.cookie_domain,
        secure,
        true,
    );
    ctx.set_cookie(
        &cc.logged_in_cookie,
        &logged_in_cookie,
        expire,
        &cc.cookiepath,
        &cc.cookie_domain,
        secure_logged_in_cookie,
        true,
    );
    if cc.cookiepath != cc.sitecookiepath {
        ctx.set_cookie(
            &cc.logged_in_cookie,
            &logged_in_cookie,
            expire,
            &cc.sitecookiepath,
            &cc.cookie_domain,
            secure_logged_in_cookie,
            true,
        );
    }
    Ok(())
}

/// `wp_clear_auth_cookie()`: expires every auth cookie WordPress ever set (current,
/// settings, old and "even older" `wordpressuser_`/`wordpresspass_` cookies, and the
/// post-password cookie). Action `clear_auth_cookie`; filter `send_auth_cookies`.
pub fn wp_clear_auth_cookie(ctx: &Ctx) {
    do_action(ctx, "clear_auth_cookie", &[]);
    let send = apply_filters(
        ctx,
        "send_auth_cookies",
        json!(true),
        &[json!(0), json!(0), json!(0), json!(""), json!("")],
    );
    if !rf_core::php::truthy(&send) {
        return;
    }
    let cc = cookie_constants(ctx);
    let past = ctx.time() - YEAR_IN_SECONDS;
    let dom = cc.cookie_domain.as_str();
    let set = |name: &str, path: &str, domain: &str| {
        ctx.set_cookie(name, " ", past, path, domain, false, false)
    };
    // Auth cookies.
    set(&cc.auth_cookie, &cc.admin_cookie_path, dom);
    set(&cc.secure_auth_cookie, &cc.admin_cookie_path, dom);
    set(&cc.auth_cookie, &cc.plugins_cookie_path, dom);
    set(&cc.secure_auth_cookie, &cc.plugins_cookie_path, dom);
    set(&cc.logged_in_cookie, &cc.cookiepath, dom);
    set(&cc.logged_in_cookie, &cc.sitecookiepath, dom);
    // Settings cookies.
    let uid = ctx.current_user_id();
    set(&format!("wp-settings-{uid}"), &cc.sitecookiepath, "");
    set(&format!("wp-settings-time-{uid}"), &cc.sitecookiepath, "");
    // Old cookies.
    set(&cc.auth_cookie, &cc.cookiepath, dom);
    set(&cc.auth_cookie, &cc.sitecookiepath, dom);
    set(&cc.secure_auth_cookie, &cc.cookiepath, dom);
    set(&cc.secure_auth_cookie, &cc.sitecookiepath, dom);
    // Even older cookies.
    set(&cc.user_cookie, &cc.cookiepath, dom);
    set(&cc.pass_cookie, &cc.cookiepath, dom);
    set(&cc.user_cookie, &cc.sitecookiepath, dom);
    set(&cc.pass_cookie, &cc.sitecookiepath, dom);
    // Post password cookie.
    set(
        &format!("wp-postpass_{}", cc.cookiehash),
        &cc.cookiepath,
        dom,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_frag_rules() {
        assert_eq!(
            pass_frag("$wp$2y$10$hNamRyMenz.BATSrE71dQ./Gys/GBT3Ve9eb554HnFlrbjBXprbLq"),
            "rbLq"
        );
        assert_eq!(pass_frag("$2y$10$FrXrq0Uc1V30L8xMhEDsxOSC"), "rXrq");
        assert_eq!(pass_frag("$P$BYFjHVtrpzvXB4iuhDifAOudZWkWfa0"), "Vtrp");
        assert_eq!(pass_frag("5ebe2294ecd0e0f08eab7690d2a6ee69"), "ee69");
    }

    #[test]
    fn cookie_matches_wp_php() {
        let ctx = Ctx::cli(rf_core::testing::offline_app());
        let user = AuthUser {
            id: 1,
            user_login: "admin".into(),
            user_pass: "$wp$2y$10$hNamRyMenz.BATSrE71dQ./Gys/GBT3Ve9eb554HnFlrbjBXprbLq".into(),
            ..Default::default()
        };
        let tok = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG";
        // wp-php: wp_generate_auth_cookie(1, 1893456000, <scheme>, tok)
        assert_eq!(
            generate_auth_cookie_for(&ctx, &user, 1893456000, "auth", tok),
            "admin|1893456000|abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG|81e23985340990e1c71e31aa452e5b8f3df73175ba3ff84304b17396efcac1bd"
        );
        assert_eq!(
            generate_auth_cookie_for(&ctx, &user, 1893456000, "secure_auth", tok),
            "admin|1893456000|abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG|b93c51b5f571e4a00e60f7b7fba91ccb0023e730dae2ef6b29bfc34a1496a6de"
        );
        assert_eq!(
            generate_auth_cookie_for(&ctx, &user, 1893456000, "logged_in", tok),
            "admin|1893456000|abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG|6c9a6cfd428e8018eb6510438f07c57c50a6f94f39db9970286c1cc1f1b8fd6f"
        );
        let p = wp_parse_auth_cookie(&ctx, "a|1|t|h", "logged_in").unwrap();
        assert_eq!(
            (
                p.username.as_str(),
                p.expiration.as_str(),
                p.token.as_str(),
                p.hmac.as_str()
            ),
            ("a", "1", "t", "h")
        );
        assert!(wp_parse_auth_cookie(&ctx, "a|1|t", "auth").is_none());
    }
}
