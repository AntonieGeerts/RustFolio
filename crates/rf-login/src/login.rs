//! `wp-login.php`: the login screen and every action it handles (`login`, `logout`,
//! `lostpassword`/`retrievepassword`, `resetpass`/`rp`, `register`, `checkemail`,
//! `confirmaction`, `postpass`, `confirm_admin_email`, `entered_recovery_mode` and plugin
//! actions registered with `login_form_{action}`), with `login_header()`,
//! `login_footer()`, `wp_shake_js()` and `wp_login_viewport_meta()`.
//!
//! The markup is a byte-for-byte transcription of the PHP template (including the
//! whitespace PHP emits around `?>` / `<?php`).

use crate::template::{the_privacy_policy_link, wp_admin_notice, wp_get_admin_notice, wp_get_toggletip};
use crate::util::{
    __, _x, checked, do_action_out, echo, empty, esc_attr, esc_attr__, esc_html, esc_html__, esc_url,
    flush_assets, get_bloginfo, get_isset, get_str, network_site_url, post_isset, post_str, request_isset,
    request_str, sanitize_url, sprintf, wp_registration_url,
};
use rf_auth::users::{AuthUser, wp_error_from_value, wp_error_to_value};
use rf_core::hooks::{add_action, add_filter, apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter};
use rf_core::links::{admin_url, home_url, is_ssl, site_url, site_url_scheme, wp_login_url};
use rf_core::options::{get_option, get_option_i64, update_option};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Response, RfResult, Value, WpError, json};

/// `WP_Recovery_Mode_Link_Service::LOGIN_ACTION_ENTERED`.
pub const LOGIN_ACTION_ENTERED: &str = "entered_recovery_mode";

/// `$interim_login`: `false`, `true` or `'success'`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InterimLogin {
    #[default]
    No,
    Yes,
    Success,
}

impl InterimLogin {
    fn on(self) -> bool {
        self != InterimLogin::No
    }
}

/// The globals `wp-login.php` shares with `login_header()` / `login_footer()`:
/// `$action`, `$interim_login` and `$error` (the message a plugin may set instead of using
/// the `WP_Error` object).
#[derive(Debug, Clone, Default)]
pub struct LoginGlobals {
    pub action: String,
    pub interim_login: InterimLogin,
    pub error: String,
}

fn globals(ctx: &Ctx) -> LoginGlobals {
    ctx.st::<LoginGlobals>().borrow().clone()
}

/// Set the global `$error` (deprecated pluggable `wp_login()` style message).
pub fn set_login_error(ctx: &Ctx, error: &str) {
    ctx.st::<LoginGlobals>().borrow_mut().error = error.to_string();
}

fn print_inline_script(ctx: &Ctx, data: &str) {
    flush_assets(ctx);
    let tag = rf_assets::tags::wp_get_inline_script_tag(ctx, data, rf_core::Map::new());
    echo(ctx, &tag);
}

/// `wp_shake_js()`.
pub fn wp_shake_js(ctx: &Ctx) {
    print_inline_script(ctx, "document.querySelector('form').classList.add('shake');");
}

/// `wp_login_viewport_meta()`.
pub fn wp_login_viewport_meta(ctx: &Ctx) {
    echo(ctx, "\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\t");
}

/// `wp_is_recovery_mode()` — RustFolio has no fatal-error recovery mode (filterable through
/// `rf_wp_is_recovery_mode` for an integrator that implements it).
pub fn wp_is_recovery_mode(ctx: &Ctx) -> bool {
    apply_filters_bool(ctx, "rf_wp_is_recovery_mode", false, &[])
}

