//! Password reset: `get_password_reset_key`, `check_password_reset_key`, `reset_password`,
//! `retrieve_password`, `wp_is_password_reset_allowed_for_user`, `wp_get_password_hint`,
//! plus the pluggable mailer used to send the reset email.
//!
//! ## Mailer
//! rf-auth does not send mail itself. [`wp_mail`] dispatches to the function stored in the
//! [`Mailer`] registry (`b.registry::<rf_auth::Mailer>().set(...)` at boot); the future
//! mail crate installs its `wp_mail()` port there (it should apply `pre_wp_mail`, `wp_mail`,
//! `wp_mail_from` … itself). Without a mailer, [`wp_mail`] logs and returns false, so
//! `retrieve_password` yields the `retrieve_password_email_failure` error like a broken
//! PHP mail setup would.

use crate::constants::DAY_IN_SECONDS;
use crate::fmt::{QuoteStyle, esc_url, wp_specialchars_decode, wp_specialchars_decode_quotes};
use crate::password::{wp_fast_hash, wp_generate_password, wp_set_password, wp_verify_fast_hash};
use crate::users::{
    AuthUser, get_user_by, get_user_locale, update_user_meta,
    wp_error_from_value, wp_error_to_value,
};
use rf_core::hooks::{
    apply_filters, apply_filters_bool, apply_filters_i64, apply_filters_str, do_action, has_filter,
};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use std::sync::Arc;

/// `__( $text )` in the default domain (through rf-core's translator slot / gettext filters).
fn __(ctx: &Ctx, text: &str) -> String {
    rf_core::l10n::__(ctx, text, "default")
}

/// `sprintf( __( $format ), $arg )`.
fn sprintf1(ctx: &Ctx, format: &str, arg: &str) -> String {
    rf_core::util::sprintf(&__(ctx, format), &[arg])
}

/// `switch_to_user_locale( $user_id )` / `restore_previous_locale()` for the reset email.
/// rf-auth cannot depend on rf-l10n, so the binary installs them (e.g.
/// `rf_l10n::switch_to_user_locale` and `rf_l10n::restore_previous_locale`); without them the
/// email is built in the current locale.
#[derive(Default, Clone)]
pub struct LocaleSwitcher {
    /// `switch_to_user_locale( $user_id )` → whether the locale was switched.
    pub switch_to_user_locale: Option<Arc<dyn Fn(&Ctx, u64) -> bool + Send + Sync>>,
    /// `restore_previous_locale()`.
    pub restore_previous_locale: Option<Arc<dyn Fn(&Ctx) + Send + Sync>>,
}

fn switch_to_user_locale(ctx: &Ctx, user_id: u64) -> bool {
    match ctx.reg::<LocaleSwitcher>().and_then(|l| l.switch_to_user_locale.clone()) {
        Some(f) => f(ctx, user_id),
        None => false,
    }
}

fn restore_previous_locale(ctx: &Ctx) {
    if let Some(f) = ctx.reg::<LocaleSwitcher>().and_then(|l| l.restore_previous_locale.clone()) {
        f(ctx);
    }
}

/// One email to send (`wp_mail()` arguments).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailMessage {
    pub to: String,
    pub subject: String,
    pub message: String,
    /// Raw headers (`string|string[]` in PHP); one header per entry.
    pub headers: Vec<String>,
    /// Attachment paths.
    pub attachments: Vec<String>,
}

/// A `wp_mail()` implementation: returns whether the mail was accepted for delivery.
pub type MailerFn = Arc<dyn Fn(&Ctx, &MailMessage) -> bool + Send + Sync>;

/// Boot registry holding the `wp_mail()` implementation.
#[derive(Default)]
pub struct Mailer {
    pub send: Option<MailerFn>,
}

impl Mailer {
    /// Install the mail function.
    pub fn set(&mut self, f: impl Fn(&Ctx, &MailMessage) -> bool + Send + Sync + 'static) {
        self.send = Some(Arc::new(f));
    }
}

/// `wp_mail( $to, $subject, $message, $headers )` via the [`Mailer`] registry.
pub fn wp_mail(ctx: &Ctx, msg: &MailMessage) -> bool {
    match ctx.reg::<Mailer>().and_then(|m| m.send.clone()) {
        Some(f) => f(ctx, msg),
        None => {
            tracing::warn!("wp_mail: no mailer registered; dropping mail to {}", msg.to);
            false
        }
    }
}

/// `wp_get_password_hint()` (filter `password_hint`).
pub fn wp_get_password_hint(ctx: &Ctx) -> String {
    let hint = __(
        ctx,
        "Hint: The password should be at least twelve characters long. To make it stronger, use upper and lower case letters, numbers, and symbols like ! \" ? $ % ^ &amp; ).",
    );
    apply_filters_str(ctx, "password_hint", hint, &[])
}

