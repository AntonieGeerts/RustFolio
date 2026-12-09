//! User registration and the account e-mail notifications of `wp-includes/user.php`,
//! `wp-includes/pluggable.php` and `wp-includes/functions.php`:
//! `register_new_user()`, `wp_send_new_user_notifications()`, `wp_new_user_notification()`,
//! `wp_password_change_notification()` and `wp_site_admin_email_change_notification()`.

use crate::mail::wp_mail;
use crate::util::{__, esc_attr, esc_url, specialchars_decode, specialchars_decode_quotes, sprintf, str_replace_all};
use rf_auth::users::{AuthUser, get_user_by};
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action};
use rf_core::links::{home_url, wp_login_url};
use rf_core::options::get_option_str;
use rf_core::php::to_php_string;
use rf_core::{Ctx, RfResult, Value, WpError, json};

/// `get_userdata()` as the `WP_User` that filters receive.
pub(crate) fn auth_user(ctx: &Ctx, id: u64) -> RfResult<Option<AuthUser>> {
    if id == 0 {
        return Ok(None);
    }
    get_user_by(ctx, "id", &id.to_string())
}

/// `switch_to_user_locale( get_user_by( 'email', admin_email )->ID )` or
/// `switch_to_locale( get_locale() )` — the pattern every admin notification uses.
pub(crate) fn switch_locale_for_email(ctx: &Ctx, email: &str) -> RfResult<bool> {
    Ok(match get_user_by(ctx, "email", email)? {
        Some(u) => rf_l10n::switch_to_user_locale(ctx, u.id),
        None => {
            let l = rf_l10n::get_locale(ctx);
            rf_l10n::switch_to_locale(ctx, &l)
        }
    })
}

pub(crate) fn restore_locale(ctx: &Ctx, switched: bool) {
    if switched {
        rf_l10n::restore_previous_locale(ctx);
    }
}

/// `wp_specialchars_decode( get_option( 'blogname' ), ENT_QUOTES )`.
pub(crate) fn blogname_decoded(ctx: &Ctx) -> String {
    specialchars_decode_quotes(&get_option_str(ctx, "blogname"))
}

/// Sends an `array( 'to', 'subject', 'message', 'headers' )` email the way the pluggable
/// notifications do: `wp_mail( to, wp_specialchars_decode( sprintf( subject, $blogname ) ), message, headers )`.
fn send_email_array(ctx: &Ctx, email: &Value, blogname: &str) -> bool {
    let to = email.get("to").cloned().unwrap_or(json!(""));
    let subject = email.get("subject").map(to_php_string).unwrap_or_default();
    let message = email.get("message").map(to_php_string).unwrap_or_default();
    let headers = email.get("headers").cloned().unwrap_or(json!(""));
    let subject = specialchars_decode(&sprintf(&subject, &[blogname]));
    wp_mail(ctx, &to, &subject, &message, &headers, &json!([]))
}

