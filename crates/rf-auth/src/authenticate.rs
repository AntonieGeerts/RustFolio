//! Authentication: `wp_authenticate` and the default `authenticate` filter chain
//! (`wp_authenticate_username_password`, `wp_authenticate_email_password`,
//! `wp_authenticate_cookie`, `wp_authenticate_application_password`,
//! `wp_authenticate_spam_check`), `wp_signon`, `wp_logout`, the `determine_current_user`
//! callbacks (`wp_validate_auth_cookie`, `wp_validate_logged_in_cookie`,
//! `wp_validate_application_password`), `wp_set_current_user` and `auth_redirect`.
//!
//! Filter values follow the conventions in [`crate::users`]: `null`, a `WP_User` value or
//! a `WP_Error` value.

use crate::app_passwords::{
    ApplicationPasswords, wp_is_application_passwords_available,
    wp_is_application_passwords_available_for_user,
};
use crate::constants::{cookie_constants, force_ssl_admin};
use crate::cookies::{AuthGlobals, wp_set_auth_cookie, wp_validate_auth_cookie};
use crate::fmt::{is_email, sanitize_user};
use crate::nonces::{wp_get_referer, wp_lostpassword_url};
use crate::password::{php_trim, wp_check_password, wp_password_needs_rehash, wp_set_password};
use crate::redirect::{nocache_headers, wp_redirect};
use crate::request::{
    is_blog_admin, is_network_admin, is_xmlrpc_request, wp_is_serving_rest_request,
};
use crate::users::{
    AuthUser, get_user_by, get_user_option, get_userdata, is_wp_error, is_wp_user,
    wp_error_from_value, wp_error_to_value,
};
use rf_core::escape::esc_html;
use rf_core::hooks::{add_filter, apply_filters, apply_filters_bool, do_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, RfResult, Value, WpError, json};

/// `__( $text )` in the default domain (rf-core's translator slot / gettext filters).
fn __(ctx: &Ctx, text: &str) -> String {
    rf_core::l10n::__(ctx, text, "default")
}

/// `sprintf( __( $format ), $arg )`.
fn sprintf1(ctx: &Ctx, format: &str, arg: &str) -> String {
    rf_core::util::sprintf(&__(ctx, format), &[arg])
}

/// The outcome of an `authenticate` filter step.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthResult {
    /// `null` / `false`.
    None,
    /// A `WP_User`.
    User(AuthUser),
    /// A `WP_Error`.
    Error(WpError),
}

impl AuthResult {
    /// To the hook value.
    pub fn to_value(&self) -> Value {
        match self {
            AuthResult::None => Value::Null,
            AuthResult::User(u) => u.to_value(),
            AuthResult::Error(e) => wp_error_to_value(e),
        }
    }
    /// From a hook value (anything unrecognized → `None`).
    pub fn from_value(v: &Value) -> AuthResult {
        if let Some(u) = AuthUser::from_value(v) {
            return AuthResult::User(u);
        }
        if let Some(e) = wp_error_from_value(v) {
            return AuthResult::Error(e);
        }
        AuthResult::None
    }
}

fn empty(s: &str) -> bool {
    s.is_empty() || s == "0"
}

fn log_err<T>(r: RfResult<T>, what: &str) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::error!("{what}: {e}");
            None
        }
    }
}

/// `wp_authenticate( $username, $password )`: sanitizes the username, trims the password,
/// runs the `authenticate` filter and fires `wp_login_failed` on errors other than
/// `empty_username`/`empty_password`.
pub fn wp_authenticate(ctx: &Ctx, username: &str, password: &str) -> Result<AuthUser, WpError> {
    let username = sanitize_user(ctx, username, false);
    let password = php_trim(password).to_string();
    let v = apply_filters(
        ctx,
        "authenticate",
        Value::Null,
        &[json!(username), json!(password)],
    );
    let result = match AuthResult::from_value(&v) {
        AuthResult::User(u) => return Ok(u),
        AuthResult::Error(e) => e,
        AuthResult::None => WpError::new(
            "authentication_failed",
            __(ctx, "<strong>Error:</strong> Invalid username, email address or incorrect password."),
        ),
    };
    if !["empty_username", "empty_password"].contains(&result.get_error_code()) {
        do_action(
            ctx,
            "wp_login_failed",
            &[json!(username), wp_error_to_value(&result)],
        );
    }
    Err(result)
}