/// `wp_is_password_reset_allowed_for_user( $user_id )`: the user-ID form (PHP calls
/// `get_userdata()` for non-objects). `Ok(false)` for unknown users.
pub fn wp_is_password_reset_allowed_for_user_id(ctx: &Ctx, user_id: u64) -> RfResult<Result<bool, WpError>> {
    let user = if user_id > 0 { crate::users::get_userdata(ctx, user_id)? } else { None };
    Ok(match user {
        Some(u) => wp_is_password_reset_allowed_for_user(ctx, &u),
        None => Ok(false),
    })
}

/// `wp_is_password_reset_allowed_for_user( $user )` (filter `allow_password_reset`).
/// A `WP_Error` returned by the filter is passed through as `Err`.
pub fn wp_is_password_reset_allowed_for_user(ctx: &Ctx, user: &AuthUser) -> Result<bool, WpError> {
    if !user.exists() {
        return Ok(false);
    }
    if !has_filter(ctx, "allow_password_reset") {
        return Ok(true);
    }
    let v = apply_filters(ctx, "allow_password_reset", json!(true), &[json!(user.id)]);
    if let Some(e) = wp_error_from_value(&v) {
        return Err(e);
    }
    Ok(truthy(&v))
}

/// `get_password_reset_key( $user )`: stores `time() . ':' . wp_fast_hash( $key )` in
/// `user_activation_key` and returns the 20-char key.
/// Actions: `retrieve_password`, `retrieve_password_key`.
pub fn get_password_reset_key(
    ctx: &Ctx,
    user: Option<&AuthUser>,
) -> RfResult<Result<String, WpError>> {
    let Some(user) = user else {
        return Ok(Err(WpError::new(
            "invalidcombo",
            __(ctx, "<strong>Error:</strong> There is no account with that username or email address."),
        )));
    };
    if has_filter(ctx, "retreive_password") {
        do_action(ctx, "retreive_password", &[json!(user.user_login)]);
    }
    do_action(ctx, "retrieve_password", &[json!(user.user_login)]);
    match wp_is_password_reset_allowed_for_user(ctx, user) {
        Ok(false) => {
            return Ok(Err(WpError::new(
                "no_password_reset",
                __(ctx, "Password reset is not allowed for this user"),
            )));
        }
        Err(e) => return Ok(Err(e)),
        Ok(true) => {}
    }
    let key = wp_generate_password(ctx, 20, false, false);
    do_action(
        ctx,
        "retrieve_password_key",
        &[json!(user.user_login), json!(key)],
    );
    let hashed = format!("{}:{}", ctx.time(), wp_fast_hash(&key));
    let mut userdata = Map::new();
    userdata.insert("ID".into(), json!(user.id));
    userdata.insert("user_activation_key".into(), json!(hashed));
    if let Err(e) = crate::users::wp_update_user(ctx, &userdata)? {
        return Ok(Err(e));
    }
    Ok(Ok(key))
}

/// `check_password_reset_key( $key, $login )` → the user, or `invalid_key` / `expired_key`.
/// Filters: `password_reset_expiration`, `password_reset_key_expired`.
pub fn check_password_reset_key(
    ctx: &Ctx,
    key: &str,
    login: &str,
) -> RfResult<Result<AuthUser, WpError>> {
    let invalid = || WpError::new("invalid_key", __(ctx, "Invalid key."));
    let key: String = key.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if key.is_empty() || key == "0" || login.is_empty() || login == "0" {
        return Ok(Err(invalid()));
    }
    let Some(user) = get_user_by(ctx, "login", login)? else {
        return Ok(Err(invalid()));
    };
    let duration = apply_filters_i64(ctx, "password_reset_expiration", DAY_IN_SECONDS, &[]);
    let (pass_key, expiration_time) = match user.user_activation_key.split_once(':') {
        Some((t, k)) => (k.to_string(), Some(rf_core::php::intval(t) + duration)),
        None => (user.user_activation_key.clone(), None),
    };
    if pass_key.is_empty() || pass_key == "0" {
        return Ok(Err(invalid()));
    }
    let hash_ok = wp_verify_fast_hash(&key, &pass_key);
    let exp = expiration_time.filter(|e| *e != 0);
    if hash_ok
        && let Some(e) = exp {
            if ctx.time() < e {
                return Ok(Ok(user));
            }
            return Ok(Err(WpError::new("expired_key", __(ctx, "Invalid key."))));
        }
    if crate::crypto::hash_equals(&user.user_activation_key, &key) || (hash_ok && exp.is_none()) {
        let ret = WpError::new("expired_key", __(ctx, "Invalid key."));
        if !has_filter(ctx, "password_reset_key_expired") {
            return Ok(Err(ret));
        }
        let v = apply_filters(
            ctx,
            "password_reset_key_expired",
            wp_error_to_value(&ret),
            &[json!(user.id)],
        );
        return Ok(match crate::users::AuthUser::from_value(&v) {
            Some(u) => Ok(u),
            None => Err(wp_error_from_value(&v).unwrap_or(ret)),
        });
    }
    Ok(Err(invalid()))
}