/// `register_new_user( $user_login, $user_email )`. Returns the new user ID or the
/// registration errors.
///
/// Hooks: `user_registration_email`, `illegal_user_logins`, `register_post`,
/// `registration_errors`, `register_new_user`.
pub fn register_new_user(ctx: &Ctx, user_login: &str, user_email: &str) -> RfResult<Result<u64, WpError>> {
    let mut errors = WpError::default();
    let mut sanitized_user_login = rf_formatting::sanitize::sanitize_user(ctx, user_login, false);
    let mut user_email = apply_filters_str(ctx, "user_registration_email", user_email, &[]);

    if sanitized_user_login.is_empty() {
        errors.add("empty_username", __(ctx, "<strong>Error:</strong> Please enter a username."), None);
    } else if !rf_models::users::validate_username(ctx, user_login) {
        errors.add(
            "invalid_username",
            __(ctx, "<strong>Error:</strong> This username is invalid because it uses illegal characters. Please enter a valid username."),
            None,
        );
        sanitized_user_login = String::new();
    } else if rf_models::users::username_exists(ctx, &sanitized_user_login)?.is_some() {
        errors.add(
            "username_exists",
            __(ctx, "<strong>Error:</strong> This username is already registered. Please choose another one."),
            None,
        );
    } else {
        let illegal = apply_filters(ctx, "illegal_user_logins", json!([]), &[]);
        let illegal: Vec<String> = match illegal {
            Value::Array(a) => a.iter().map(|v| to_php_string(v).to_lowercase()).collect(),
            Value::Object(m) => m.values().map(|v| to_php_string(v).to_lowercase()).collect(),
            Value::Null => vec![],
            other => vec![to_php_string(&other).to_lowercase()],
        };
        if illegal.contains(&sanitized_user_login.to_lowercase()) {
            errors.add("invalid_username", __(ctx, "<strong>Error:</strong> Sorry, that username is not allowed."), None);
        }
    }

    if user_email.is_empty() {
        errors.add("empty_email", __(ctx, "<strong>Error:</strong> Please type your email address."), None);
    } else if rf_formatting::sanitize::is_email(ctx, &user_email).is_none() {
        errors.add("invalid_email", __(ctx, "<strong>Error:</strong> The email address is not correct."), None);
        user_email = String::new();
    } else if rf_models::users::email_exists(ctx, &user_email)?.is_some() {
        errors.add(
            "email_exists",
            sprintf(
                &__(ctx, "<strong>Error:</strong> This email address is already registered. <a href=\"%s\">Log in</a> with this address or choose another one."),
                &[&esc_url(ctx, &wp_login_url(ctx, "", false))],
            ),
            None,
        );
    }

    let errors_v = rf_auth::users::wp_error_to_value(&errors);
    do_action(ctx, "register_post", &[json!(sanitized_user_login), json!(user_email), errors_v.clone()]);
    let filtered = apply_filters(
        ctx,
        "registration_errors",
        errors_v,
        &[json!(sanitized_user_login), json!(user_email)],
    );
    let mut errors = rf_auth::users::wp_error_from_value(&filtered).unwrap_or(errors);
    if errors.has_errors() {
        return Ok(Err(errors));
    }

    let user_pass = rf_auth::password::wp_generate_password(ctx, 12, false, false);
    let user_id = match rf_models::users::wp_create_user(ctx, &sanitized_user_login, &user_pass, &user_email)? {
        Ok(id) if id > 0 => id,
        _ => {
            errors.add(
                "registerfail",
                sprintf(
                    &__(ctx, "<strong>Error:</strong> Could not register you&hellip; please contact the <a href=\"mailto:%s\">site admin</a>!"),
                    &[&esc_attr(ctx, &get_option_str(ctx, "admin_email"))],
                ),
                None,
            );
            return Ok(Err(errors));
        }
    };

    rf_models::users::update_user_meta(ctx, user_id, "default_password_nag", json!(true))?;

    if let Some(lang) = ctx.req.cookie("wp_lang").filter(|s| !s.is_empty() && *s != "0") {
        let wp_lang = rf_formatting::sanitize::sanitize_text_field(ctx, lang);
        if rf_l10n::get_available_languages(ctx, None).contains(&wp_lang) {
            rf_models::users::update_user_meta(ctx, user_id, "locale", json!(wp_lang))?;
        }
    }

    do_action(ctx, "register_new_user", &[json!(user_id)]);
    Ok(Ok(user_id))
}

/// `wp_send_new_user_notifications( $user_id, $notify = 'both' )`.
pub fn wp_send_new_user_notifications(ctx: &Ctx, user_id: u64, notify: &str) -> RfResult<()> {
    wp_new_user_notification(ctx, user_id, None, notify)
}