/// Shared tail of the username/email checks: `wp_authenticate_user`, password check, rehash.
fn check_user_password(
    ctx: &Ctx,
    user: AuthUser,
    password: &str,
    incorrect: impl FnOnce() -> WpError,
) -> Value {
    let filtered = apply_filters(
        ctx,
        "wp_authenticate_user",
        user.to_value(),
        &[json!(password)],
    );
    if is_wp_error(&filtered) {
        return filtered;
    }
    let user = AuthUser::from_value(&filtered).unwrap_or(user);
    if !wp_check_password(ctx, password, &user.user_pass, Some(user.id)) {
        return wp_error_to_value(&incorrect());
    }
    if wp_password_needs_rehash(ctx, &user.user_pass, Some(user.id)) {
        log_err(
            wp_set_password(ctx, password, user.id),
            "wp_set_password (rehash)",
        );
    }
    user.to_value()
}

/// `wp_authenticate_username_password( $user, $username, $password )` (authenticate @20).
pub fn wp_authenticate_username_password(
    ctx: &Ctx,
    user: Value,
    username: &str,
    password: &str,
) -> Value {
    if is_wp_user(&user) {
        return user;
    }
    if empty(username) || empty(password) {
        if is_wp_error(&user) {
            return user;
        }
        let mut e = WpError::default();
        if empty(username) {
            e.add(
                "empty_username",
                __(ctx, "<strong>Error:</strong> The username field is empty."),
                None,
            );
        }
        if empty(password) {
            e.add(
                "empty_password",
                __(ctx, "<strong>Error:</strong> The password field is empty."),
                None,
            );
        }
        return wp_error_to_value(&e);
    }
    let Some(found) = log_err(get_user_by(ctx, "login", username), "get_user_by").flatten() else {
        return wp_error_to_value(&WpError::new(
            "invalid_username",
            sprintf1(
                ctx,
                "<strong>Error:</strong> The username <strong>%s</strong> is not registered on this site. If you are unsure of your username, try your email address instead.",
                &esc_html(username),
            ),
        ));
    };
    check_user_password(ctx, found, password, || {
        WpError::new(
            "incorrect_password",
            format!(
                "{} <a href=\"{}\">{}</a>",
                sprintf1(
                    ctx,
                    "<strong>Error:</strong> The password you entered for the username %s is incorrect.",
                    &format!("<strong>{}</strong>", esc_html(username)),
                ),
                wp_lostpassword_url(ctx, ""),
                __(ctx, "Lost your password?")
            ),
        )
    })
}

/// `wp_authenticate_email_password( $user, $email, $password )` (authenticate @20).
pub fn wp_authenticate_email_password(
    ctx: &Ctx,
    user: Value,
    email: &str,
    password: &str,
) -> Value {
    if is_wp_user(&user) {
        return user;
    }
    if empty(email) || empty(password) {
        if is_wp_error(&user) {
            return user;
        }
        let mut e = WpError::default();
        if empty(email) {
            e.add(
                "empty_username",
                __(ctx, "<strong>Error:</strong> The email field is empty."),
                None,
            );
        }
        if empty(password) {
            e.add(
                "empty_password",
                __(ctx, "<strong>Error:</strong> The password field is empty."),
                None,
            );
        }
        return wp_error_to_value(&e);
    }
    if is_email(ctx, email).is_none() {
        return user;
    }
    let Some(found) = log_err(get_user_by(ctx, "email", email), "get_user_by").flatten() else {
        return wp_error_to_value(&WpError::new(
            "invalid_email",
            __(ctx, "Unknown email address. Check again or try your username."),
        ));
    };
    check_user_password(ctx, found, password, || {
        WpError::new(
            "incorrect_password",
            format!(
                "{} <a href=\"{}\">{}</a>",
                sprintf1(
                    ctx,
                    "<strong>Error:</strong> The password you entered for the email address %s is incorrect.",
                    &format!("<strong>{}</strong>", esc_html(email)),
                ),
                wp_lostpassword_url(ctx, ""),
                __(ctx, "Lost your password?")
            ),
        )
    })
}