/// `reset_password( $user, $new_pass )`. Actions: `password_reset`, `after_password_reset`.
pub fn reset_password(ctx: &Ctx, user: &AuthUser, new_pass: &str) -> RfResult<()> {
    do_action(ctx, "password_reset", &[user.to_value(), json!(new_pass)]);
    wp_set_password(ctx, new_pass, user.id)?;
    update_user_meta(ctx, user.id, "default_password_nag", &Value::Bool(false))?;
    do_action(
        ctx,
        "after_password_reset",
        &[user.to_value(), json!(new_pass)],
    );
    Ok(())
}

/// The password reset email (before `wp_mail`), as built by `retrieve_password()`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResetEmail {
    pub key: String,
    pub mail: MailMessage,
}

/// `retrieve_password( $user_login )`: looks the user up by email or login, creates a reset
/// key and emails the reset link. `user_login = ""` reads `$_POST['user_login']`.
/// Returns `Ok(Ok(()))` for PHP's `true`.
///
/// Hooks: `lostpassword_user_data`, `lostpassword_post`, `lostpassword_errors`,
/// `send_retrieve_password_email`, `retrieve_password_title`, `retrieve_password_message`,
/// `retrieve_password_notification_email`.
pub fn retrieve_password(ctx: &Ctx, user_login: &str) -> RfResult<Result<(), WpError>> {
    let mut errors = WpError::default();
    let mut login = user_login.to_string();
    if login.is_empty()
        && let Some(p) = ctx.req.post.get("user_login").and_then(Value::as_str) {
            login = p.to_string();
        }
    let login = crate::password::php_trim(&login).to_string();
    let mut user_data: Option<AuthUser> = None;
    if login.is_empty() || login == "0" {
        errors.add(
            "empty_username",
            __(ctx, "<strong>Error:</strong> Please enter a username or email address."),
            None,
        );
    } else if login.find('@').is_some_and(|p| p > 0) {
        user_data = get_user_by(ctx, "email", &login)?;
        if user_data.is_none() {
            user_data = get_user_by(ctx, "login", &login)?;
        }
        if user_data.is_none() {
            errors.add(
                "invalid_email",
                __(ctx, "<strong>Error:</strong> There is no account with that username or email address."),
                None,
            );
        }
    } else {
        user_data = get_user_by(ctx, "login", &login)?;
    }
    let ud_value = |u: &Option<AuthUser>| {
        u.as_ref()
            .map(|u| u.to_value())
            .unwrap_or(Value::Bool(false))
    };
    if has_filter(ctx, "lostpassword_user_data") {
        let v = apply_filters(
            ctx,
            "lostpassword_user_data",
            ud_value(&user_data),
            &[wp_error_to_value(&errors)],
        );
        user_data = AuthUser::from_value(&v);
    }
    do_action(
        ctx,
        "lostpassword_post",
        &[wp_error_to_value(&errors), ud_value(&user_data)],
    );
    if has_filter(ctx, "lostpassword_errors") {
        let v = apply_filters(
            ctx,
            "lostpassword_errors",
            wp_error_to_value(&errors),
            &[ud_value(&user_data)],
        );
        if let Some(e) = wp_error_from_value(&v) {
            errors = e;
        }
    }
    if errors.has_errors() {
        return Ok(Err(errors));
    }
    let Some(user) = user_data else {
        errors.add(
            "invalidcombo",
            __(ctx, "<strong>Error:</strong> There is no account with that username or email address."),
            None,
        );
        return Ok(Err(errors));
    };
    if !apply_filters_bool(
        ctx,
        "send_retrieve_password_email",
        true,
        &[json!(login), user.to_value()],
    ) {
        return Ok(Ok(()));
    }
    let email = match build_retrieve_password_email(ctx, &user)? {
        Ok(Some(e)) => e,
        Ok(None) => return Ok(Ok(())),
        Err(e) => return Ok(Err(e)),
    };
    let mut mail = email.mail;
    mail.subject = wp_specialchars_decode(&mail.subject, QuoteStyle::NoQuotes);
    if !wp_mail(ctx, &mail) {
        errors.add(
            "retrieve_password_email_failure",
            sprintf1(
                ctx,
                "<strong>Error:</strong> The email could not be sent. Your site may not be correctly configured to send emails. <a href=\"%s\">Get support for resetting your password</a>.",
                &esc_url(ctx, &__(ctx, "https://wordpress.org/documentation/article/reset-your-password/")),
            ),
            None,
        );
        return Ok(Err(errors));
    }
    Ok(Ok(()))
}