/// `wp_new_user_notification( $user_id, $deprecated = null, $notify = '' )` (pluggable).
///
/// Hooks: `wp_send_new_user_notification_to_admin`, `wp_new_user_notification_email_admin`,
/// `wp_send_new_user_notification_to_user`, `wp_new_user_notification_email`.
pub fn wp_new_user_notification(ctx: &Ctx, user_id: u64, deprecated: Option<&Value>, notify: &str) -> RfResult<()> {
    if !matches!(notify, "user" | "admin" | "both" | "") {
        return Ok(());
    }
    let user = auth_user(ctx, user_id)?;
    let user_v = user.as_ref().map(AuthUser::to_value).unwrap_or(Value::Bool(false));
    let (login, email) = user.as_ref().map(|u| (u.user_login.clone(), u.user_email.clone())).unwrap_or_default();
    let blogname = blogname_decoded(ctx);

    let to_admin = apply_filters(ctx, "wp_send_new_user_notification_to_admin", json!(true), std::slice::from_ref(&user_v));
    if notify != "user" && to_admin == Value::Bool(true) {
        let admin_email = get_option_str(ctx, "admin_email");
        let switched = switch_locale_for_email(ctx, &admin_email)?;
        let mut message = sprintf(&__(ctx, "New user registration on your site %s:"), &[&blogname]) + "\r\n\r\n";
        message += &(sprintf(&__(ctx, "Username: %s"), &[&login]) + "\r\n\r\n");
        message += &(sprintf(&__(ctx, "Email: %s"), &[&email]) + "\r\n");
        let mail = json!({
            "to": admin_email,
            "subject": __(ctx, "[%s] New User Registration"),
            "message": message,
            "headers": "",
        });
        let mail = apply_filters(ctx, "wp_new_user_notification_email_admin", mail, &[user_v.clone(), json!(blogname)]);
        send_email_array(ctx, &mail, &blogname);
        restore_locale(ctx, switched);
    }

    let to_user = apply_filters(ctx, "wp_send_new_user_notification_to_user", json!(true), std::slice::from_ref(&user_v));
    let deprecated_empty = deprecated.is_none_or(|v| !rf_core::php::truthy(v));
    if notify == "admin" || to_user != Value::Bool(true) || (deprecated_empty && notify.is_empty()) {
        return Ok(());
    }
    let Some(user) = user else { return Ok(()) };
    let key = match rf_auth::reset::get_password_reset_key(ctx, Some(&user))? {
        Ok(k) => k,
        Err(_) => return Ok(()),
    };
    let switched = rf_l10n::switch_to_user_locale(ctx, user_id);
    let mut message = __(ctx, "To set your password, visit the following address:") + "\r\n\r\n";
    message += &crate::util::network_site_url(
        ctx,
        &format!("wp-login.php?login={}&key={}&action=rp", rf_core::util::rawurlencode(&user.user_login), key),
        Some("login"),
    );
    message += "\r\n";
    let mail = json!({
        "to": user.user_email,
        "subject": __(ctx, "[%s] Login Details"),
        "message": message,
        "headers": "",
    });
    let mail = apply_filters(ctx, "wp_new_user_notification_email", mail, &[user_v, json!(blogname)]);
    send_email_array(ctx, &mail, &blogname);
    restore_locale(ctx, switched);
    Ok(())
}

/// `wp_password_change_notification( $user )` (pluggable): tells the site admin that a user
/// reset their password (skipped when the user is the admin). Hook:
/// `wp_password_change_notification_email`.
pub fn wp_password_change_notification(ctx: &Ctx, user: &AuthUser) -> RfResult<()> {
    let admin_email = get_option_str(ctx, "admin_email");
    if user.user_email.to_lowercase() == admin_email.to_lowercase() {
        return Ok(());
    }
    let switched = switch_locale_for_email(ctx, &admin_email)?;
    let message = sprintf(&__(ctx, "Password changed for user: %s"), &[&user.user_login]) + "\r\n";
    let blogname = blogname_decoded(ctx);
    let mail = json!({
        "to": admin_email,
        "subject": __(ctx, "[%s] Password Changed"),
        "message": message,
        "headers": "",
    });
    let mail = apply_filters(ctx, "wp_password_change_notification_email", mail, &[user.to_value(), json!(blogname)]);
    send_email_array(ctx, &mail, &blogname);
    restore_locale(ctx, switched);
    Ok(())
}