/// `wp_authenticate_cookie( $user, $username, $password )` (added @30 by `wp_signon()`).
pub fn wp_authenticate_cookie(ctx: &Ctx, user: Value, username: &str, password: &str) -> Value {
    if is_wp_user(&user) {
        return user;
    }
    if empty(username) && empty(password) {
        if let Some(Some(id)) = log_err(
            wp_validate_auth_cookie(ctx, "", ""),
            "wp_validate_auth_cookie",
        )
            && let Some(Some(u)) = log_err(get_userdata(ctx, id), "get_userdata") {
                return u.to_value();
            }
        let cc = cookie_constants(ctx);
        let name = if ctx.st::<AuthGlobals>().borrow().auth_secure_cookie {
            &cc.secure_auth_cookie
        } else {
            &cc.auth_cookie
        };
        if ctx.req.cookie(name).is_some_and(|c| !empty(c)) {
            return wp_error_to_value(&WpError::new("expired_session", __(ctx, "Please log in again.")));
        }
    }
    user
}

/// `wp_authenticate_spam_check( $user )` (authenticate @99) — multisite only, so a no-op.
pub fn wp_authenticate_spam_check(_ctx: &Ctx, user: Value) -> Value {
    user
}

/// `wp_authenticate_application_password( $input_user, $username, $password )`
/// (authenticate @20). Only for API requests (REST / XML-RPC, filter
/// `application_password_is_api_request`) once application passwords are in use.
pub fn wp_authenticate_application_password(
    ctx: &Ctx,
    input_user: Value,
    username: &str,
    password: &str,
) -> Value {
    if is_wp_user(&input_user) {
        return input_user;
    }
    if !ApplicationPasswords::is_in_use(ctx) {
        return input_user;
    }
    let is_api = is_xmlrpc_request(ctx) || wp_is_serving_rest_request(ctx);
    if !apply_filters_bool(ctx, "application_password_is_api_request", is_api, &[]) {
        return input_user;
    }
    let mut user = log_err(get_user_by(ctx, "login", username), "get_user_by").flatten();
    let username_is_email = is_email(ctx, username).is_some();
    if user.is_none() && username_is_email {
        user = log_err(get_user_by(ctx, "email", username), "get_user_by").flatten();
    }
    let error = match &user {
        None => Some(if username_is_email {
            WpError::new(
                "invalid_email",
                __(ctx, "<strong>Error:</strong> Unknown email address. Check again or try your username."),
            )
        } else {
            WpError::new(
                "invalid_username",
                __(ctx, "<strong>Error:</strong> Unknown username. Check again or try your email address."),
            )
        }),
        Some(_) if !wp_is_application_passwords_available(ctx) => Some(WpError::new(
            "application_passwords_disabled",
            __(ctx, "Application passwords are not available."),
        )),
        Some(u) if !wp_is_application_passwords_available_for_user(ctx, u) => Some(WpError::new(
            "application_passwords_disabled_for_user",
            __(ctx, "Application passwords are not available for your account. Please contact the site administrator for assistance."),
        )),
        _ => None,
    };
    if let Some(e) = error {
        let v = wp_error_to_value(&e);
        do_action(
            ctx,
            "application_password_failed_authentication",
            std::slice::from_ref(&v),
        );
        return v;
    }
    let user = user.expect("checked above");
    // Strip anything that isn't alphanumeric (spaces from chunk_password()).
    let password: String = password
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let items = log_err(
        ApplicationPasswords::get_user_application_passwords(ctx, user.id),
        "app passwords",
    )
    .unwrap_or_default();
    for item in items {
        let hash = item.get("password").map(to_php_string).unwrap_or_default();
        if !ApplicationPasswords::check_password(ctx, &password, &hash) {
            continue;
        }
        let errors = apply_filters(
            ctx,
            "wp_authenticate_application_password_errors",
            wp_error_to_value(&WpError::default()),
            &[user.to_value(), item.clone(), json!(password)],
        );
        // WordPress fires this as an action with the WP_Error passed by handle. Values are
        // immutable here, so the hook runs as a filter: callbacks add errors by returning
        // the (modified) WP_Error value; add_action callbacks still run.
        let e = wp_error_from_value(&errors).unwrap_or_default();
        if e.has_errors() {
            let v = wp_error_to_value(&e);
            do_action(
                ctx,
                "application_password_failed_authentication",
                std::slice::from_ref(&v),
            );
            return v;
        }
        let uuid = item.get("uuid").map(to_php_string).unwrap_or_default();
        log_err(
            ApplicationPasswords::record_application_password_usage(ctx, user.id, &uuid),
            "record usage",
        );
        do_action(
            ctx,
            "application_password_did_authenticate",
            &[user.to_value(), item.clone()],
        );
        return user.to_value();
    }
    let v = wp_error_to_value(&WpError::new(
        "incorrect_password",
        __(ctx, "The provided password is an invalid application password."),
    ));
    do_action(
        ctx,
        "application_password_failed_authentication",
        std::slice::from_ref(&v),
    );
    v
}

