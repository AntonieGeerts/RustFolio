//! Personal data requests (`user_request` posts) of `wp-includes/user.php`:
//! `WP_User_Request`, `wp_get_user_request()`, `wp_create_user_request()`,
//! `wp_user_request_action_description()`, `wp_send_user_request()`,
//! `wp_generate_user_request_key()`, `wp_validate_user_request_key()`,
//! `_wp_privacy_account_request_confirmed()`, `_wp_privacy_account_request_confirmed_message()`
//! and `_wp_privacy_send_request_confirmation_notification()`.

use crate::mail::wp_mail;
use crate::user::{blogname_decoded, restore_locale};
use crate::util::{__, sanitize_url, sprintf, str_replace_all};
use rf_core::hooks::{apply_filters, apply_filters_i64, apply_filters_str};
use rf_core::links::{admin_url, home_url, wp_login_url};
use rf_core::php::truthy;
use rf_core::{Ctx, RfResult, Value, WpError, json};

/// `WP_User_Request`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WpUserRequest {
    pub id: u64,
    pub user_id: u64,
    pub email: String,
    pub action_name: String,
    pub status: String,
    pub created_timestamp: i64,
    pub modified_timestamp: i64,
    pub confirmed_timestamp: i64,
    pub completed_timestamp: i64,
    pub request_data: Value,
    pub confirm_key: String,
}

impl WpUserRequest {
    /// The object as filters see it.
    pub fn to_value(&self) -> Value {
        json!({
            "__class": "WP_User_Request",
            "ID": self.id,
            "user_id": self.user_id,
            "email": self.email,
            "action_name": self.action_name,
            "status": self.status,
            "created_timestamp": self.created_timestamp,
            "modified_timestamp": self.modified_timestamp,
            "confirmed_timestamp": self.confirmed_timestamp,
            "completed_timestamp": self.completed_timestamp,
            "request_data": self.request_data,
            "confirm_key": self.confirm_key,
        })
    }
}

/// PHP `strtotime()` of a `Y-m-d H:i:s` GMT column (0 when unparsable).
fn strtotime_gmt(s: &str) -> i64 {
    if s == "0000-00-00 00:00:00" {
        return -62_169_984_000;
    }
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").map(|d| d.and_utc().timestamp()).unwrap_or(0)
}

fn meta_int(ctx: &Ctx, id: u64, key: &str) -> RfResult<i64> {
    Ok(rf_core::php::value_intval(&rf_models::meta::get_post_meta(ctx, id, key, true)?))
}

/// `_wp_privacy_action_request_types()`.
pub fn _wp_privacy_action_request_types() -> [&'static str; 2] {
    ["export_personal_data", "remove_personal_data"]
}

/// `wp_get_user_request( $request_id )`: `None` for PHP's `false`.
pub fn wp_get_user_request(ctx: &Ctx, request_id: u64) -> RfResult<Option<WpUserRequest>> {
    let Some(post) = rf_models::posts::get_post(ctx, request_id)? else { return Ok(None) };
    if post.post_type != "user_request" {
        return Ok(None);
    }
    Ok(Some(WpUserRequest {
        id: post.id,
        user_id: post.post_author,
        email: post.post_title.clone(),
        action_name: post.post_name.clone(),
        status: post.post_status.clone(),
        created_timestamp: strtotime_gmt(&post.post_date_gmt),
        modified_timestamp: strtotime_gmt(&post.post_modified_gmt),
        confirmed_timestamp: meta_int(ctx, post.id, "_wp_user_request_confirmed_timestamp")?,
        completed_timestamp: meta_int(ctx, post.id, "_wp_user_request_completed_timestamp")?,
        request_data: serde_json::from_str(&post.post_content).unwrap_or(Value::Null),
        confirm_key: post.post_password.clone(),
    }))
}

/// `wp_user_request_action_description( $action_name )`. Hook: `user_request_action_description`.
pub fn wp_user_request_action_description(ctx: &Ctx, action_name: &str) -> String {
    let description = match action_name {
        "export_personal_data" => __(ctx, "Export Personal Data"),
        "remove_personal_data" => __(ctx, "Erase Personal Data"),
        _ => sprintf(&__(ctx, "Confirm the \"%s\" action"), &[action_name]),
    };
    apply_filters_str(ctx, "user_request_action_description", &description, &[json!(action_name)])
}