/// `wp_site_admin_email_change_notification( $old_email, $new_email, $option_name )`
/// (hooked to `update_option_admin_email`). Hooks: `send_site_admin_email_change_email`,
/// `site_admin_email_change_email`.
pub fn wp_site_admin_email_change_notification(ctx: &Ctx, old_email: &str, new_email: &str, _option_name: &str) {
    // Don't send the notification for an empty email address or the default 'admin_email' value.
    let send = !(old_email.is_empty() || old_email == "0" || old_email == "you@example.com");
    let send = apply_filters_bool(ctx, "send_site_admin_email_change_email", send, &[json!(old_email), json!(new_email)]);
    if !send {
        return;
    }
    let email_change_text = __(
        ctx,
        "Hi,\n\nThis notice confirms that the admin email address was changed on ###SITENAME###.\n\nThe new admin email address is ###NEW_EMAIL###.\n\nThis email has been sent to ###OLD_EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
    );
    let email = json!({
        "to": old_email,
        "subject": __(ctx, "[%s] Admin Email Changed"),
        "message": email_change_text,
        "headers": "",
    });
    let site_name = blogname_decoded(ctx);
    let email = apply_filters(ctx, "site_admin_email_change_email", email, &[json!(old_email), json!(new_email)]);
    let message = str_replace_all(
        &email.get("message").map(to_php_string).unwrap_or_default(),
        &[
            ("###OLD_EMAIL###", old_email),
            ("###NEW_EMAIL###", new_email),
            ("###SITENAME###", &site_name),
            ("###SITEURL###", &home_url(ctx, "")),
        ],
    );
    let subject = sprintf(&email.get("subject").map(to_php_string).unwrap_or_default(), &[&site_name]);
    wp_mail(
        ctx,
        &email.get("to").cloned().unwrap_or(json!("")),
        &subject,
        &message,
        &email.get("headers").cloned().unwrap_or(json!("")),
        &json!([]),
    );
}

// ---------------------------------------------------------------------------------------
// `wp_update_user()` notifications (password / email changed).
// ---------------------------------------------------------------------------------------

/// The notification e-mails `wp_update_user()` decided to send (recorded by the
/// `send_password_change_email` / `send_email_change_email` filters, sent when the
/// `wp_update_user` action reports the successful update).
#[derive(Debug, Default, Clone)]
pub struct PendingUserUpdateEmails {
    /// `(old user array, new userdata)` per pending password-change notice.
    pub password: Vec<(Value, Value)>,
    /// `(old user array, new userdata)` per pending email-change notice.
    pub email: Vec<(Value, Value)>,
}

fn arr_str(v: &Value, k: &str) -> String {
    v.get(k).map(to_php_string).unwrap_or_default()
}

/// The `$pass_change_email` part of `wp_update_user()`: sends "[%s] Password Changed" to
/// the user. `user` is the old user array, `userdata` the submitted data. Hook:
/// `password_change_email`.
pub fn wp_update_user_password_change_email(ctx: &Ctx, user: &Value, userdata: &Value) -> bool {
    let blog_name = blogname_decoded(ctx);
    let pass_change_text = __(
        ctx,
        "Hi ###USERNAME###,\n\nThis notice confirms that your password was changed on ###SITENAME###.\n\nIf you did not change your password, please contact the Site Administrator at\n###ADMIN_EMAIL###\n\nThis email has been sent to ###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
    );
    let email = json!({
        "to": arr_str(user, "user_email"),
        "subject": __(ctx, "[%s] Password Changed"),
        "message": pass_change_text,
        "headers": "",
    });
    let email = apply_filters(ctx, "password_change_email", email, &[user.clone(), userdata.clone()]);
    let message = arr_str(&email, "message")
        .replace("###USERNAME###", &arr_str(user, "user_login"))
        .replace("###ADMIN_EMAIL###", &get_option_str(ctx, "admin_email"))
        .replace("###EMAIL###", &arr_str(user, "user_email"))
        .replace("###SITENAME###", &blog_name)
        .replace("###SITEURL###", &home_url(ctx, ""));
    wp_mail(
        ctx,
        &email.get("to").cloned().unwrap_or(json!("")),
        &sprintf(&arr_str(&email, "subject"), &[&blog_name]),
        &message,
        &email.get("headers").cloned().unwrap_or(json!("")),
        &json!([]),
    )
}

