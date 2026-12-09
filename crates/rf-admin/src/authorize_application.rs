//! `wp-admin/authorize-application.php` (the no-JS application-password authorization flow)
//! and its validators from wp-admin/includes/user.php.

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::template::{NoticeArgs, get_submit_button_attrs, wp_admin_notice};
use crate::util::*;
use rf_auth::app_passwords::ApplicationPasswords;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::to_php_string;
use rf_core::util::add_query_arg;
use rf_core::{Ctx, Response, RfResult, Value, WpError, json};

/// `wp_is_uuid( $uuid )` (any version).
pub fn wp_is_uuid(uuid: &str) -> bool {
    regex::Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap().is_match(uuid)
}

/// `wp_is_authorize_application_redirect_url_valid( $url )`.
#[allow(clippy::result_large_err)]
pub fn wp_is_authorize_application_redirect_url_valid(ctx: &Ctx, url: &str) -> Result<(), WpError> {
    if url.is_empty() || url == "0" {
        return Ok(());
    }
    let invalid = || WpError::new("invalid_redirect_url_format", __(ctx, "Invalid URL format."));
    if !regex::Regex::new(r"^[a-zA-Z][a-zA-Z0-9+.-]*:").unwrap().is_match(url) {
        return Err(invalid());
    }
    let bad = apply_filters(ctx, "wp_authorize_application_redirect_url_invalid_protocols", json!(["javascript", "data"]), &[json!(url)]);
    let bad: Vec<String> = match &bad {
        Value::Array(a) => a.iter().map(|v| to_php_string(v).to_lowercase()).collect(),
        Value::Object(m) => m.values().map(|v| to_php_string(v).to_lowercase()).collect(),
        _ => Vec::new(),
    };
    let parts = rf_formatting::url::wp_parse_url(url);
    let scheme = parts.as_ref().and_then(|p| p.scheme.clone()).unwrap_or_default();
    let host = parts.as_ref().and_then(|p| p.host.clone()).unwrap_or_default();
    let is_local = rf_auth::request::wp_get_environment_type(ctx) == "local";
    if host.is_empty() || host == "0" || scheme.is_empty() || scheme == "0" || bad.contains(&scheme.to_lowercase()) {
        return Err(invalid());
    }
    let is_loopback = ["127.0.0.1", "[::1]"].contains(&host.to_lowercase().as_str());
    if scheme == "http" && !is_local && !is_loopback {
        return Err(WpError::new("invalid_redirect_scheme", __(ctx, "The URL must be served over a secure connection.")));
    }
    Ok(())
}

/// The `$request` array of the screen (`compact( 'app_name', 'app_id', 'success_url', 'reject_url' )`).
#[derive(Clone, Debug, Default)]
pub struct AuthorizeRequest {
    pub app_name: String,
    pub app_id: String,
    pub success_url: Option<String>,
    pub reject_url: Option<String>,
}

impl AuthorizeRequest {
    fn to_value(&self) -> Value {
        json!({"app_name": self.app_name, "app_id": self.app_id, "success_url": self.success_url, "reject_url": self.reject_url})
    }
}

/// `wp_is_authorize_application_password_request_valid( $request, $user )`: the error
/// messages (empty when valid). `isset()` is false for the `null` URLs.
pub fn wp_is_authorize_application_password_request_valid(ctx: &Ctx, request: &AuthorizeRequest, user_id: u64) -> Vec<String> {
    let mut errors: Vec<(String, String)> = Vec::new();
    for url in [&request.success_url, &request.reject_url].into_iter().flatten() {
        if let Err(e) = wp_is_authorize_application_redirect_url_valid(ctx, url) {
            errors.push((e.get_error_code().to_string(), e.get_error_message().to_string()));
        }
    }
    if !request.app_id.is_empty() && request.app_id != "0" && !wp_is_uuid(&request.app_id) {
        errors.push(("invalid_app_id".into(), __(ctx, "The application ID must be a UUID.")));
    }
    // The `WP_Error` is passed as `{code: [messages]}`; callbacks cannot add to it here.
    let mut err_map = rf_core::Map::new();
    for (code, msg) in &errors {
        let entry = err_map.entry(code.clone()).or_insert_with(|| json!([]));
        if let Value::Array(a) = entry {
            a.push(json!(msg));
        }
    }
    do_action(ctx, "wp_authorize_application_password_request_errors", &[Value::Object(err_map), request.to_value(), json!(user_id)]);
    errors.into_iter().map(|(_, m)| m).collect()
}

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

fn nonempty(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.is_empty() && s != "0")
}