/// `$_SERVER['PHP_AUTH_USER']` / `$_SERVER['PHP_AUTH_PW']` as PHP's SAPI fills them from an
/// `Authorization: Basic …` header (case-insensitive `Basic `, lenient `base64_decode()`,
/// split at the first `:`; no colon → not set).
pub fn php_auth_credentials(ctx: &Ctx) -> Option<(String, String)> {
    let h = ctx.req.header("authorization")?;
    if !h.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("basic ")) {
        return None;
    }
    let raw = crate::crypto::php_base64_decode(&h[6..]);
    let s = String::from_utf8_lossy(&raw).into_owned();
    let (u, p) = s.split_once(':')?;
    Some((u.to_string(), p.to_string()))
}

/// `wp_validate_application_password( $input_user )` (determine_current_user @20).
pub fn wp_validate_application_password(ctx: &Ctx, input_user: Value) -> Value {
    if truthy(&input_user) {
        return input_user;
    }
    if !wp_is_application_passwords_available(ctx) {
        return input_user;
    }
    let Some((user, pw)) = php_auth_credentials(ctx) else {
        return input_user;
    };
    let auth = wp_authenticate_application_password(ctx, Value::Null, &user, &pw);
    match AuthUser::from_value(&auth) {
        Some(u) => json!(u.id),
        None => input_user,
    }
}

/// `wp_validate_logged_in_cookie( $user_id )` (determine_current_user @20): the
/// logged-in cookie authenticates front-end requests (not blog/network admin).
pub fn wp_validate_logged_in_cookie(ctx: &Ctx, user_id: Value) -> Value {
    if truthy(&user_id) {
        return user_id;
    }
    let cc = cookie_constants(ctx);
    let cookie = ctx
        .req
        .cookie(&cc.logged_in_cookie)
        .unwrap_or("")
        .to_string();
    if is_blog_admin(ctx) || is_network_admin(ctx) || empty(&cookie) {
        return Value::Bool(false);
    }
    match log_err(
        wp_validate_auth_cookie(ctx, &cookie, "logged_in"),
        "wp_validate_auth_cookie",
    )
    .flatten()
    {
        Some(id) => json!(id),
        None => Value::Bool(false),
    }
}

/// `wp_validate_auth_cookie` as the `determine_current_user` callback @10 (the filter value
/// is passed as `$cookie`, so only an empty value reads the auth/secure-auth cookie).
pub fn determine_user_from_auth_cookie(ctx: &Ctx, value: Value) -> Value {
    let cookie = if truthy(&value) {
        to_php_string(&value)
    } else {
        String::new()
    };
    match log_err(
        wp_validate_auth_cookie(ctx, &cookie, ""),
        "wp_validate_auth_cookie",
    )
    .flatten()
    {
        Some(id) => json!(id),
        None => Value::Bool(false),
    }
}