/// The `$email_change_email` part of `wp_update_user()`: sends "[%s] Email Changed" to the
/// old address. Hook: `email_change_email`.
pub fn wp_update_user_email_change_email(ctx: &Ctx, user: &Value, userdata: &Value) -> bool {
    let blog_name = blogname_decoded(ctx);
    let email_change_text = __(
        ctx,
        "Hi ###USERNAME###,\n\nThis notice confirms that your email address on ###SITENAME### was changed to ###NEW_EMAIL###.\n\nIf you did not change your email, please contact the Site Administrator at\n###ADMIN_EMAIL###\n\nThis email has been sent to ###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
    );
    let email = json!({
        "to": arr_str(user, "user_email"),
        "subject": __(ctx, "[%s] Email Changed"),
        "message": email_change_text,
        "headers": "",
    });
    let email = apply_filters(ctx, "email_change_email", email, &[user.clone(), userdata.clone()]);
    let message = arr_str(&email, "message")
        .replace("###USERNAME###", &arr_str(user, "user_login"))
        .replace("###ADMIN_EMAIL###", &get_option_str(ctx, "admin_email"))
        .replace("###NEW_EMAIL###", &arr_str(userdata, "user_email"))
        .replace("###EMAIL###", &arr_str(user, "user_email"))
        .replace("###SITENAME###", &blog_name)
        .replace("###SITEURL###", &home_url(ctx, ""));
    wp_mail(
        ctx,
        &email.get("to").cloned().unwrap_or(json!("")),
        &sprintf(&arr_str(&email, "subject"), &[&blog_name]),
        &message,
        &email.get("headers").cloned().unwrap_or(json!("")),
        &json!([]),
    )
}

/// `wp_update_user` action callback (priority `i32::MIN`, i.e. right after the update like
/// PHP): sends the notifications recorded for this update, inside
/// `switch_to_user_locale( $user_id )`.
pub fn send_pending_user_update_emails(ctx: &Ctx, user_id: u64, merged: &Value) {
    let (password, email) = {
        let st = ctx.st::<PendingUserUpdateEmails>();
        let mut st = st.borrow_mut();
        let same_user = |u: &Value| u.get("ID").map(rf_core::php::value_intval).unwrap_or(0) as u64 == user_id;
        let take = |list: &mut Vec<(Value, Value)>, field: &str| -> Option<(Value, Value)> {
            let i = list.iter().rposition(|(u, d)| same_user(u) && arr_str(d, field) == arr_str(merged, field))?;
            let item = list.remove(i);
            list.retain(|(u, _)| !same_user(u));
            Some(item)
        };
        (take(&mut st.password, "user_pass"), take(&mut st.email, "user_email"))
    };
    if password.is_none() && email.is_none() {
        return;
    }
    let switched = rf_l10n::switch_to_user_locale(ctx, user_id);
    if let Some((u, d)) = password {
        wp_update_user_password_change_email(ctx, &u, &d);
    }
    if let Some((u, d)) = email {
        wp_update_user_email_change_email(ctx, &u, &d);
    }
    restore_locale(ctx, switched);
}

/// Installs the `wp_update_user()` notification e-mails on top of rf-models'
/// `wp_update_user()` (which runs the filters but sends nothing): the
/// `send_password_change_email` / `send_email_change_email` filters (last priority) record
/// a truthy decision, the `wp_update_user` action sends.
pub fn register_user_update_emails(h: &mut rf_core::Hooks) {
    h.add_filter("send_password_change_email", "rf_login_record_password_change_email", i32::MAX, |ctx, v, args| {
        if rf_core::php::truthy(&v) {
            let user = args.first().cloned().unwrap_or(Value::Null);
            let data = args.get(1).cloned().unwrap_or(Value::Null);
            ctx.st::<PendingUserUpdateEmails>().borrow_mut().password.push((user, data));
        }
        v
    });
    h.add_filter("send_email_change_email", "rf_login_record_email_change_email", i32::MAX, |ctx, v, args| {
        if rf_core::php::truthy(&v) {
            let user = args.first().cloned().unwrap_or(Value::Null);
            let data = args.get(1).cloned().unwrap_or(Value::Null);
            ctx.st::<PendingUserUpdateEmails>().borrow_mut().email.push((user, data));
        }
        v
    });
    h.add_action("wp_update_user", "rf_login_send_user_update_emails", i32::MIN, |ctx, args| {
        let id = args.first().map(rf_core::php::value_intval).unwrap_or(0).max(0) as u64;
        let merged = args.get(1).cloned().unwrap_or(Value::Null);
        send_pending_user_update_emails(ctx, id, &merged);
    });
}

// ---------------------------------------------------------------------------------------
// E-mail change confirmations (profile e-mail, site admin e-mail).
// ---------------------------------------------------------------------------------------