/// `wp_create_user_request( $email_address, $action_name, $request_data, $status )`.
pub fn wp_create_user_request(
    ctx: &Ctx,
    email_address: &str,
    action_name: &str,
    request_data: &Value,
    status: &str,
) -> RfResult<Result<u64, WpError>> {
    let email_address = rf_formatting::sanitize::sanitize_email(ctx, email_address);
    let action_name = rf_formatting::sanitize::sanitize_key(ctx, action_name);
    if rf_formatting::sanitize::is_email(ctx, &email_address).is_none() {
        return Ok(Err(WpError::new("invalid_email", __(ctx, "Invalid email address."))));
    }
    if !_wp_privacy_action_request_types().contains(&action_name.as_str()) {
        return Ok(Err(WpError::new("invalid_action", __(ctx, "Invalid action name."))));
    }
    if !matches!(status, "pending" | "confirmed") {
        return Ok(Err(WpError::new("invalid_status", __(ctx, "Invalid request status."))));
    }
    let user_id = rf_auth::users::get_user_by(ctx, "email", &email_address)?.map(|u| u.id).unwrap_or(0);

    // Check for duplicates (the WP_Query of the PHP function).
    let db = ctx.db();
    let dup = db.get_var(
        &format!(
            "SELECT COUNT(*) FROM {} WHERE post_type = 'user_request' AND post_name = ? AND post_title = ? AND post_status IN ('request-pending', 'request-confirmed')",
            db.posts()
        ),
        (action_name.clone(), email_address.clone()),
    )?;
    if dup.is_some_and(|n| n != "0") {
        return Ok(Err(WpError::new(
            "duplicate_request",
            __(ctx, "An incomplete personal data request for this email address already exists."),
        )));
    }
    let postarr = json!({
        "post_author": user_id,
        "post_name": action_name,
        "post_title": email_address,
        "post_content": rf_core::util::wp_json_encode(request_data),
        "post_status": format!("request-{status}"),
        "post_type": "user_request",
        "post_date": rf_models::posts::time::current_time_mysql(ctx, false),
        "post_date_gmt": rf_models::posts::time::current_time_mysql(ctx, true),
    });
    rf_models::posts::insert::wp_insert_post(ctx, &postarr, true)
}

/// `wp_generate_user_request_key( $request_id )`: stores the hashed key and returns it.
pub fn wp_generate_user_request_key(ctx: &Ctx, request_id: u64) -> RfResult<String> {
    let key = rf_auth::password::wp_generate_password(ctx, 20, false, false);
    rf_models::posts::insert::wp_update_post(
        ctx,
        &json!({
            "ID": request_id,
            "post_status": "request-pending",
            "post_password": rf_auth::password::wp_fast_hash(&key),
        }),
        true,
    )?
    .ok();
    Ok(key)
}

/// `wp_validate_user_request_key( $request_id, $key )`. Hook: `user_request_key_expiration`.
pub fn wp_validate_user_request_key(ctx: &Ctx, request_id: u64, key: &str) -> RfResult<Result<(), WpError>> {
    let request = wp_get_user_request(ctx, request_id)?;
    let invalid = || WpError::new("invalid_request", __(ctx, "Invalid personal data request."));
    let Some(request) = request else { return Ok(Err(invalid())) };
    if request.confirm_key.is_empty() || request.confirm_key == "0" || request.modified_timestamp == 0 {
        return Ok(Err(invalid()));
    }
    if !matches!(request.status.as_str(), "request-pending" | "request-failed") {
        return Ok(Err(WpError::new("expired_request", __(ctx, "This personal data request has expired."))));
    }
    if key.is_empty() || key == "0" {
        return Ok(Err(WpError::new(
            "missing_key",
            __(ctx, "The confirmation key is missing from this personal data request."),
        )));
    }
    let duration = apply_filters_i64(ctx, "user_request_key_expiration", rf_auth::constants::DAY_IN_SECONDS, &[]);
    let expiration_time = request.modified_timestamp + duration;
    if !rf_auth::password::wp_verify_fast_hash(key, &request.confirm_key) {
        return Ok(Err(WpError::new(
            "invalid_key",
            __(ctx, "The confirmation key is invalid for this personal data request."),
        )));
    }
    if expiration_time == 0 || ctx.time() > expiration_time {
        return Ok(Err(WpError::new(
            "expired_key",
            __(ctx, "The confirmation key has expired for this personal data request."),
        )));
    }
    Ok(Ok(()))
}