/// `wp_set_current_user( $id )` (fires `set_current_user`).
pub fn wp_set_current_user(ctx: &Ctx, user_id: u64) {
    ctx.set_current_user_id(user_id);
    do_action(ctx, "set_current_user", &[]);
}

/// `get_current_user_id()`.
pub fn get_current_user_id(ctx: &Ctx) -> u64 {
    ctx.current_user_id()
}

/// `is_user_logged_in()`.
pub fn is_user_logged_in(ctx: &Ctx) -> bool {
    ctx.is_user_logged_in()
}

/// `wp_signon()` credentials.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Credentials {
    pub user_login: String,
    pub user_password: String,
    pub remember: bool,
}

impl Credentials {
    /// The `$credentials` array as a hook value.
    pub fn to_value(&self) -> Value {
        json!({"user_login": self.user_login, "user_password": self.user_password, "remember": self.remember})
    }
    /// From `$_POST` (`log`, `pwd`, `rememberme`).
    pub fn from_post(ctx: &Ctx) -> Credentials {
        let p = &ctx.req.post;
        let s = |k: &str| {
            p.get(k)
                .and_then(Value::as_str)
                .filter(|v| !empty(v))
                .unwrap_or("")
                .to_string()
        };
        Credentials {
            user_login: s("log"),
            user_password: s("pwd"),
            remember: p.get("rememberme").is_some_and(truthy),
        }
    }
}

/// `wp_signon( $credentials, $secure_cookie )`. `None` credentials (PHP's empty array)
/// read `$_POST`. `secure_cookie = None` means `is_ssl()`. On success sets the auth cookies,
/// clears `user_activation_key` and fires `wp_login`.
pub fn wp_signon(
    ctx: &Ctx,
    credentials: Option<Credentials>,
    secure_cookie: Option<bool>,
) -> RfResult<Result<AuthUser, WpError>> {
    let creds = match credentials {
        Some(c) => c,
        None => Credentials::from_post(ctx),
    };
    do_action(
        ctx,
        "wp_authenticate",
        &[json!(creds.user_login), json!(creds.user_password)],
    );
    let secure = secure_cookie.unwrap_or_else(|| rf_core::links::is_ssl(ctx));
    let secure = apply_filters_bool(ctx, "secure_signon_cookie", secure, &[creds.to_value()]);
    ctx.st::<AuthGlobals>().borrow_mut().auth_secure_cookie = secure;
    add_filter(
        ctx,
        "authenticate",
        "wp_authenticate_cookie",
        30,
        |ctx, v, args| {
            let u = args.first().map(to_php_string).unwrap_or_default();
            let p = args.get(1).map(to_php_string).unwrap_or_default();
            wp_authenticate_cookie(ctx, v, &u, &p)
        },
    );
    let mut user = match wp_authenticate(ctx, &creds.user_login, &creds.user_password) {
        Ok(u) => u,
        Err(e) => return Ok(Err(e)),
    };
    wp_set_auth_cookie(ctx, user.id, creds.remember, Some(secure), "")?;
    if !user.user_activation_key.is_empty() {
        let db = ctx.db();
        db.update(
            &db.users(),
            &[("user_activation_key", "".into())],
            &[("ID", user.id.into())],
        )?;
        user.user_activation_key.clear();
        crate::users::clean_user_cache(ctx, &user);
    }
    do_action(ctx, "wp_login", &[json!(user.user_login), user.to_value()]);
    Ok(Ok(user))
}

/// `wp_logout()`: destroys the current session, clears the cookies, resets the current
/// user and fires `wp_logout`.
pub fn wp_logout(ctx: &Ctx) -> RfResult<()> {
    let user_id = ctx.current_user_id();
    crate::sessions::wp_destroy_current_session(ctx)?;
    crate::cookies::wp_clear_auth_cookie(ctx);
    wp_set_current_user(ctx, 0);
    do_action(ctx, "wp_logout", &[json!(user_id)]);
    Ok(())
}