/// `self_admin_url( $path )` on a single site (filter `self_admin_url`).
pub fn self_admin_url(ctx: &Ctx, path: &str) -> String {
    let url = rf_core::links::admin_url(ctx, path);
    apply_filters_str(ctx, "self_admin_url", url, &[json!(path), json!("admin")])
}

/// Per-request results of [`send_confirmation_on_profile_email`]: PHP writes its errors to
/// the global `$errors` and rewrites `$_POST['email']`; the profile screen (rf-admin) reads
/// both from here.
#[derive(Debug, Default, Clone)]
pub struct ProfileEmailState {
    /// The global `$errors` (`user_email` errors with `form-field` data).
    pub errors: WpError,
    /// The value `$_POST['email']` was reset to (the current address), when it was.
    pub email_override: Option<String>,
}

/// `send_confirmation_on_profile_email( $user_id )` (admin-filters.php, on
/// `personal_options_update`): when the current user submits a new e-mail address
/// (`$_POST['email']`), stores `_new_email` and sends the "[%s] Email Change Request" message.
/// Returns PHP's `false` (not the current user) as `Ok(Some(false))`, otherwise `Ok(None)`.
/// Hook: `new_user_email_content`. Errors and the `$_POST['email']` rewrite land in
/// [`ProfileEmailState`].
pub fn send_confirmation_on_profile_email(ctx: &Ctx, user_id: u64) -> RfResult<Option<bool>> {
    let user_id = if user_id == 0 {
        ctx.req.post.get("user_id").map(rf_core::php::absint).unwrap_or(0)
    } else {
        user_id
    };
    let current = ctx.current_user_id();
    if current == 0 || current != user_id {
        return Ok(Some(false));
    }
    let Some(current_user) = auth_user(ctx, current)? else { return Ok(Some(false)) };
    let posted = ctx.req.post.get("email").map(to_php_string).unwrap_or_default();
    if current_user.user_email == posted {
        return Ok(None);
    }
    let st = ctx.st::<ProfileEmailState>();
    if rf_formatting::sanitize::is_email(ctx, &posted).is_none() {
        let mut s = st.borrow_mut();
        s.errors.add(
            "user_email",
            __(ctx, "<strong>Error:</strong> The email address is not correct."),
            Some(json!({"form-field": "email"})),
        );
        s.email_override = Some(current_user.user_email.clone());
        return Ok(None);
    }
    if rf_models::users::email_exists(ctx, &posted)?.is_some() {
        {
            let mut s = st.borrow_mut();
            s.errors.add(
                "user_email",
                __(ctx, "<strong>Error:</strong> The email address is already used."),
                Some(json!({"form-field": "email"})),
            );
            s.email_override = Some(current_user.user_email.clone());
        }
        rf_models::users::delete_user_meta(ctx, current, "_new_email", None)?;
        return Ok(None);
    }
    let hash = rf_core::util::md5_hex(
        format!("{posted}{}{}", ctx.time(), rf_core::util::wp_rand(0, 4_294_967_295)).as_bytes(),
    );
    let new_user_email = json!({"hash": hash, "newemail": posted});
    rf_models::users::update_user_meta(ctx, current, "_new_email", new_user_email.clone())?;
    let sitename = blogname_decoded(ctx);
    let email_text = __(
        ctx,
        "Howdy ###USERNAME###,\n\nYou recently requested to have the email address on your account changed.\n\nIf this is correct, please click on the following link to change it:\n###ADMIN_URL###\n\nYou can safely ignore and delete this email if you do not want to\ntake this action.\n\nThis email has been sent to ###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
    );
    let content = apply_filters_str(ctx, "new_user_email_content", email_text, &[new_user_email]);
    let content = content
        .replace("###USERNAME###", &current_user.user_login)
        .replace("###ADMIN_URL###", &esc_url(ctx, &self_admin_url(ctx, &format!("profile.php?newuseremail={hash}"))))
        .replace("###EMAIL###", &posted)
        .replace("###SITENAME###", &sitename)
        .replace("###SITEURL###", &home_url(ctx, ""));
    wp_mail(
        ctx,
        &json!(posted),
        &sprintf(&__(ctx, "[%s] Email Change Request"), &[&sitename]),
        &content,
        &json!(""),
        &json!([]),
    );
    st.borrow_mut().email_override = Some(current_user.user_email);
    Ok(None)
}