/// `wp_send_user_request( $request_id )`: emails the confirmation link. Hooks:
/// `user_request_action_email_subject`, `user_request_action_email_content`,
/// `user_request_action_email_headers`.
pub fn wp_send_user_request(ctx: &Ctx, request_id: u64) -> RfResult<Result<(), WpError>> {
    let Some(mut request) = wp_get_user_request(ctx, request_id)? else {
        return Ok(Err(WpError::new("invalid_request", __(ctx, "Invalid personal data request."))));
    };
    let switched = if request.user_id != 0 {
        rf_l10n::switch_to_user_locale(ctx, request.user_id)
    } else {
        let l = rf_l10n::get_locale(ctx);
        rf_l10n::switch_to_locale(ctx, &l)
    };
    request.confirm_key = wp_generate_user_request_key(ctx, request_id)?;
    let description = wp_user_request_action_description(ctx, &request.action_name);
    let confirm_url = rf_core::util::add_query_arg(
        &[
            ("action", Some("confirmaction")),
            ("request_id", Some(request_id.to_string().as_str())),
            ("confirm_key", Some(request.confirm_key.as_str())),
        ],
        &wp_login_url(ctx, "", false),
    );
    let sitename = blogname_decoded(ctx);
    let siteurl = home_url(ctx, "");
    let email_data = json!({
        "request": request.to_value(),
        "email": request.email,
        "description": description,
        "confirm_url": confirm_url,
        "sitename": sitename,
        "siteurl": siteurl,
    });
    let subject = sprintf(&__(ctx, "[%1$s] Confirm Action: %2$s"), &[&sitename, &description]);
    let subject = apply_filters_str(ctx, "user_request_action_email_subject", &subject, &[json!(sitename), email_data.clone()]);
    let content = __(
        ctx,
        "Howdy,\n\nA request has been made to perform the following action on your account:\n\n     ###DESCRIPTION###\n\nTo confirm this, please click on the following link:\n###CONFIRM_URL###\n\nYou can safely ignore and delete this email if you do not want to\ntake this action.\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
    );
    let content = apply_filters_str(ctx, "user_request_action_email_content", &content, std::slice::from_ref(&email_data));
    let content = str_replace_all(
        &content,
        &[
            ("###DESCRIPTION###", &description),
            ("###CONFIRM_URL###", &sanitize_url(ctx, &confirm_url)),
            ("###EMAIL###", &request.email),
            ("###SITENAME###", &sitename),
            ("###SITEURL###", &sanitize_url(ctx, &siteurl)),
        ],
    );
    let headers = apply_filters(
        ctx,
        "user_request_action_email_headers",
        json!(""),
        &[json!(subject), json!(content), json!(request_id), email_data],
    );
    let sent = wp_mail(ctx, &json!(request.email), &subject, &content, &headers, &json!([]));
    restore_locale(ctx, switched);
    if !sent {
        return Ok(Err(WpError::new(
            "privacy_email_error",
            __(ctx, "Unable to send personal data export confirmation email."),
        )));
    }
    Ok(Ok(()))
}

/// `_wp_privacy_account_request_confirmed( $request_id )` (hooked to
/// `user_request_action_confirmed`): marks the request confirmed.
pub fn _wp_privacy_account_request_confirmed(ctx: &Ctx, request_id: u64) -> RfResult<()> {
    let Some(request) = wp_get_user_request(ctx, request_id)? else { return Ok(()) };
    if !matches!(request.status.as_str(), "request-pending" | "request-failed") {
        return Ok(());
    }
    rf_models::meta::update_post_meta(ctx, request_id, "_wp_user_request_confirmed_timestamp", json!(ctx.time()), &json!(""))?;
    let _ = rf_models::posts::insert::wp_update_post(ctx, &json!({"ID": request_id, "post_status": "request-confirmed"}), true)?;
    Ok(())
}