/// `wp-admin/authorize-application.php`.
pub fn authorize_application_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let mut error: Option<WpError> = None;
    let mut new_password = String::new();
    let user_id = ctx.current_user_id();
    let user_login = rf_models::users::get_userdata(ctx, user_id)?.map(|u| u.user_login).unwrap_or_default();

    if post(ctx, "action").as_deref() == Some("authorize_application_password") {
        check_admin_referer(ctx, "authorize_application_password", "_wpnonce")?;
        let success_url = post(ctx, "success_url").unwrap_or_default();
        let reject_url = post(ctx, "reject_url").unwrap_or_default();
        let app_name = post(ctx, "app_name").unwrap_or_default();
        let app_id = post(ctx, "app_id").unwrap_or_default();
        let mut redirect = String::new();
        if post_isset(ctx, "reject") {
            redirect = if nonempty(Some(reject_url.clone())).is_some() { reject_url } else { admin_url(ctx, "") };
        } else if post_isset(ctx, "approve") {
            match ApplicationPasswords::create_new_application_password(ctx, user_id, &json!({"name": app_name, "app_id": app_id}))? {
                Err(e) => error = Some(e),
                Ok((pw, _)) => {
                    new_password = pw;
                    if nonempty(Some(success_url.clone())).is_some() {
                        let enc = rf_core::util::urlencode;
                        redirect = add_query_arg(
                            &[
                                ("site_url", Some(&enc(&rf_core::links::site_url(ctx, "")))),
                                ("user_login", Some(&enc(&user_login))),
                                ("password", Some(&enc(&new_password))),
                            ],
                            &success_url,
                        );
                    }
                }
            }
        }
        if !redirect.is_empty() {
            return Err(redirect_exit(ctx, &redirect));
        }
    }

    let title = __(ctx, "Authorize Application");
    crate::state::set_title(ctx, &title);
    let app_name = nonempty(req(ctx, "app_name")).unwrap_or_default();
    let app_id = nonempty(req(ctx, "app_id")).unwrap_or_default();
    let success_url = nonempty(req(ctx, "success_url"));
    let reject_url = if let Some(r) = nonempty(req(ctx, "reject_url")) {
        Some(r)
    } else {
        success_url.as_ref().map(|s| add_query_arg(&[("success", Some("false"))], s))
    };
    let request = AuthorizeRequest { app_name: app_name.clone(), app_id: app_id.clone(), success_url: success_url.clone(), reject_url: reject_url.clone() };
    let errors = wp_is_authorize_application_password_request_valid(ctx, &request, user_id);
    let cannot = __(ctx, "Cannot Authorize Application");
    if !errors.is_empty() {
        let msg = format!("{} {}", __(ctx, "The Authorize Application request is not allowed."), errors.join(" "));
        return Err(rf_auth::die::wp_die(ctx, msg.as_str(), &cannot, rf_auth::die::DieArgs::default()));
    }
    let back = || match &reject_url {
        Some(r) => add_query_arg(&[("error", Some("disabled"))], r),
        None => admin_url(ctx, ""),
    };
    let die501 = |msg: &str| {
        rf_auth::die::wp_die(
            ctx,
            msg,
            &cannot,
            rf_auth::die::DieArgs { response: Some(501), link_text: Some(__(ctx, "Go Back")), link_url: Some(back()), ..Default::default() },
        )
    };
    if crate::app_passwords::wp_is_site_protected_by_basic_auth(ctx, "front") {
        return Err(die501(&__(ctx, "Your website appears to use Basic Authentication, which is not currently compatible with application passwords.")));
    }
    let auth_user = rf_auth::users::get_userdata(ctx, user_id)?.unwrap_or_default();
    if !rf_auth::app_passwords::wp_is_application_passwords_available_for_user(ctx, &auth_user) {
        let msg = if rf_auth::app_passwords::wp_is_application_passwords_available(ctx) {
            __(ctx, "Application passwords are not available for your account. Please contact the site administrator for assistance.")
        } else {
            __(ctx, "Application passwords are not available.")
        };
        return Err(die501(&msg));
    }

    rf_assets::scripts::wp_enqueue_script_handle(ctx, "auth-app");
    rf_assets::scripts::wp_localize_script(
        ctx,
        "auth-app",
        "authApp",
        json!({
            "site_url": rf_core::links::site_url(ctx, ""),
            "user_login": user_login,
            "success": success_url,
            "reject": reject_url.clone().unwrap_or_else(|| admin_url(ctx, "")),
        }),
    );
    admin_header(ctx)?;
    e(ctx, &format!("<div class=\"wrap\">\n\t<h1>{}</h1>\n\n\t", esc_html(ctx, &title)));
    if let Some(err) = &error {
        wp_admin_notice(ctx, err.get_error_message(), &NoticeArgs { kind: "error".into(), ..Default::default() });
    }
    e(ctx, &format!("\n\t<div class=\"card auth-app-card\">\n\t\t<h2 class=\"title\">{}</h2>\n\t\t", __(ctx, "An application would like to connect to your account.")));
    if !app_name.is_empty() {
        e(ctx, "\t\t\t<p>\n\t\t\t\t");
        e(ctx, &sprintf(
            &__(ctx, "Would you like to give the application identifying itself as %s access to your account? You should only do this if you trust the application in question."),
            &[&format!("<strong>{}</strong>", esc_html(ctx, &app_name))],
        ));
        e(ctx, "\t\t\t</p>\n\t\t");
    } else {
        e(ctx, &format!(
            "\t\t\t<p>{}</p>\n\t\t",
            __(ctx, "Would you like to give this application access to your account? You should only do this if you trust the application in question.")
        ));
    }
    e(ctx, "\n\t\t\n\t\t");
    if !new_password.is_empty() {
        let message = format!(
            "<p class=\"application-password-display\">\n\t\t\t\t<label for=\"new-application-password-value\">{}\n\t\t\t\t</label>\n\t\t\t\t<input id=\"new-application-password-value\" type=\"text\" class=\"code\" readonly=\"readonly\" value=\"{}\" />\n\t\t\t</p>\n\t\t\t<p>{}</p>",
            sprintf(&esc_html__(ctx, "Your new password for %s is:"), &[&format!("<strong>{}</strong>", esc_html(ctx, &app_name))]),
            esc_attr(ctx, &ApplicationPasswords::chunk_password(&new_password)),
            __(ctx, "Be sure to save this in a safe location. You will not be able to retrieve it.")
        );
        wp_admin_notice(
            ctx,
            &message,
            &NoticeArgs { kind: "success".into(), additional_classes: vec!["notice-alt".into(), "below-h2".into()], paragraph_wrap: false, ..Default::default() },
        );
        do_action(ctx, "wp_authorize_application_password_form_approved_no_js", &[json!(new_password), request.to_value(), json!(user_id)]);
    } else {
        e(ctx, &format!(
            "\t\t\t<form action=\"{}\" method=\"post\" class=\"form-wrap\">\n\t\t\t\t{}\t\t\t\t<input type=\"hidden\" name=\"action\" value=\"authorize_application_password\" />\n\t\t\t\t<input type=\"hidden\" name=\"app_id\" value=\"{}\" />\n\t\t\t\t<input type=\"hidden\" name=\"success_url\" value=\"{}\" />\n\t\t\t\t<input type=\"hidden\" name=\"reject_url\" value=\"{}\" />\n\n\t\t\t\t<div class=\"form-field\">\n\t\t\t\t\t<label for=\"app_name\">{}</label>\n\t\t\t\t\t<input type=\"text\" id=\"app_name\" name=\"app_name\" value=\"{}\" required />\n\t\t\t\t</div>\n\n\t\t\t\t",
            esc_url(ctx, &admin_url(ctx, "authorize-application.php")),
            wp_nonce_field(ctx, "authorize_application_password", "_wpnonce", true),
            esc_attr(ctx, &app_id),
            esc_url(ctx, success_url.as_deref().unwrap_or("")),
            esc_url(ctx, reject_url.as_deref().unwrap_or("")),
            __(ctx, "New Application Password Name"),
            esc_attr(ctx, &app_name),
        ));
        do_action(ctx, "wp_authorize_application_password_form", &[request.to_value(), json!(user_id)]);
        e(ctx, "\n\t\t\t\t");
        e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Yes, I approve of this connection"), "primary", "approve", false, &[("aria-describedby", "description-approve")]));
        e(ctx, "\t\t\t\t<p class=\"description\" id=\"description-approve\">\n\t\t\t\t\t");
        if let Some(s) = &success_url {
            let target = add_query_arg(&[("site_url", Some(&rf_core::links::site_url(ctx, ""))), ("user_login", Some(&user_login)), ("password", Some("[------]"))], s);
            e(ctx, &sprintf(&__(ctx, "You will be sent to %s"), &[&format!("<strong><code>{}</code></strong>", esc_html(ctx, &target))]));
        } else {
            e(ctx, &__(ctx, "You will be given a password to manually enter into the application in question."));
        }
        e(ctx, "\t\t\t\t</p>\n\n\t\t\t\t");
        e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "No, I do not approve of this connection"), "secondary", "reject", false, &[("aria-describedby", "description-reject")]));
        e(ctx, "\t\t\t\t<p class=\"description\" id=\"description-reject\">\n\t\t\t\t\t");
        if let Some(r) = &reject_url {
            e(ctx, &sprintf(&__(ctx, "You will be sent to %s"), &[&format!("<strong><code>{}</code></strong>", esc_html(ctx, r))]));
        } else {
            e(ctx, &__(ctx, "You will be returned to the WordPress Dashboard, and no changes will be made."));
        }
        e(ctx, "\t\t\t\t</p>\n\t\t\t</form>\n\t\t");
    }
    e(ctx, "\t</div>\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