/// `update_option_new_admin_email( $old_value, $value )` (wp-admin/includes/misc.php, on
/// `add_option_new_admin_email` / `update_option_new_admin_email`): stores `adminhash` and
/// mails the confirmation link to the new address. Hooks: `new_admin_email_content`,
/// `new_admin_email_subject`.
pub fn update_option_new_admin_email(ctx: &Ctx, _old_value: &Value, value: &str) -> RfResult<()> {
    if get_option_str(ctx, "admin_email") == value || rf_formatting::sanitize::is_email(ctx, value).is_none() {
        return Ok(());
    }
    let hash = rf_core::util::md5_hex(format!("{value}{}{}", ctx.time(), rf_core::util::wp_rand(0, 4_294_967_295)).as_bytes());
    let new_admin_email = json!({"hash": hash, "newemail": value});
    rf_core::options::update_option(ctx, "adminhash", new_admin_email.clone(), Some(false))?;
    let switched = rf_l10n::switch_to_user_locale(ctx, ctx.current_user_id());
    let email_text = __(
        ctx,
        "Howdy,\n\nA site administrator (###USERNAME###) recently requested to have the\nadministration email address changed on this site:\n###SITEURL###\n\nTo confirm this change, please click on the following link:\n###ADMIN_URL###\n\nYou can safely ignore and delete this email if you do not want to\ntake this action.\n\nThis email has been sent to ###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
    );
    let content = apply_filters_str(ctx, "new_admin_email_content", email_text, &[new_admin_email]);
    let user_login = auth_user(ctx, ctx.current_user_id())?.map(|u| u.user_login).unwrap_or_default();
    let content = content
        .replace("###USERNAME###", &user_login)
        .replace("###ADMIN_URL###", &esc_url(ctx, &self_admin_url(ctx, &format!("options.php?adminhash={hash}"))))
        .replace("###EMAIL###", value)
        .replace("###SITENAME###", &blogname_decoded(ctx))
        .replace("###SITEURL###", &home_url(ctx, ""));
    let site_title = if get_option_str(ctx, "blogname").is_empty() {
        rf_formatting::url::wp_parse_url(&home_url(ctx, "")).and_then(|p| p.host).unwrap_or_default()
    } else {
        blogname_decoded(ctx)
    };
    let subject = sprintf(&__(ctx, "[%s] New Admin Email Address"), &[&site_title]);
    let subject = apply_filters_str(ctx, "new_admin_email_subject", subject, &[]);
    wp_mail(ctx, &json!(value), &subject, &content, &json!(""), &json!([]));
    restore_locale(ctx, switched);
    Ok(())
}

// ---------------------------------------------------------------------------------------
// retrieve_password() — translated.
// ---------------------------------------------------------------------------------------