/// `auth_redirect()`: `Ok(())` when the auth cookie is valid; otherwise `Err(Halt)` with a
/// redirect to the login page (or to https when required).
pub fn auth_redirect(ctx: &Ctx) -> RfResult<()> {
    let secure = rf_core::links::is_ssl(ctx) || force_ssl_admin(ctx);
    let secure = apply_filters_bool(ctx, "secure_auth_redirect", secure, &[]);
    let uri = ctx.request_uri();
    let host = if ctx.req.host.is_empty() {
        ctx.req.header("host").unwrap_or("").to_string()
    } else {
        ctx.req.host.clone()
    };
    let https_redirect = |ctx: &Ctx| -> RfResult<()> {
        let to = if uri.starts_with("http") {
            rf_core::links::set_url_scheme(ctx, &uri, Some("https"))
        } else {
            format!("https://{host}{uri}")
        };
        wp_redirect(ctx, &to, 302)?;
        Err(crate::redirect::exit())
    };
    if secure && !rf_core::links::is_ssl(ctx) && uri.contains("wp-admin") {
        return https_redirect(ctx);
    }
    let scheme = rf_core::hooks::apply_filters_str(ctx, "auth_redirect_scheme", "", &[]);
    if let Some(user_id) = wp_validate_auth_cookie(ctx, "", &scheme)? {
        do_action(ctx, "auth_redirect", &[json!(user_id)]);
        let use_ssl = get_user_option(ctx, "use_ssl", user_id)?.is_some_and(|v| truthy(&v));
        if !secure && use_ssl && uri.contains("wp-admin") {
            return https_redirect(ctx);
        }
        return Ok(());
    }
    nocache_headers(ctx);
    let redirect = match wp_get_referer(ctx) {
        Some(r) if uri.contains("/options.php") => r,
        _ => rf_core::links::set_url_scheme(ctx, &format!("http://{host}{uri}"), None),
    };
    let login_url = rf_core::links::wp_login_url(ctx, &redirect, true);
    wp_redirect(ctx, &login_url, 302)?;
    Err(crate::redirect::exit())
}

/// Install the default `authenticate` filters and the `determine_current_user` callbacks.
pub(crate) fn register_hooks(b: &mut rf_core::AppBuilder) {
    let h = &mut b.hooks;
    let args2 = |args: &[Value]| -> (String, String) {
        (
            args.first().map(to_php_string).unwrap_or_default(),
            args.get(1).map(to_php_string).unwrap_or_default(),
        )
    };
    h.add_filter(
        "authenticate",
        "wp_authenticate_username_password",
        20,
        move |ctx, v, a| {
            let (u, p) = args2(a);
            wp_authenticate_username_password(ctx, v, &u, &p)
        },
    );
    h.add_filter(
        "authenticate",
        "wp_authenticate_email_password",
        20,
        move |ctx, v, a| {
            let (u, p) = args2(a);
            wp_authenticate_email_password(ctx, v, &u, &p)
        },
    );
    h.add_filter(
        "authenticate",
        "wp_authenticate_application_password",
        20,
        move |ctx, v, a| {
            let (u, p) = args2(a);
            wp_authenticate_application_password(ctx, v, &u, &p)
        },
    );
    h.add_filter(
        "authenticate",
        "wp_authenticate_spam_check",
        99,
        |ctx, v, _| wp_authenticate_spam_check(ctx, v),
    );
    h.add_filter(
        "determine_current_user",
        "wp_validate_auth_cookie",
        10,
        |ctx, v, _| determine_user_from_auth_cookie(ctx, v),
    );
    h.add_filter(
        "determine_current_user",
        "wp_validate_logged_in_cookie",
        20,
        |ctx, v, _| wp_validate_logged_in_cookie(ctx, v),
    );
    h.add_filter(
        "determine_current_user",
        "wp_validate_application_password",
        20,
        |ctx, v, _| wp_validate_application_password(ctx, v),
    );
}