/// `_wp_privacy_send_request_confirmation_notification( $request_id )` (hooked to
/// `user_request_action_confirmed` at 12): emails the admin once per request. Hooks:
/// `user_request_confirmed_email_to`, `user_request_confirmed_email_subject`,
/// `user_confirmed_action_email_content` (deprecated), `user_request_confirmed_email_content`,
/// `user_request_confirmed_email_headers`.
pub fn _wp_privacy_send_request_confirmation_notification(ctx: &Ctx, request_id: u64) -> RfResult<()> {
    let Some(request) = wp_get_user_request(ctx, request_id)? else { return Ok(()) };
    if request.status != "request-confirmed" {
        return Ok(());
    }
    if truthy(&rf_models::meta::get_post_meta(ctx, request_id, "_wp_admin_notified", true)?) {
        return Ok(());
    }
    // PHP leaves `$manage_url` undefined (null) for other actions.
    let manage_url = match request.action_name.as_str() {
        "export_personal_data" => admin_url(ctx, "export-personal-data.php"),
        "remove_personal_data" => admin_url(ctx, "erase-personal-data.php"),
        _ => String::new(),
    };
    let action_description = wp_user_request_action_description(ctx, &request.action_name);
    let admin_email = apply_filters(
        ctx,
        "user_request_confirmed_email_to",
        rf_core::options::get_site_option(ctx, "admin_email", Value::Bool(false)),
        &[request.to_value()],
    );
    let sitename = blogname_decoded(ctx);
    let siteurl = home_url(ctx, "");
    let email_data = json!({
        "request": request.to_value(),
        "user_email": request.email,
        "description": action_description,
        "manage_url": manage_url,
        "sitename": sitename,
        "siteurl": siteurl,
        "admin_email": admin_email,
    });
    let subject = sprintf(&__(ctx, "[%1$s] Action Confirmed: %2$s"), &[&sitename, &action_description]);
    let subject = apply_filters_str(ctx, "user_request_confirmed_email_subject", &subject, &[json!(sitename), email_data.clone()]);
    let content = __(
        ctx,
        "Howdy,\n\nA user data privacy request has been confirmed on ###SITENAME###:\n\nUser: ###USER_EMAIL###\nRequest: ###DESCRIPTION###\n\nYou can view and manage these data privacy requests here:\n\n###MANAGE_URL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
    );
    // apply_filters_deprecated( 'user_confirmed_action_email_content', ... ).
    let content = apply_filters_str(ctx, "user_confirmed_action_email_content", &content, std::slice::from_ref(&email_data));
    let content = apply_filters_str(ctx, "user_request_confirmed_email_content", &content, std::slice::from_ref(&email_data));
    let content = str_replace_all(
        &content,
        &[
            ("###SITENAME###", &sitename),
            ("###USER_EMAIL###", &request.email),
            ("###DESCRIPTION###", &action_description),
            ("###MANAGE_URL###", &sanitize_url(ctx, &manage_url)),
            ("###SITEURL###", &sanitize_url(ctx, &siteurl)),
        ],
    );
    let headers = apply_filters(
        ctx,
        "user_request_confirmed_email_headers",
        json!(""),
        &[json!(subject), json!(content), json!(request_id), email_data],
    );
    if wp_mail(ctx, &admin_email, &subject, &content, &headers, &json!([])) {
        rf_models::meta::update_post_meta(ctx, request_id, "_wp_admin_notified", json!(true), &json!(""))?;
    }
    Ok(())
}

/// `_wp_privacy_account_request_confirmed_message( $request_id )`. Hook:
/// `user_request_action_confirmed_message`.
pub fn _wp_privacy_account_request_confirmed_message(ctx: &Ctx, request_id: u64) -> RfResult<String> {
    let request = wp_get_user_request(ctx, request_id)?;
    let mut message = format!("<p class=\"success\">{}</p>", __(ctx, "Action has been confirmed."));
    message += &format!(
        "<p>{}</p>",
        __(ctx, "The site administrator has been notified and will fulfill your request as soon as possible.")
    );
    if let Some(r) = request.as_ref().filter(|r| _wp_privacy_action_request_types().contains(&r.action_name.as_str())) {
        if r.action_name == "export_personal_data" {
            message = format!("<p class=\"success\">{}</p>", __(ctx, "Thanks for confirming your export request."));
            message += &format!(
                "<p>{}</p>",
                __(ctx, "The site administrator has been notified. You will receive a link to download your export via email when they fulfill your request.")
            );
        } else if r.action_name == "remove_personal_data" {
            message = format!("<p class=\"success\">{}</p>", __(ctx, "Thanks for confirming your erasure request."));
            message += &format!(
                "<p>{}</p>",
                __(ctx, "The site administrator has been notified. You will receive an email confirmation when they erase your data.")
            );
        }
    }
    Ok(apply_filters_str(ctx, "user_request_action_confirmed_message", &message, &[json!(request_id)]))
}