/// `retrieve_password( $user_login )` (wp-includes/user.php) with translated strings (the
/// rf-auth version keeps them in English): looks the user up by e-mail or login, creates a
/// reset key and mails the reset link through [`wp_mail`], inside the user's locale.
/// `user_login = ""` reads `$_POST['user_login']`. `Ok(Ok(()))` is PHP's `true`.
///
/// Hooks: `lostpassword_user_data`, `lostpassword_post`, `lostpassword_errors`,
/// `send_retrieve_password_email`, `retrieve_password_title`, `retrieve_password_message`,
/// `retrieve_password_notification_email`.
pub fn retrieve_password(ctx: &Ctx, user_login: &str) -> RfResult<Result<(), WpError>> {
    let mut errors = WpError::default();
    let mut login = user_login.to_string();
    if (login.is_empty() || login == "0")
        && let Some(p) = ctx.req.post.get("user_login").and_then(Value::as_str).filter(|p| !p.is_empty() && *p != "0") {
            login = p.to_string();
        }
    let login = crate::util::php_trim(&login).to_string();
    let mut user_data: Option<AuthUser> = None;
    if login.is_empty() || login == "0" {
        errors.add("empty_username", __(ctx, "<strong>Error:</strong> Please enter a username or email address."), None);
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
    let ud_value = |u: &Option<AuthUser>| u.as_ref().map(AuthUser::to_value).unwrap_or(Value::Bool(false));
    let v = apply_filters(
        ctx,
        "lostpassword_user_data",
        ud_value(&user_data),
        &[rf_auth::users::wp_error_to_value(&errors)],
    );
    if rf_core::hooks::has_filter(ctx, "lostpassword_user_data") {
        user_data = AuthUser::from_value(&v);
    }
    do_action(ctx, "lostpassword_post", &[rf_auth::users::wp_error_to_value(&errors), ud_value(&user_data)]);
    let v = apply_filters(ctx, "lostpassword_errors", rf_auth::users::wp_error_to_value(&errors), &[ud_value(&user_data)]);
    if let Some(e) = rf_auth::users::wp_error_from_value(&v) {
        errors = e;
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
    if !apply_filters_bool(ctx, "send_retrieve_password_email", true, &[json!(login), user.to_value()]) {
        return Ok(Ok(()));
    }
    let user_login = user.user_login.clone();
    let key = match rf_auth::reset::get_password_reset_key(ctx, Some(&user))? {
        Ok(k) => k,
        Err(e) => return Ok(Err(e)),
    };
    let locale = rf_l10n::get_user_locale(ctx, user.id);
    let switched = rf_l10n::switch_to_user_locale(ctx, user.id);
    let site_name = blogname_decoded(ctx);
    let mut message = __(ctx, "Someone has requested a password reset for the following account:") + "\r\n\r\n";
    message += &(sprintf(&__(ctx, "Site Name: %s"), &[&site_name]) + "\r\n\r\n");
    message += &(sprintf(&__(ctx, "Username: %s"), &[&user_login]) + "\r\n\r\n");
    message += &(__(ctx, "If this was a mistake, ignore this email and nothing will happen.") + "\r\n\r\n");
    message += &(__(ctx, "To reset your password, visit the following address:") + "\r\n\r\n");
    message += &format!(
        "{}&wp_lang={locale}\r\n\r\n",
        crate::util::network_site_url(
            ctx,
            &format!("wp-login.php?login={}&key={key}&action=rp", rf_core::util::rawurlencode(&user_login)),
            Some("login"),
        )
    );
    if !ctx.is_user_logged_in() && !ctx.req.remote_addr.is_empty() {
        message += &(sprintf(
            &__(ctx, "This password reset request originated from the IP address %s."),
            &[&ctx.req.remote_addr],
        ) + "\r\n");
    }
    let title = sprintf(&__(ctx, "[%s] Password Reset"), &[&site_name]);
    let title = apply_filters(ctx, "retrieve_password_title", json!(title), &[json!(user_login), user.to_value()]);
    let message = apply_filters(
        ctx,
        "retrieve_password_message",
        json!(message),
        &[json!(key), json!(user_login), user.to_value()],
    );
    if !rf_core::php::truthy(&message) {
        restore_locale(ctx, switched);
        return Ok(Ok(()));
    }
    let defaults = json!({"to": user.user_email, "subject": title, "message": message, "headers": ""});
    let notification = apply_filters(
        ctx,
        "retrieve_password_notification_email",
        defaults.clone(),
        &[json!(key), json!(user_login), user.to_value()],
    );
    restore_locale(ctx, switched);
    // array_merge( $defaults, $notification_email ), then the first four values in order.
    let mut merged = defaults.as_object().cloned().unwrap_or_default();
    if let Value::Object(m) = notification {
        for (k, v) in m {
            merged.insert(k, v);
        }
    }
    let vals: Vec<Value> = merged.into_iter().map(|(_, v)| v).collect();
    let get = |i: usize| vals.get(i).cloned().unwrap_or(json!(""));
    let subject = specialchars_decode(&to_php_string(&get(1)));
    if !wp_mail(ctx, &get(0), &subject, &to_php_string(&get(2)), &get(3), &json!([])) {
        errors.add(
            "retrieve_password_email_failure",
            sprintf(
                &__(ctx, "<strong>Error:</strong> The email could not be sent. Your site may not be correctly configured to send emails. <a href=\"%s\">Get support for resetting your password</a>."),
                &[&esc_url(ctx, &__(ctx, "https://wordpress.org/documentation/article/reset-your-password/"))],
            ),
            None,
        );
        return Ok(Err(errors));
    }
    Ok(Ok(()))
}