/// The key + email `retrieve_password()` would send for `user` (after the title/message/
/// notification filters; subject not yet entity-decoded). `Ok(None)` when the
/// `retrieve_password_message` filter emptied the message.
pub fn build_retrieve_password_email(
    ctx: &Ctx,
    user: &AuthUser,
) -> RfResult<Result<Option<ResetEmail>, WpError>> {
    let key = match get_password_reset_key(ctx, Some(user))? {
        Ok(k) => k,
        Err(e) => return Ok(Err(e)),
    };
    let user_login = user.user_login.clone();
    let locale = get_user_locale(ctx, user.id);
    let switched_locale = switch_to_user_locale(ctx, user.id);
    let site_name =
        wp_specialchars_decode_quotes(&rf_core::options::get_option_str(ctx, "blogname"));
    let mut message = __(ctx, "Someone has requested a password reset for the following account:");
    message.push_str("\r\n\r\n");
    message.push_str(&sprintf1(ctx, "Site Name: %s", &site_name));
    message.push_str("\r\n\r\n");
    message.push_str(&sprintf1(ctx, "Username: %s", &user_login));
    message.push_str("\r\n\r\n");
    message.push_str(&__(ctx, "If this was a mistake, ignore this email and nothing will happen."));
    message.push_str("\r\n\r\n");
    message.push_str(&__(ctx, "To reset your password, visit the following address:"));
    message.push_str("\r\n\r\n");
    let path = format!(
        "wp-login.php?login={}&key={key}&action=rp",
        rf_core::util::rawurlencode(&user_login)
    );
    message.push_str(&format!(
        "{}&wp_lang={locale}\r\n\r\n",
        rf_core::links::site_url_scheme(ctx, &path, Some("login"))
    ));
    if !ctx.is_user_logged_in() && !ctx.req.remote_addr.is_empty() {
        message.push_str(&sprintf1(
            ctx,
            "This password reset request originated from the IP address %s.",
            &ctx.req.remote_addr,
        ));
        message.push_str("\r\n");
    }
    let title = sprintf1(ctx, "[%s] Password Reset", &site_name);
    let title = apply_filters_str(
        ctx,
        "retrieve_password_title",
        title,
        &[json!(user_login), user.to_value()],
    );
    let message = if has_filter(ctx, "retrieve_password_message") {
        apply_filters(
            ctx,
            "retrieve_password_message",
            json!(message),
            &[json!(key), json!(user_login), user.to_value()],
        )
    } else {
        json!(message)
    };
    if !truthy(&message) {
        // PHP returns before restore_previous_locale() here.
        return Ok(Ok(None));
    }
    let message = to_php_string(&message);
    let defaults =
        json!({"to": user.user_email, "subject": title, "message": message, "headers": ""});
    let notification = if has_filter(ctx, "retrieve_password_notification_email") {
        apply_filters(
            ctx,
            "retrieve_password_notification_email",
            defaults.clone(),
            &[json!(key), json!(user_login), user.to_value()],
        )
    } else {
        defaults.clone()
    };
    if switched_locale {
        restore_previous_locale(ctx);
    }
    // array_merge( $defaults, $notification_email ), then the first four values.
    let mut merged: Map<String, Value> = defaults.as_object().cloned().unwrap_or_default();
    if let Value::Object(m) = notification {
        for (k, v) in m {
            merged.insert(k, v);
        }
    }
    let vals: Vec<Value> = merged.into_iter().map(|(_, v)| v).collect();
    let headers = match vals.get(3) {
        Some(Value::Array(a)) => a.iter().map(to_php_string).collect(),
        Some(v) => {
            let s = to_php_string(v);
            if s.is_empty() {
                Vec::new()
            } else {
                s.split('\n')
                    .map(|l| l.trim_end_matches('\r').to_string())
                    .collect()
            }
        }
        None => Vec::new(),
    };
    Ok(Ok(Some(ResetEmail {
        key,
        mail: MailMessage {
            to: vals.first().map(to_php_string).unwrap_or_default(),
            subject: vals.get(1).map(to_php_string).unwrap_or_default(),
            message: vals.get(2).map(to_php_string).unwrap_or_default(),
            headers,
            attachments: Vec::new(),
        },
    })))
}