/// `login_header( $title, $message, $wp_error )`.
pub fn login_header(ctx: &Ctx, title: Option<&str>, message: &str, wp_error: Option<&WpError>) {
    let g = globals(ctx);
    let title = match title {
        Some(t) => t.to_string(),
        None => __(ctx, "Log In"),
    };
    add_filter(ctx, "wp_robots", "wp_robots_sensitive_page", 10, |c, v, _| {
        crate::robots::wp_robots_sensitive_page(c, v)
    });
    add_action(ctx, "login_head", "wp_strict_cross_origin_referrer", 10, |c, _| {
        crate::template::wp_strict_cross_origin_referrer(c)
    });
    add_action(ctx, "login_head", "wp_login_viewport_meta", 10, |c, _| wp_login_viewport_meta(c));

    let mut wp_error = wp_error.cloned().unwrap_or_default();

    let shake = json!([
        "empty_password",
        "empty_email",
        "invalid_email",
        "invalidcombo",
        "empty_username",
        "invalid_username",
        "incorrect_password",
        "retrieve_password_email_failure"
    ]);
    let shake = apply_filters(ctx, "shake_error_codes", shake, &[]);
    let shake_codes: Vec<String> = match &shake {
        Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Value::Object(m) => m.values().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    if truthy(&shake) && wp_error.has_errors() && shake_codes.iter().any(|c| c == wp_error.get_error_code()) {
        add_action(ctx, "login_footer", "wp_shake_js", 12, |c, _| wp_shake_js(c));
    }

    let login_title = get_bloginfo(ctx, "name", true);
    let mut login_title = sprintf(&__(ctx, "%1$s &lsaquo; %2$s &#8212; WordPress"), &[&title, &login_title]);
    if wp_is_recovery_mode(ctx) {
        login_title = sprintf(&__(ctx, "Recovery Mode &#8212; %s"), &[&login_title]);
    }
    let login_title = apply_filters_str(ctx, "login_title", login_title, &[json!(title)]);

    echo(
        ctx,
        &format!(
            "<!DOCTYPE html>\n\t<html {}>\n\t<head>\n\t<meta http-equiv=\"Content-Type\" content=\"{}; charset={}\" />\n\t<title>{}</title>\n\t",
            crate::util::get_language_attributes(ctx),
            get_bloginfo(ctx, "html_type", true),
            get_bloginfo(ctx, "charset", true),
            login_title
        ),
    );

    rf_assets::styles::wp_enqueue_style_handle(ctx, "login");

    if wp_error.get_error_code() == "loggedout" {
        let s = "\t\t<script>if(\"sessionStorage\" in window){try{for(var key in sessionStorage){if(key.indexOf(\"wp-autosave-\")!=-1){sessionStorage.removeItem(key)}}}catch(e){}};</script>\n\t\t";
        print_inline_script(ctx, &rf_assets::tags::wp_remove_surrounding_empty_script_tags(s));
    }

    do_action_out(ctx, "login_enqueue_scripts", &[]);
    do_action_out(ctx, "login_head", &[]);

    let login_header_url = apply_filters_str(ctx, "login_headerurl", __(ctx, "https://wordpress.org/"), &[]);
    let login_header_title = to_php_string(&rf_core::hooks::apply_filters_deprecated(
        ctx,
        "login_headertitle",
        json!(""),
        &[],
        "5.2.0",
        "login_headertext",
        &__(ctx, "Usage of the title attribute on the login logo is not recommended for accessibility reasons. Use the link text instead."),
    ));
    let login_header_text = if login_header_title.is_empty() || login_header_title == "0" {
        __(ctx, "Powered by WordPress")
    } else {
        login_header_title
    };
    let login_header_text = apply_filters_str(ctx, "login_headertext", login_header_text, &[]);

    let mut classes: Vec<Value> =
        vec![json!(format!("login-action-{}", g.action)), json!("wp-core-ui"), json!("admin-color-modern")];
    if rf_l10n::is_rtl(ctx) {
        classes.push(json!("rtl"));
    }
    if g.interim_login.on() {
        classes.push(json!("interim-login"));
        echo(ctx, "\t\t<style>html{background-color: transparent;}</style>\n\t\t");
        if g.interim_login == InterimLogin::Success {
            classes.push(json!("interim-login-success"));
        }
    }
    let locale = rf_l10n::get_locale(ctx).replace('_', "-").to_lowercase();
    classes.push(json!(format!("locale-{}", rf_formatting::sanitize::sanitize_html_class(ctx, &locale, ""))));
    let classes = apply_filters(ctx, "login_body_class", Value::Array(classes), &[json!(g.action)]);
    let classes: Vec<String> = match classes {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    };

    echo(ctx, &format!("\t</head>\n\t<body class=\"login no-js {}\">\n\t", esc_attr(ctx, &classes.join(" "))));
    print_inline_script(ctx, "document.body.className = document.body.className.replace('no-js','js');");
    echo(ctx, "\n\t");
    do_action_out(ctx, "login_header", &[]);
    echo(ctx, "\t");
    if g.action != "confirm_admin_email" && !title.is_empty() && title != "0" {
        echo(ctx, &format!("\t\t<h1 class=\"screen-reader-text\">{title}</h1>\n\t\t"));
    }
    echo(
        ctx,
        &format!(
            "\t<div id=\"login\">\n\t\t<h1 role=\"presentation\" class=\"wp-login-logo\"><a href=\"{}\">{}</a></h1>\n\t",
            esc_url(ctx, &login_header_url),
            login_header_text
        ),
    );

    let message = apply_filters(ctx, "login_message", json!(message), &[]);
    if truthy(&message) {
        echo(ctx, &format!("{}\n", to_php_string(&message)));
    }

    // In case a plugin uses $error rather than the $wp_errors object.
    let error = ctx.st::<LoginGlobals>().borrow().error.clone();
    if !error.is_empty() && error != "0" {
        wp_error.add("error", error, None);
        ctx.st::<LoginGlobals>().borrow_mut().error.clear();
    }

    if wp_error.has_errors() {
        let mut error_list: Vec<String> = Vec::new();
        let mut messages = String::new();
        for code in wp_error.get_error_codes() {
            let severity = wp_error.get_error_data(Some(code));
            let is_message = severity.and_then(Value::as_str) == Some("message");
            for m in wp_error.errors.get(code).cloned().unwrap_or_default() {
                if is_message {
                    messages.push_str(&format!("<p>{m}</p>"));
                } else {
                    error_list.push(m);
                }
            }
        }
        if !error_list.is_empty() {
            let mut errors = String::new();
            if error_list.len() > 1 {
                errors.push_str("<ul class=\"login-error-list\">");
                for item in &error_list {
                    errors.push_str(&format!("<li>{item}</li>"));
                }
                errors.push_str("</ul>");
            } else {
                errors.push_str(&format!("<p>{}</p>", error_list[0]));
            }
            let errors = apply_filters_str(ctx, "login_errors", errors, &[]);
            wp_admin_notice(
                ctx,
                &errors,
                &json!({"type": "error", "id": "login_error", "paragraph_wrap": false}),
            );
        }
        if !messages.is_empty() {
            let messages = apply_filters_str(ctx, "login_messages", messages, &[]);
            wp_admin_notice(
                ctx,
                &messages,
                &json!({"type": "info", "id": "login-message", "additional_classes": ["message"], "paragraph_wrap": false}),
            );
        }
    }
}

/// `login_footer( $input_id )`.
pub fn login_footer(ctx: &Ctx, input_id: &str) {
    let interim = globals(ctx).interim_login.on();
    if !interim {
        echo(ctx, "\t\t<p id=\"backtoblog\">\n\t\t\t");
        let html_link = format!(
            "<a href=\"{}\">{}</a>",
            esc_url(ctx, &home_url(ctx, "/")),
            sprintf(&_x(ctx, "&larr; Go to %s", "site"), &[&get_bloginfo(ctx, "title", true)])
        );
        echo(ctx, &apply_filters_str(ctx, "login_site_html_link", html_link, &[]));
        echo(ctx, "\t\t</p>\n\t\t");
        the_privacy_policy_link(ctx, "<div class=\"privacy-policy-page-link\">", "</div>");
    }
    echo(ctx, "\t</div>\n\t");

    if !interim && apply_filters_bool(ctx, "login_display_language_dropdown", true, &[]) {
        let languages = rf_l10n::get_available_languages(ctx, None);
        if !languages.is_empty() {
            echo(
                ctx,
                &format!(
                    "\t\t\t<div class=\"language-switcher\">\n\t\t\t\t<form id=\"language-switcher\" method=\"get\">\n\n\t\t\t\t\t<label for=\"language-switcher-locales\">\n\t\t\t\t\t\t{}<span class=\"dashicons dashicons-translation\" aria-hidden=\"true\"></span>\n\t\t\t\t\t</label>\n\n\t\t\t\t\t",
                    __(ctx, "Language")
                ),
            );
            let args = json!({
                "id": "language-switcher-locales",
                "name": "wp_lang",
                "selected": rf_l10n::determine_locale(ctx),
                "show_available_translations": false,
                "explicit_option_en_us": true,
                "languages": languages,
            });
            let args = apply_filters(ctx, "login_language_dropdown_args", args, &[]);
            echo(ctx, &dropdown_languages(ctx, &args));
            echo(ctx, "\n\t\t\t\t\t");
            if interim {
                echo(ctx, "\t\t\t\t\t\t<input type=\"hidden\" name=\"interim-login\" value=\"1\" />\n\t\t\t\t\t");
            }
            echo(ctx, "\n\t\t\t\t\t");
            if let Some(r) = ctx.req.get.get("redirect_to").filter(|v| !v.is_null() && !to_php_string(v).is_empty()) {
                echo(
                    ctx,
                    &format!(
                        "\t\t\t\t\t\t<input type=\"hidden\" name=\"redirect_to\" value=\"{}\" />\n\t\t\t\t\t",
                        sanitize_url(ctx, &to_php_string(r))
                    ),
                );
            }
            echo(ctx, "\n\t\t\t\t\t");
            if let Some(a) = ctx.req.get.get("action").filter(|v| !v.is_null() && !to_php_string(v).is_empty()) {
                echo(
                    ctx,
                    &format!(
                        "\t\t\t\t\t\t<input type=\"hidden\" name=\"action\" value=\"{}\" />\n\t\t\t\t\t",
                        esc_attr(ctx, &to_php_string(a))
                    ),
                );
            }
            echo(
                ctx,
                &format!(
                    "\n\t\t\t\t\t\t<input type=\"submit\" class=\"button\" value=\"{}\">\n\n\t\t\t\t\t</form>\n\t\t\t\t</div>\n\t\t",
                    esc_attr__(ctx, "Change")
                ),
            );
        }
        echo(ctx, "\t");
    }
    echo(ctx, "\n\t");

    if !input_id.is_empty() && input_id != "0" {
        let s = format!(
            "\t\t<script>\n\t\ttry{{document.getElementById('{input_id}').focus();}}catch(e){{}}\n\t\tif(typeof wpOnload==='function')wpOnload();\n\t\t</script>\n\t\t"
        );
        print_inline_script(ctx, &rf_assets::tags::wp_remove_surrounding_empty_script_tags(&s));
    }

    do_action_out(ctx, "login_footer", &[]);
    echo(ctx, "\t</body>\n\t</html>\n\t");
}

/// `wp_dropdown_languages()` with the PHP `$args` array.
fn dropdown_languages(ctx: &Ctx, args: &Value) -> String {
    let s = |k: &str| args.get(k).map(to_php_string);
    let b = |k: &str, d: bool| args.get(k).map(truthy).unwrap_or(d);
    let mut a = rf_l10n::l10n::DropdownLanguagesArgs::default();
    if let Some(v) = s("id") {
        a.id = v;
    }
    if let Some(v) = s("name") {
        a.name = v;
    }
    if let Some(v) = s("selected") {
        a.selected = v;
    }
    a.languages = match args.get("languages") {
        Some(Value::Array(l)) => l.iter().map(to_php_string).collect(),
        Some(Value::Object(m)) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    };
    a.show_available_translations = b("show_available_translations", true);
    a.show_option_site_default = b("show_option_site_default", false);
    a.show_option_en_us = b("show_option_en_us", true);
    a.explicit_option_en_us = b("explicit_option_en_us", false);
    rf_l10n::wp_dropdown_languages(ctx, &a).unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// Request handling.
// ---------------------------------------------------------------------------------------

fn redirect_exit(ctx: &Ctx, location: &str, safe: bool) -> RfResult<Response> {
    if safe {
        rf_auth::redirect::wp_safe_redirect(ctx, location, 302)?;
    } else {
        rf_auth::redirect::wp_redirect(ctx, location, 302)?;
    }
    Err(rf_auth::redirect::exit())
}

fn finish_page(_ctx: &Ctx) -> RfResult<Response> {
    // The buffered output becomes the body in `respond()`.
    Ok(Response::new(200))
}

/// Prepare the request environment of an entry script (`$pagenow`).
pub fn set_pagenow(ctx: &Ctx, pagenow: &str) {
    ctx.env_mut().pagenow = pagenow.to_string();
    let mut env = rf_l10n::request_env(ctx);
    env.pagenow = Some(pagenow.to_string());
    rf_l10n::set_request_env(ctx, env);
    rf_assets::env::set_request_flags(ctx, |f| f.pagenow = Some(pagenow.to_string()));
}

fn user_value(r: &Result<AuthUser, WpError>) -> Value {
    match r {
        Ok(u) => u.to_value(),
        Err(e) => wp_error_to_value(e),
    }
}

fn nav_register_link(ctx: &Ctx) -> String {
    let registration_url = format!(
        "<a class=\"wp-login-register\" href=\"{}\">{}</a>",
        esc_url(ctx, &wp_registration_url(ctx)),
        __(ctx, "Register")
    );
    apply_filters_str(ctx, "register", registration_url, &[])
}

fn lost_password_link(ctx: &Ctx) -> String {
    let html_link = format!(
        "<a class=\"wp-login-lost-password\" href=\"{}\">{}</a>",
        esc_url(ctx, &rf_auth::nonces::wp_lostpassword_url(ctx, "")),
        __(ctx, "Lost your password?")
    );
    apply_filters_str(ctx, "lost_password_html_link", html_link, &[])
}

/// PHP `strtok( $s, ':' )` (first token; leading delimiters skipped).
fn strtok_colon(s: &str) -> String {
    s.trim_start_matches(':').split(':').next().unwrap_or("").to_string()
}

/// The `wp-login.php` handler.
pub fn wp_login_php(ctx: &Ctx) -> RfResult<Response> {
    set_pagenow(ctx, "wp-login.php");
    let r = wp_login_inner(ctx);
    crate::util::respond(ctx, r)
}

fn wp_login_inner(ctx: &Ctx) -> RfResult<Response> {
    let cc = rf_auth::cookie_constants(ctx);

    // Redirect to HTTPS login if forced to use SSL.
    if rf_auth::constants::force_ssl_admin(ctx) && !is_ssl(ctx) {
        let uri = ctx.request_uri();
        if uri.starts_with("http") {
            return redirect_exit(ctx, &rf_core::links::set_url_scheme(ctx, &uri, Some("https")), true);
        }
        let host = ctx.req.header("host").map(str::to_string).unwrap_or_else(|| ctx.req.host.clone());
        return redirect_exit(ctx, &format!("https://{host}{uri}"), true);
    }

    let mut action = request_str(ctx, "action").map(str::to_string).unwrap_or_else(|| "login".into());
    let mut errors = WpError::default();
    if get_isset(ctx, "key") {
        action = "resetpass".into();
    }
    if get_isset(ctx, "checkemail") {
        action = "checkemail".into();
    }
    let default_actions = [
        "confirm_admin_email",
        "postpass",
        "logout",
        "lostpassword",
        "retrievepassword",
        "resetpass",
        "rp",
        "register",
        "checkemail",
        "confirmaction",
        "login",
        LOGIN_ACTION_ENTERED,
    ];
    if !default_actions.contains(&action.as_str()) && !has_filter(ctx, &format!("login_form_{action}")) {
        action = "login".into();
    }
    ctx.st::<LoginGlobals>().borrow_mut().action = action.clone();

    rf_auth::redirect::nocache_headers(ctx);
    ctx.header(
        "Content-Type",
        &format!("{}; charset={}", get_bloginfo(ctx, "html_type", false), get_bloginfo(ctx, "charset", false)),
    );

    if ctx.cfg().constant_bool("RELOCATE", false) {
        let host = ctx.req.header("host").map(str::to_string).unwrap_or_else(|| ctx.req.host.clone());
        let url = rf_core::links::set_url_scheme(ctx, &format!("http://{host}{}", ctx.req.path), None);
        let url = match url.rfind('/') {
            Some(i) => url[..i].to_string(),
            None => url,
        };
        if rf_core::options::get_option_str(ctx, "siteurl") != url {
            update_option(ctx, "siteurl", json!(url), None)?;
        }
    }

    // Set a cookie now to see if they are supported by the browser.
    let secure = crate::util::url_scheme(&wp_login_url(ctx, "", false)).as_deref() == Some("https");
    ctx.set_cookie(&cc.test_cookie, "WP Cookie check", 0, &cc.cookiepath, &cc.cookie_domain, secure, true);
    if cc.sitecookiepath != cc.cookiepath {
        ctx.set_cookie(&cc.test_cookie, "WP Cookie check", 0, &cc.sitecookiepath, &cc.cookie_domain, secure, true);
    }
    if let Some(l) = ctx.req.get.get("wp_lang") {
        let v = rf_formatting::sanitize::sanitize_text_field(ctx, &to_php_string(l));
        ctx.set_cookie("wp_lang", &v, 0, &cc.cookiepath, &cc.cookie_domain, secure, true);
    }

    do_action(ctx, "login_init", &[]);
    ctx.check_exit()?;
    do_action(ctx, &format!("login_form_{action}"), &[]);
    ctx.check_exit()?;

    let http_post = ctx.req.method == "POST";
    let interim = request_isset(ctx, "interim-login");
    ctx.st::<LoginGlobals>().borrow_mut().interim_login = if interim { InterimLogin::Yes } else { InterimLogin::No };

    let login_link_separator = apply_filters_str(ctx, "login_link_separator", " | ", &[]);

    match action.as_str() {
        "confirm_admin_email" => confirm_admin_email(ctx, &errors),
        "postpass" => postpass(ctx),
        "logout" => logout(ctx),
        "lostpassword" | "retrievepassword" => {
            if http_post {
                match crate::user::retrieve_password(ctx, "")? {
                    Ok(()) => {
                        let r = request_str(ctx, "redirect_to")
                            .filter(|s| !empty(Some(s)))
                            .unwrap_or("wp-login.php?checkemail=confirm")
                            .to_string();
                        return redirect_exit(ctx, &r, true);
                    }
                    Err(e) => errors = e,
                }
            }
            if let Some(e) = get_str(ctx, "error") {
                if e == "invalidkey" {
                    errors.add(
                        "invalidkey",
                        __(ctx, "<strong>Error:</strong> Your password reset link appears to be invalid. Please request a new link below."),
                        None,
                    );
                } else if e == "expiredkey" {
                    errors.add(
                        "expiredkey",
                        __(ctx, "<strong>Error:</strong> Your password reset link has expired. Please request a new link below."),
                        None,
                    );
                }
            }
            let lostpassword_redirect = request_value_nonempty(ctx, "redirect_to");
            let redirect_to = to_php_string(&apply_filters(ctx, "lostpassword_redirect", lostpassword_redirect, &[]));
            do_action(ctx, "lost_password", &[wp_error_to_value(&errors)]);
            ctx.check_exit()?;
            let msg = wp_get_admin_notice(
                ctx,
                &__(ctx, "Please enter your username or email address. You will receive an email message with instructions on how to reset your password."),
                &json!({"type": "info", "additional_classes": ["message"]}),
            );
            login_header(ctx, Some(&__(ctx, "Lost Password")), &msg, Some(&errors));
            let user_login = post_str(ctx, "user_login").unwrap_or("").to_string();
            echo(
                ctx,
                &format!(
                    "\n\t\t<form name=\"lostpasswordform\" id=\"lostpasswordform\" action=\"{}\" method=\"post\">\n\t\t\t<p>\n\t\t\t\t<label for=\"user_login\">{}</label>\n\t\t\t\t<input type=\"text\" name=\"user_login\" id=\"user_login\" class=\"input ltr\" value=\"{}\" size=\"20\" autocapitalize=\"off\" autocomplete=\"username\" required=\"required\" />\n\t\t\t</p>\n\t\t\t",
                    esc_url(ctx, &network_site_url(ctx, "wp-login.php?action=lostpassword", Some("login_post"))),
                    __(ctx, "Username or Email Address"),
                    esc_attr(ctx, &user_login)
                ),
            );
            do_action_out(ctx, "lostpassword_form", &[]);
            echo(
                ctx,
                &format!(
                    "\t\t\t<input type=\"hidden\" name=\"redirect_to\" value=\"{}\" />\n\t\t\t<p class=\"submit\">\n\t\t\t\t<input type=\"submit\" name=\"wp-submit\" id=\"wp-submit\" class=\"button button-primary button-large\" value=\"{}\" />\n\t\t\t</p>\n\t\t</form>\n\n\t\t<p id=\"nav\">\n\t\t\t<a class=\"wp-login-log-in\" href=\"{}\">{}</a>\n\t\t\t",
                    esc_attr(ctx, &redirect_to),
                    esc_attr__(ctx, "Get New Password"),
                    esc_url(ctx, &wp_login_url(ctx, "", false)),
                    __(ctx, "Log in")
                ),
            );
            if truthy(&get_option(ctx, "users_can_register")) {
                let reg = nav_register_link(ctx);
                echo(ctx, &esc_html(ctx, &login_link_separator));
                echo(ctx, &reg);
            }
            echo(ctx, "\t\t</p>\n\t\t");
            login_footer(ctx, "user_login");
            finish_page(ctx)
        }
        "resetpass" | "rp" => resetpass(ctx, &login_link_separator),
        "register" => register(ctx, http_post, &login_link_separator),
        "checkemail" => {
            let redirect_to = admin_url(ctx, "");
            let mut errors = WpError::default();
            let ce = ctx.req.get.get("checkemail").map(to_php_string).unwrap_or_default();
            if ce == "confirm" {
                errors.add(
                    "confirm",
                    sprintf(
                        &__(ctx, "Check your email for the confirmation link, then visit the <a href=\"%s\">login page</a>."),
                        &[&esc_url(ctx, &wp_login_url(ctx, "", false))],
                    ),
                    Some(json!("message")),
                );
            } else if ce == "registered" {
                errors.add(
                    "registered",
                    sprintf(
                        &__(ctx, "Registration complete. Please check your email, then visit the <a href=\"%s\">login page</a>."),
                        &[&esc_url(ctx, &wp_login_url(ctx, "", false))],
                    ),
                    Some(json!("message")),
                );
            }
            let v = apply_filters(ctx, "wp_login_errors", wp_error_to_value(&errors), &[json!(redirect_to)]);
            let errors = wp_error_from_value(&v).unwrap_or_default();
            login_header(ctx, Some(&__(ctx, "Check your email")), "", Some(&errors));
            login_footer(ctx, "");
            finish_page(ctx)
        }
        "confirmaction" => {
            if !get_isset(ctx, "request_id") {
                return Err(rf_auth::wp_die(ctx, __(ctx, "Missing request ID."), "", rf_auth::DieArgs::default()));
            }
            if !get_isset(ctx, "confirm_key") {
                return Err(rf_auth::wp_die(ctx, __(ctx, "Missing confirm key."), "", rf_auth::DieArgs::default()));
            }
            let request_id = ctx.req.get.get("request_id").map(rf_core::php::value_intval).unwrap_or(0);
            let key = rf_formatting::sanitize::sanitize_text_field(
                ctx,
                &ctx.req.get.get("confirm_key").map(to_php_string).unwrap_or_default(),
            );
            if let Err(e) = crate::user_request::wp_validate_user_request_key(ctx, request_id.max(0) as u64, &key)? {
                return Err(rf_auth::wp_die(ctx, e, "", rf_auth::DieArgs::default()));
            }
            do_action(ctx, "user_request_action_confirmed", &[json!(request_id)]);
            ctx.check_exit()?;
            let message = crate::user_request::_wp_privacy_account_request_confirmed_message(ctx, request_id.max(0) as u64)?;
            login_header(ctx, Some(&__(ctx, "User action confirmed.")), &message, None);
            login_footer(ctx, "");
            finish_page(ctx)
        }
        _ => login(ctx, &action, interim, &login_link_separator),
    }
}

/// `! empty( $_REQUEST[$name] ) ? $_REQUEST[$name] : ''` (keeps arrays as values).
fn request_value_nonempty(ctx: &Ctx, name: &str) -> Value {
    match ctx.req.param_value(name) {
        Some(v) if truthy(v) => v.clone(),
        _ => json!(""),
    }
}

fn confirm_admin_email(ctx: &Ctx, errors: &WpError) -> RfResult<Response> {
    if !ctx.is_user_logged_in() {
        return redirect_exit(ctx, &wp_login_url(ctx, "", false), true);
    }
    let redirect_to = match ctx.req.param_value("redirect_to") {
        Some(v) if truthy(v) => to_php_string(v),
        _ => admin_url(ctx, ""),
    };
    if !rf_models::capabilities::current_user_can(ctx, "manage_options", &[]) {
        return redirect_exit(ctx, &redirect_to, true);
    }
    let admin_email = rf_core::options::get_option_str(ctx, "admin_email");
    let remind_interval = rf_core::php::value_intval(&apply_filters(
        ctx,
        "admin_email_remind_interval",
        json!(3 * rf_auth::constants::DAY_IN_SECONDS),
        &[],
    ));
    if let Some(n) = ctx.req.get.get("remind_me_later").filter(|v| truthy(v)) {
        if rf_auth::wp_verify_nonce(ctx, &to_php_string(n), "remind_me_later_nonce").is_none() {
            return redirect_exit(ctx, &wp_login_url(ctx, "", false), true);
        }
        if remind_interval > 0 {
            update_option(ctx, "admin_email_lifespan", json!(ctx.time() + remind_interval), None)?;
        }
        let r = rf_auth::fmt::add_query_arg(&[("admin_email_remind_later", Some("1"))], &redirect_to);
        return redirect_exit(ctx, &r, true);
    }
    if ctx.req.post.get("correct-admin-email").is_some_and(truthy) {
        if rf_auth::check_admin_referer(ctx, "confirm_admin_email", "confirm_admin_email_nonce")?.is_none() {
            return redirect_exit(ctx, &wp_login_url(ctx, "", false), true);
        }
        let interval = rf_core::php::value_intval(&apply_filters(
            ctx,
            "admin_email_check_interval",
            json!(6 * rf_auth::constants::MONTH_IN_SECONDS),
            &[],
        ));
        if interval > 0 {
            update_option(ctx, "admin_email_lifespan", json!(ctx.time() + interval), None)?;
        }
        return redirect_exit(ctx, &redirect_to, true);
    }

    login_header(ctx, Some(&__(ctx, "Confirm your administration email")), "", Some(errors));
    do_action_out(ctx, "admin_email_confirm", &[wp_error_to_value(errors)]);
    echo(
        ctx,
        &format!(
            "\n\t\t<form class=\"admin-email-confirm-form\" name=\"admin-email-confirm-form\" action=\"{}\" method=\"post\">\n\t\t\t",
            esc_url(ctx, &site_url_scheme(ctx, "wp-login.php?action=confirm_admin_email", Some("login_post")))
        ),
    );
    do_action_out(ctx, "admin_email_confirm_form", &[]);
    echo(ctx, &rf_auth::wp_nonce_field(ctx, "confirm_admin_email", "confirm_admin_email_nonce", true));
    let help_url = __(ctx, "https://wordpress.org/documentation/article/settings-general-screen/#email-address");
    let accessibility_text =
        format!("<span class=\"screen-reader-text\"> {}</span>", __(ctx, "(opens in a new tab)"));
    let change_link = rf_auth::fmt::add_query_arg(
        &[("highlight", Some("confirm_admin_email"))],
        &admin_url(ctx, "options-general.php"),
    );
    echo(
        ctx,
        &format!(
            "\t\t\t<input type=\"hidden\" name=\"redirect_to\" value=\"{}\" />\n\n\t\t\t<h1 class=\"admin-email__heading\">\n\t\t\t\t{}\t\t\t</h1>\n\t\t\t<p class=\"admin-email__details\">\n\t\t\t\t{}\t\t\t\t<a href=\"{}\" target=\"_blank\">{}{}</a>\t\t\t</p>\n\t\t\t<p class=\"admin-email__details\">\n\t\t\t\t{}\t\t\t</p>\n\t\t\t<p class=\"admin-email__details\">\n\t\t\t\t{}\t\t\t</p>\n\n\t\t\t<div class=\"admin-email__actions\">\n\t\t\t\t<div class=\"admin-email__actions-primary\">\n\t\t\t\t\t\t\t\t\t\t<a class=\"button button-large\" href=\"{}\">{}</a>\n\t\t\t\t\t<input type=\"submit\" name=\"correct-admin-email\" id=\"correct-admin-email\" class=\"button button-primary button-large\" value=\"{}\" />\n\t\t\t\t</div>\n\t\t\t\t",
            esc_attr(ctx, &redirect_to),
            __(ctx, "Administration email verification"),
            __(ctx, "Please verify that the <strong>administration email</strong> for this website is still correct."),
            esc_url(ctx, &help_url),
            __(ctx, "Why is this important?"),
            accessibility_text,
            sprintf(
                &__(ctx, "Current administration email: %s"),
                &[&format!("<strong>{}</strong>", esc_html(ctx, &admin_email))]
            ),
            __(ctx, "This email may be different from your personal email address."),
            esc_url(ctx, &change_link),
            __(ctx, "Update"),
            esc_attr__(ctx, "The email is correct"),
        ),
    );
    if remind_interval > 0 {
        let nonce = rf_auth::wp_create_nonce(ctx, "remind_me_later_nonce");
        let remind_me_link = rf_auth::fmt::add_query_arg(
            &[("action", Some("confirm_admin_email")), ("remind_me_later", Some(&nonce))],
            &wp_login_url(ctx, &redirect_to, false),
        );
        echo(
            ctx,
            &format!(
                "\t\t\t\t\t<div class=\"admin-email__actions-secondary\">\n\t\t\t\t\t\t\t\t\t\t\t\t<a href=\"{}\">{}</a>\n\t\t\t\t\t</div>\n\t\t\t\t",
                esc_url(ctx, &remind_me_link),
                __(ctx, "Remind me later")
            ),
        );
    }
    echo(ctx, "\t\t\t</div>\n\t\t</form>\n\n\t\t");
    login_footer(ctx, "");
    finish_page(ctx)
}

fn postpass(ctx: &Ctx) -> RfResult<Response> {
    let redirect_to: String = match ctx.req.post.get("redirect_to").filter(|v| !v.is_null()) {
        Some(v) => to_php_string(v),
        None => rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default(),
    };
    let Some(password) = post_str(ctx, "post_password").map(str::to_string) else {
        return redirect_exit(ctx, &redirect_to, true);
    };
    let hasher = rf_auth::phpass::PasswordHash::new(8, true);
    let expire = rf_core::php::value_intval(&apply_filters(
        ctx,
        "post_password_expires",
        json!(ctx.time() + 10 * rf_auth::constants::DAY_IN_SECONDS),
        &[],
    ));
    let secure = if !redirect_to.is_empty() {
        crate::util::url_scheme(&redirect_to).as_deref() == Some("https")
    } else {
        false
    };
    let cc = rf_auth::cookie_constants(ctx);
    ctx.set_cookie(
        &format!("wp-postpass_{}", cc.cookiehash),
        &hasher.hash_password(&password),
        expire,
        &cc.cookiepath,
        &cc.cookie_domain,
        secure,
        false,
    );
    redirect_exit(ctx, &redirect_to, true)
}

fn logout(ctx: &Ctx) -> RfResult<Response> {
    rf_auth::check_admin_referer(ctx, "log-out", "_wpnonce")?;
    let user = rf_models::users::wp_get_current_user(ctx);
    rf_auth::wp_logout(ctx)?;
    let (redirect_to, requested) = match request_str(ctx, "redirect_to").filter(|s| !empty(Some(s))) {
        Some(r) => (r.to_string(), r.to_string()),
        None => {
            let locale = rf_l10n::get_user_locale(ctx, user.id);
            let r = rf_auth::fmt::add_query_arg(
                &[("loggedout", Some("true")), ("wp_lang", Some(&locale))],
                &wp_login_url(ctx, "", false),
            );
            (r, String::new())
        }
    };
    let redirect_to = apply_filters_str(ctx, "logout_redirect", redirect_to, &[json!(requested), user.to_value()]);
    redirect_exit(ctx, &redirect_to, true)
}

fn resetpass(ctx: &Ctx, login_link_separator: &str) -> RfResult<Response> {
    let uri = ctx.request_uri();
    let rp_path = uri.split('?').next().unwrap_or("").to_string();
    let cc = rf_auth::cookie_constants(ctx);
    let rp_cookie = format!("wp-resetpass-{}", cc.cookiehash);

    if get_isset(ctx, "key") && get_isset(ctx, "login") {
        let value = format!(
            "{}:{}",
            ctx.req.get.get("login").map(to_php_string).unwrap_or_default(),
            ctx.req.get.get("key").map(to_php_string).unwrap_or_default()
        );
        ctx.set_cookie(&rp_cookie, &value, 0, &rp_path, &cc.cookie_domain, is_ssl(ctx), true);
        let to = rf_auth::fmt::remove_query_arg(&["key", "login"], &uri);
        return redirect_exit(ctx, &to, true);
    }

    let mut rp_login = String::new();
    let mut rp_key = String::new();
    let mut user: Option<Result<AuthUser, WpError>> = None;
    if let Some(c) = ctx.req.cookie(&rp_cookie).filter(|c| c.find(':').is_some_and(|p| p > 0)) {
        let (l, k) = c.split_once(':').unwrap_or((c, ""));
        rp_login = l.to_string();
        rp_key = k.to_string();
        let mut u = Some(rf_auth::reset::check_password_reset_key(ctx, &rp_key, &rp_login)?);
        if post_isset(ctx, "pass1") {
            let posted = ctx.req.post.get("rp_key").map(to_php_string).unwrap_or_default();
            if !rf_auth::crypto::hash_equals(&rp_key, &posted) {
                u = None;
            }
        }
        user = u;
    }
    let user = match user {
        Some(Ok(u)) => u,
        other => {
            ctx.set_cookie(
                &rp_cookie,
                " ",
                ctx.time() - rf_auth::constants::YEAR_IN_SECONDS,
                &rp_path,
                &cc.cookie_domain,
                is_ssl(ctx),
                true,
            );
            let expired = matches!(&other, Some(Err(e)) if e.get_error_code() == "expired_key");
            let to = if expired {
                site_url(ctx, "wp-login.php?action=lostpassword&error=expiredkey")
            } else {
                site_url(ctx, "wp-login.php?action=lostpassword&error=invalidkey")
            };
            return redirect_exit(ctx, &to, false);
        }
    };

    let mut errors = WpError::default();
    let mut pass1 = ctx.req.post.get("pass1").cloned();
    if pass1.as_ref().is_some_and(truthy) {
        let t = crate::util::php_trim(&to_php_string(pass1.as_ref().unwrap_or(&Value::Null))).to_string();
        if t.is_empty() || t == "0" {
            errors.add("password_reset_empty_space", __(ctx, "The password cannot be a space or all spaces."), None);
        }
        pass1 = Some(json!(t));
    }
    if let Some(p1) = pass1.as_ref().filter(|v| truthy(v)) {
        let p2 = ctx.req.post.get("pass2").map(to_php_string).unwrap_or_default();
        if crate::util::php_trim(&p2) != to_php_string(p1) {
            errors.add("password_reset_mismatch", __(ctx, "<strong>Error:</strong> The passwords do not match."), None);
        }
    }
    do_action(ctx, "validate_password_reset", &[wp_error_to_value(&errors), user.to_value()]);
    ctx.check_exit()?;

    if !errors.has_errors() && pass1.as_ref().is_some_and(truthy) {
        let p1 = to_php_string(pass1.as_ref().unwrap_or(&Value::Null));
        // `reset_password( $user, $_POST['pass1'] )` hashes the slashed value (wp_magic_quotes),
        // matching how wp_signon() checks it.
        rf_auth::reset::reset_password(ctx, &user, &rf_formatting::phpfn::addslashes(&p1))?;
        let msg = wp_get_admin_notice(
            ctx,
            &format!(
                "{} <a href=\"{}\">{}</a>",
                __(ctx, "Your password has been reset."),
                esc_url(ctx, &wp_login_url(ctx, "", false)),
                __(ctx, "Log in")
            ),
            &json!({"type": "info", "additional_classes": ["message", "reset-pass"]}),
        );
        login_header(ctx, Some(&__(ctx, "Password Reset")), &msg, None);
        login_footer(ctx, "");
        return finish_page(ctx);
    }

    rf_assets::scripts::wp_enqueue_script_handle(ctx, "utils");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "user-profile");

    let msg = wp_get_admin_notice(
        ctx,
        &__(ctx, "Enter your new password below or generate one."),
        &json!({"type": "info", "additional_classes": ["message", "reset-pass"]}),
    );
    login_header(ctx, Some(&__(ctx, "Reset Password")), &msg, Some(&errors));
    echo(
        ctx,
        &format!(
            "\t\t<form name=\"resetpassform\" id=\"resetpassform\" action=\"{}\" method=\"post\" autocomplete=\"off\">\n\t\t\t<input type=\"hidden\" id=\"user_login\" value=\"{}\" autocomplete=\"off\" />\n\n\t\t\t<div class=\"user-pass1-wrap\">\n\t\t\t\t<p>\n\t\t\t\t\t<label for=\"pass1\">{}</label>\n\t\t\t\t</p>\n\n\t\t\t\t<div class=\"wp-pwd\">\n\t\t\t\t\t<input type=\"password\" name=\"pass1\" id=\"pass1\" class=\"input password-input ltr\" size=\"24\" value=\"\" autocomplete=\"new-password\" spellcheck=\"false\" data-reveal=\"1\" data-pw=\"{}\" aria-describedby=\"pass-strength-result\" />\n\n\t\t\t\t\t<button type=\"button\" class=\"button button-secondary wp-hide-pw hide-if-no-js\" data-toggle=\"0\" aria-label=\"{}\">\n\t\t\t\t\t\t<span class=\"dashicons dashicons-hidden\" aria-hidden=\"true\"></span>\n\t\t\t\t\t</button>\n\t\t\t\t\t<div id=\"pass-strength-result\" class=\"hide-if-no-js\" aria-live=\"polite\">{}</div>\n\t\t\t\t</div>\n\t\t\t\t<div class=\"pw-weak\">\n\t\t\t\t\t<input type=\"checkbox\" name=\"pw_weak\" id=\"pw-weak\" class=\"pw-checkbox\" />\n\t\t\t\t\t<label for=\"pw-weak\">{}</label>\n\t\t\t\t</div>\n\t\t\t</div>\n\n\t\t\t<p class=\"user-pass2-wrap\">\n\t\t\t\t<label for=\"pass2\">{}</label>\n\t\t\t\t<input type=\"password\" name=\"pass2\" id=\"pass2\" class=\"input\" size=\"20\" value=\"\" autocomplete=\"new-password\" spellcheck=\"false\" />\n\t\t\t</p>\n\n\t\t\t<p class=\"description indicator-hint\">{}</p>\n\n\t\t\t",
            esc_url(ctx, &network_site_url(ctx, "wp-login.php?action=resetpass", Some("login_post"))),
            esc_attr(ctx, &rp_login),
            __(ctx, "New password"),
            esc_attr(ctx, &rf_auth::password::wp_generate_password(ctx, 16, true, false)),
            esc_attr__(ctx, "Hide password"),
            __(ctx, "Strength indicator"),
            __(ctx, "Confirm use of weak password"),
            __(ctx, "Confirm new password"),
            rf_auth::reset::wp_get_password_hint(ctx),
        ),
    );
    do_action_out(ctx, "resetpass_form", &[user.to_value()]);
    echo(
        ctx,
        &format!(
            "\t\t\t<input type=\"hidden\" name=\"rp_key\" value=\"{}\" />\n\t\t\t<p class=\"submit reset-pass-submit\">\n\t\t\t\t<button type=\"button\" class=\"button wp-generate-pw hide-if-no-js skip-aria-expanded\">{}</button>\n\t\t\t\t<input type=\"submit\" name=\"wp-submit\" id=\"wp-submit\" class=\"button button-primary button-large\" value=\"{}\" />\n\t\t\t</p>\n\t\t</form>\n\n\t\t<p id=\"nav\">\n\t\t\t<a class=\"wp-login-log-in\" href=\"{}\">{}</a>\n\t\t\t",
            esc_attr(ctx, &rp_key),
            __(ctx, "Generate Password"),
            esc_attr__(ctx, "Save Password"),
            esc_url(ctx, &wp_login_url(ctx, "", false)),
            __(ctx, "Log in")
        ),
    );
    if truthy(&get_option(ctx, "users_can_register")) {
        let reg = nav_register_link(ctx);
        echo(ctx, &esc_html(ctx, login_link_separator));
        echo(ctx, &reg);
    }
    echo(ctx, "\t\t</p>\n\t\t");
    login_footer(ctx, "pass1");
    finish_page(ctx)
}

fn register(ctx: &Ctx, http_post: bool, login_link_separator: &str) -> RfResult<Response> {
    if crate::util::is_multisite() {
        let to = apply_filters_str(ctx, "wp_signup_location", network_site_url(ctx, "wp-signup.php", None), &[]);
        return redirect_exit(ctx, &to, false);
    }
    if !truthy(&get_option(ctx, "users_can_register")) {
        return redirect_exit(ctx, &site_url(ctx, "wp-login.php?registration=disabled"), false);
    }
    let mut user_login = String::new();
    let mut user_email = String::new();
    let mut errors_value = json!(null);
    let mut errors = WpError::default();
    if http_post {
        if let Some(l) = post_str(ctx, "user_login") {
            user_login = l.to_string();
        }
        if let Some(e) = post_str(ctx, "user_email") {
            user_email = e.to_string();
        }
        match crate::user::register_new_user(ctx, &user_login, &user_email)? {
            Ok(_) => {
                let r = match ctx.req.post.get("redirect_to") {
                    Some(v) if truthy(v) => to_php_string(v),
                    _ => "wp-login.php?checkemail=registered".into(),
                };
                return redirect_exit(ctx, &r, true);
            }
            Err(e) => {
                errors_value = wp_error_to_value(&e);
                errors = e;
            }
        }
    } else {
        errors_value = wp_error_to_value(&errors);
    }
    let registration_redirect = request_value_nonempty(ctx, "redirect_to");
    let redirect_to = to_php_string(&apply_filters(ctx, "registration_redirect", registration_redirect, &[errors_value]));
    let msg = wp_get_admin_notice(
        ctx,
        &__(ctx, "Register For This Site"),
        &json!({"type": "info", "additional_classes": ["message", "register"]}),
    );
    login_header(ctx, Some(&__(ctx, "Registration Form")), &msg, Some(&errors));
    echo(
        ctx,
        &format!(
            "\t\t<form name=\"registerform\" id=\"registerform\" action=\"{}\" method=\"post\" novalidate=\"novalidate\">\n\t\t\t<p>\n\t\t\t\t<label for=\"user_login\">{}</label>\n\t\t\t\t<input type=\"text\" name=\"user_login\" id=\"user_login\" class=\"input ltr\" value=\"{}\" size=\"20\" autocapitalize=\"off\" autocomplete=\"username\" required=\"required\" />\n\t\t\t</p>\n\t\t\t<p>\n\t\t\t\t<label for=\"user_email\">{}</label>\n\t\t\t\t<input type=\"email\" name=\"user_email\" id=\"user_email\" class=\"input\" value=\"{}\" size=\"25\" autocomplete=\"email\" required=\"required\" />\n\t\t\t</p>\n\t\t\t",
            esc_url(ctx, &site_url_scheme(ctx, "wp-login.php?action=register", Some("login_post"))),
            __(ctx, "Username"),
            esc_attr(ctx, &user_login),
            __(ctx, "Email"),
            esc_attr(ctx, &user_email)
        ),
    );
    do_action_out(ctx, "register_form", &[]);
    echo(
        ctx,
        &format!(
            "\t\t\t<p id=\"reg_passmail\">\n\t\t\t\t{}\t\t\t</p>\n\t\t\t<input type=\"hidden\" name=\"redirect_to\" value=\"{}\" />\n\t\t\t<p class=\"submit\">\n\t\t\t\t<input type=\"submit\" name=\"wp-submit\" id=\"wp-submit\" class=\"button button-primary button-large\" value=\"{}\" />\n\t\t\t</p>\n\t\t</form>\n\n\t\t<p id=\"nav\">\n\t\t\t<a class=\"wp-login-log-in\" href=\"{}\">{}</a>\n\t\t\t",
            __(ctx, "Registration confirmation will be emailed to you."),
            esc_attr(ctx, &redirect_to),
            esc_attr__(ctx, "Register"),
            esc_url(ctx, &wp_login_url(ctx, "", false)),
            __(ctx, "Log in")
        ),
    );
    echo(ctx, &esc_html(ctx, login_link_separator));
    echo(ctx, &lost_password_link(ctx));
    echo(ctx, "\t\t</p>\n\t\t");
    login_footer(ctx, "user_login");
    finish_page(ctx)
}

fn login(ctx: &Ctx, action: &str, interim: bool, login_link_separator: &str) -> RfResult<Response> {
    let cc = rf_auth::cookie_constants(ctx);
    let mut secure_cookie: Option<bool> = None;
    let customize_login = request_isset(ctx, "customize-login");
    if customize_login {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "customize-base");
    }

    // If the user wants SSL but the session is not SSL, force a secure cookie.
    if let Some(log) = post_str(ctx, "log").filter(|l| !empty(Some(l)))
        && !rf_auth::constants::force_ssl_admin(ctx)
    {
        let user_name = rf_formatting::sanitize::sanitize_user(ctx, log, false);
        let mut user = rf_auth::users::get_user_by(ctx, "login", &user_name)?;
        if user.is_none() && user_name.find('@').is_some_and(|p| p > 0) {
            user = rf_auth::users::get_user_by(ctx, "email", &user_name)?;
        }
        if let Some(u) = user
            && rf_auth::users::get_user_option(ctx, "use_ssl", u.id)?.is_some_and(|v| truthy(&v)) {
                secure_cookie = Some(true);
                ctx.env_mut().force_ssl_admin = Some(true);
            }
    }

    let mut redirect_to = match request_str(ctx, "redirect_to") {
        Some(r) => {
            let mut r = r.to_string();
            if secure_cookie == Some(true) && r.contains("wp-admin") && r.starts_with("http://") {
                r = format!("https://{}", &r[7..]);
            }
            r
        }
        None => admin_url(ctx, ""),
    };
    let reauth = ctx.req.param_value("reauth").is_some_and(truthy);

    // `wp_signon()` reads the slashed `$_POST['log']` / `$_POST['pwd']` (wp_magic_quotes);
    // the web installer hashes `wp_slash( $admin_password )`, so passwords containing `'`, `"`
    // or `\` only verify when slashed the same way. RustFolio request data is unslashed.
    let mut creds = rf_auth::authenticate::Credentials::from_post(ctx);
    creds.user_login = rf_formatting::phpfn::addslashes(&creds.user_login);
    creds.user_password = rf_formatting::phpfn::addslashes(&creds.user_password);
    let mut user = rf_auth::wp_signon(ctx, Some(creds), secure_cookie)?;
    ctx.check_exit()?;

    if ctx.req.cookie(&cc.logged_in_cookie).is_none_or(|c| empty(Some(c)))
        && post_isset(ctx, "testcookie")
        && ctx.req.cookie(&cc.test_cookie).is_none_or(|c| empty(Some(c)))
    {
        user = Err(WpError::new(
            "test_cookie",
            sprintf(
                &__(ctx, "<strong>Error:</strong> Cookies are blocked or not supported by your browser. You must <a href=\"%s\">enable cookies</a> to use WordPress."),
                &[&__(ctx, "https://developer.wordpress.org/advanced-administration/wordpress/cookies/#enable-cookies-in-your-browser")],
            ),
        ));
    }

    let requested_redirect_to = request_str(ctx, "redirect_to").unwrap_or("").to_string();
    redirect_to = apply_filters_str(
        ctx,
        "login_redirect",
        redirect_to,
        &[json!(requested_redirect_to), user_value(&user)],
    );

    if let Ok(u) = &user
        && !reauth
    {
        if interim {
            let message = format!("<p class=\"message\">{}</p>", __(ctx, "You have logged in successfully."));
            ctx.st::<LoginGlobals>().borrow_mut().interim_login = InterimLogin::Success;
            login_header(ctx, Some(""), &message, None);
            echo(ctx, "\t\t\t\t</div>\n\t\t\t\t");
            do_action_out(ctx, "login_footer", &[]);
            if customize_login {
                let s = format!(
                    "\t\t\t\t\t<script>setTimeout( function(){{ new wp.customize.Messenger({{ url: '{}', channel: 'login' }}).send('login') }}, 1000 );</script>\n\t\t\t\t\t",
                    crate::bridges::wp_customize_url(ctx)
                );
                print_inline_script(ctx, &rf_assets::tags::wp_remove_surrounding_empty_script_tags(&s));
            }
            echo(ctx, "\t\t\t\t</body></html>\n\t\t\t\t");
            return finish_page(ctx);
        }

        let wp_user = rf_models::users::get_userdata(ctx, u.id)?.unwrap_or_default();
        let has_cap = |cap: &str| rf_models::capabilities::user_can_obj(ctx, &wp_user, cap, &[]);
        if wp_user.id > 0 && has_cap("manage_options") {
            let admin_email_lifespan = get_option_i64(ctx, "admin_email_lifespan");
            let interval = rf_core::php::value_intval(&apply_filters(
                ctx,
                "admin_email_check_interval",
                json!(6 * rf_auth::constants::MONTH_IN_SECONDS),
                &[],
            ));
            if interval > 0 && ctx.time() > admin_email_lifespan {
                let locale = rf_l10n::get_user_locale(ctx, u.id);
                redirect_to = rf_auth::fmt::add_query_arg(
                    &[("action", Some("confirm_admin_email")), ("wp_lang", Some(&locale))],
                    &wp_login_url(ctx, &redirect_to, false),
                );
            }
        }

        if redirect_to.is_empty() || redirect_to == "0" || redirect_to == "wp-admin/" || redirect_to == admin_url(ctx, "") {
            if !has_cap("edit_posts") {
                redirect_to = if has_cap("read") { admin_url(ctx, "profile.php") } else { home_url(ctx, "") };
            }
            return redirect_exit(ctx, &redirect_to, false);
        }
        return redirect_exit(ctx, &redirect_to, true);
    }

    let mut errors = match &user {
        Err(e) => e.clone(),
        Ok(_) => WpError::default(),
    };
    if ctx.req.get.get("loggedout").is_some_and(truthy) || reauth {
        errors = WpError::default();
    }
    let post_empty = ctx.req.post.as_object().is_none_or(|m| m.is_empty());
    if post_empty && errors.get_error_codes() == vec!["empty_username", "empty_password"] {
        errors = WpError::default();
    }

    if interim {
        if !errors.has_errors() {
            errors.add(
                "expired",
                __(ctx, "Your session has expired. Please log in to continue where you left off."),
                Some(json!("message")),
            );
        }
    } else if ctx.req.get.get("loggedout").is_some_and(truthy) {
        errors.add("loggedout", __(ctx, "You are now logged out."), Some(json!("message")));
    } else if get_str(ctx, "registration") == Some("disabled") {
        errors.add("registerdisabled", __(ctx, "<strong>Error:</strong> User registration is currently not allowed."), None);
    } else if redirect_to.contains("about.php?updated") {
        errors.add(
            "updated",
            __(ctx, "<strong>You have successfully updated WordPress!</strong> Please log back in to see what&#8217;s new."),
            Some(json!("message")),
        );
    } else if action == LOGIN_ACTION_ENTERED {
        errors.add("enter_recovery_mode", __(ctx, "Recovery Mode Initialized. Please log in to continue."), Some(json!("message")));
    } else if let Some(r) = get_str(ctx, "redirect_to").filter(|r| r.contains("wp-admin/authorize-application.php")) {
        let query = rf_formatting::url::wp_parse_url(r).and_then(|p| p.query).unwrap_or_default();
        let parsed = rf_core::http::parse_str(&query);
        let message = match parsed.get("app_name").filter(|v| truthy(v)) {
            Some(app) => sprintf(
                &__(ctx, "Please log in to %1$s to authorize %2$s to connect to your account."),
                &[&get_bloginfo(ctx, "name", true), &format!("<strong>{}</strong>", esc_html(ctx, &to_php_string(app)))],
            ),
            None => sprintf(
                &__(ctx, "Please log in to %s to proceed with authorization."),
                &[&get_bloginfo(ctx, "name", true)],
            ),
        };
        errors.add("authorize_application", message, Some(json!("message")));
    }

    let v = apply_filters(ctx, "wp_login_errors", wp_error_to_value(&errors), &[json!(redirect_to)]);
    let errors = wp_error_from_value(&v).unwrap_or_default();

    if reauth {
        rf_auth::wp_clear_auth_cookie(ctx);
    }

    // The global `$user_login` set by `setup_userdata()` whenever the current user is set
    // (`wp_set_current_user()` during `init`, or by a successful `wp_signon()`).
    let mut user_login = match ctx.current_user_id() {
        0 => String::new(),
        id => crate::user::auth_user(ctx, id)?.map(|u| u.user_login).unwrap_or_default(),
    };
    let rp_cookie = format!("wp-resetpass-{}", cc.cookiehash);
    if let Some(c) = ctx.req.cookie(&rp_cookie) {
        user_login = rf_formatting::sanitize::sanitize_user(ctx, &strtok_colon(c), false);
        let uri = ctx.request_uri();
        let rp_path = uri.split('?').next().unwrap_or("").to_string();
        ctx.set_cookie(
            &rp_cookie,
            " ",
            ctx.time() - rf_auth::constants::YEAR_IN_SECONDS,
            &rp_path,
            &cc.cookie_domain,
            is_ssl(ctx),
            true,
        );
    }

    login_header(ctx, Some(&__(ctx, "Log In")), "", Some(&errors));

    if let Some(log) = ctx.req.post.get("log").filter(|v| !v.is_null()) {
        let code = errors.get_error_code();
        user_login = if code == "incorrect_password" || code == "empty_password" { to_php_string(log) } else { String::new() };
    }
    let rememberme = ctx.req.post.get("rememberme").is_some_and(truthy);
    let has_errors = errors.has_errors();
    let mut aria = "";
    if has_errors {
        aria = " aria-describedby=\"login_error\"";
    }
    if has_errors && errors.get_error_data(None).and_then(Value::as_str) == Some("message") {
        aria = " aria-describedby=\"login-message\"";
    }

    rf_assets::scripts::wp_enqueue_script_handle(ctx, "user-profile");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-tooltip");

    echo(
        ctx,
        &format!(
            "\n\t\t<form name=\"loginform\" id=\"loginform\" action=\"{}\" method=\"post\">\n\t\t\t<p>\n\t\t\t\t<label for=\"user_login\">{}</label>\n\t\t\t\t<input type=\"text\" name=\"log\" id=\"user_login\"{aria} class=\"input ltr\" value=\"{}\" size=\"20\" autocapitalize=\"off\" autocomplete=\"username\" required=\"required\" />\n\t\t\t</p>\n\n\t\t\t<div class=\"user-pass-wrap\">\n\t\t\t\t<label for=\"user_pass\">{}</label>\n\t\t\t\t<div class=\"wp-pwd\">\n\t\t\t\t\t<input type=\"password\" name=\"pwd\" id=\"user_pass\"{aria} class=\"input password-input ltr\" value=\"\" size=\"20\" autocomplete=\"current-password\" spellcheck=\"false\" required=\"required\" />\n\t\t\t\t\t<button type=\"button\" class=\"button button-secondary wp-hide-pw hide-if-no-js\" data-toggle=\"0\" aria-label=\"{}\">\n\t\t\t\t\t\t<span class=\"dashicons dashicons-visibility\" aria-hidden=\"true\"></span>\n\t\t\t\t\t</button>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t\t",
            esc_url(ctx, &site_url_scheme(ctx, "wp-login.php", Some("login_post"))),
            __(ctx, "Username or Email Address"),
            esc_attr(ctx, &user_login),
            __(ctx, "Password"),
            esc_attr__(ctx, "Show password"),
        ),
    );
    do_action_out(ctx, "login_form", &[]);
    echo(ctx, "\t\t\t");
    let help = apply_filters_str(
        ctx,
        "login_remember_me_help_text",
        __(ctx, "Selecting \"Remember Me\" increases the length of time until you&#8217;re asked to log in again on this device. To keep your account secure, use this option only on your personal devices."),
        &[],
    );
    echo(
        ctx,
        &format!(
            "\t\t\t<p class=\"forgetmenot\">\n\t\t\t\t<input name=\"rememberme\" type=\"checkbox\" id=\"rememberme\" value=\"forever\" {} />\n\t\t\t\t<label for=\"rememberme\">{}</label>\n\t\t\t\t",
            checked(rememberme),
            esc_html__(ctx, "Remember Me")
        ),
    );
    let toggletip = wp_get_toggletip(ctx, &help, &json!({"id": "rememberme-help-toggletip", "label": __(ctx, "Help")}));
    echo(ctx, &toggletip);
    echo(
        ctx,
        &format!(
            "\t\t\t</p>\n\t\t\t<p class=\"submit\">\n\t\t\t\t<input type=\"submit\" name=\"wp-submit\" id=\"wp-submit\" class=\"button button-primary button-large\" value=\"{}\" />\n\t\t\t\t",
            esc_attr__(ctx, "Log In")
        ),
    );
    if interim {
        echo(ctx, "\t\t\t\t\t<input type=\"hidden\" name=\"interim-login\" value=\"1\" />\n\t\t\t\t\t");
    } else {
        echo(
            ctx,
            &format!(
                "\t\t\t\t\t<input type=\"hidden\" name=\"redirect_to\" value=\"{}\" />\n\t\t\t\t\t",
                esc_attr(ctx, &redirect_to)
            ),
        );
    }
    if customize_login {
        echo(ctx, "\t\t\t\t\t<input type=\"hidden\" name=\"customize-login\" value=\"1\" />\n\t\t\t\t\t");
    }
    echo(ctx, "\t\t\t\t<input type=\"hidden\" name=\"testcookie\" value=\"1\" />\n\t\t\t</p>\n\t\t</form>\n\n\t\t");

    if !interim {
        echo(ctx, "\t\t\t<p id=\"nav\">\n\t\t\t\t");
        if truthy(&get_option(ctx, "users_can_register")) {
            let reg = nav_register_link(ctx);
            echo(ctx, &reg);
            echo(ctx, &esc_html(ctx, login_link_separator));
        }
        echo(ctx, &lost_password_link(ctx));
        echo(ctx, "\t\t\t</p>\n\t\t\t");
    }

    let mut login_script = String::from("function wp_attempt_focus() {setTimeout( function() {try {");
    if !user_login.is_empty() && user_login != "0" {
        login_script.push_str("d = document.getElementById( \"user_pass\" ); d.value = \"\";");
    } else {
        login_script.push_str("d = document.getElementById( \"user_login\" );");
        if errors.get_error_code() == "invalid_username" {
            login_script.push_str("d.value = \"\";");
        }
    }
    login_script.push_str("d.focus(); d.select();} catch( er ) {}}, 200);}\n");
    let error = ctx.st::<LoginGlobals>().borrow().error.clone();
    if apply_filters_bool(ctx, "enable_login_autofocus", true, &[]) && (error.is_empty() || error == "0") {
        login_script.push_str("wp_attempt_focus();\n");
    }
    login_script.push_str("if ( typeof wpOnload === 'function' ) { wpOnload() }");
    print_inline_script(ctx, &login_script);

    if interim {
        let s = "\t\t\t<script>\n\t\t\t( function() {\n\t\t\t\ttry {\n\t\t\t\t\tvar i, links = document.getElementsByTagName( 'a' );\n\t\t\t\t\tfor ( i in links ) {\n\t\t\t\t\t\tif ( links[i].href ) {\n\t\t\t\t\t\t\tlinks[i].target = '_blank';\n\t\t\t\t\t\t}\n\t\t\t\t\t}\n\t\t\t\t} catch( er ) {}\n\t\t\t}());\n\t\t\t</script>\n\t\t\t";
        print_inline_script(ctx, &rf_assets::tags::wp_remove_surrounding_empty_script_tags(s));
    }

    login_footer(ctx, "");
    finish_page(ctx)
}