/// `_wp_privacy_send_erasure_fulfillment_notification( $request_id )` (admin-filters.php,
/// on `wp_privacy_personal_data_erased`): tells the requester that their erasure request was
/// completed. Hooks: `user_erasure_fulfillment_email_to`,
/// `user_erasure_complete_email_subject` (deprecated), `user_erasure_fulfillment_email_subject`,
/// `user_confirmed_action_email_content` (deprecated), `user_erasure_fulfillment_email_content`,
/// `user_erasure_complete_email_headers` (deprecated), `user_erasure_fulfillment_email_headers`.
pub fn _wp_privacy_send_erasure_fulfillment_notification(ctx: &Ctx, request_id: u64) -> RfResult<()> {
    let Some(request) = wp_get_user_request(ctx, request_id)? else { return Ok(()) };
    if request.status != "request-completed" {
        return Ok(());
    }
    if truthy(&rf_models::meta::get_post_meta(ctx, request_id, "_wp_user_notified", true)?) {
        return Ok(());
    }
    let switched = if request.user_id != 0 {
        rf_l10n::switch_to_user_locale(ctx, request.user_id)
    } else {
        let l = rf_l10n::get_locale(ctx);
        rf_l10n::switch_to_locale(ctx, &l)
    };
    let user_email = apply_filters(ctx, "user_erasure_fulfillment_email_to", json!(request.email), &[request.to_value()]);
    let privacy_policy_url = crate::template::get_privacy_policy_url(ctx);
    let sitename = blogname_decoded(ctx);
    let siteurl = home_url(ctx, "");
    let email_data = json!({
        "request": request.to_value(),
        "message_recipient": user_email,
        "privacy_policy_url": privacy_policy_url,
        "sitename": sitename,
        "siteurl": siteurl,
    });
    let subject = sprintf(&__(ctx, "[%s] Erasure Request Fulfilled"), &[&sitename]);
    let subject = apply_filters_str(
        ctx,
        "user_erasure_complete_email_subject",
        &subject,
        &[json!(sitename), email_data.clone()],
    );
    let subject = apply_filters_str(
        ctx,
        "user_erasure_fulfillment_email_subject",
        &subject,
        &[json!(sitename), email_data.clone()],
    );
    let content = if privacy_policy_url.is_empty() {
        __(
            ctx,
            "Howdy,\n\nYour request to erase your personal data on ###SITENAME### has been completed.\n\nIf you have any follow-up questions or concerns, please contact the site administrator.\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
        )
    } else {
        __(
            ctx,
            "Howdy,\n\nYour request to erase your personal data on ###SITENAME### has been completed.\n\nIf you have any follow-up questions or concerns, please contact the site administrator.\n\nFor more information, you can also read our privacy policy: ###PRIVACY_POLICY_URL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###",
        )
    };
    let content = apply_filters_str(ctx, "user_confirmed_action_email_content", &content, std::slice::from_ref(&email_data));
    let content = apply_filters_str(ctx, "user_erasure_fulfillment_email_content", &content, std::slice::from_ref(&email_data));
    let content = str_replace_all(
        &content,
        &[
            ("###SITENAME###", &sitename),
            ("###PRIVACY_POLICY_URL###", &privacy_policy_url),
            ("###SITEURL###", &sanitize_url(ctx, &siteurl)),
        ],
    );
    let header_args = [json!(subject), json!(content), json!(request_id), email_data];
    let headers = apply_filters(ctx, "user_erasure_complete_email_headers", json!(""), &header_args);
    let headers = apply_filters(ctx, "user_erasure_fulfillment_email_headers", headers, &header_args);
    let sent = wp_mail(ctx, &user_email, &subject, &content, &headers, &json!([]));
    restore_locale(ctx, switched);
    if sent {
        rf_models::meta::update_post_meta(ctx, request_id, "_wp_user_notified", json!(true), &json!(""))?;
    }
    Ok(())
}
