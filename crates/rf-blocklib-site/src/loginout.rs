//! `core/loginout` (wp-includes/blocks/loginout.php), with local ports of
//! `wp_loginout()` and `wp_login_form()` (general-template.php), which no other crate
//! provides.

use crate::util::*;
use rf_blocks::Block;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{to_php_string, truthy as php_truthy};
use rf_core::{Ctx, Map, Value, json};

/// `( is_ssl() ? 'https://' : 'http://' ) . $_SERVER['HTTP_HOST'] . $_SERVER['REQUEST_URI']`.
pub fn current_url(ctx: &Ctx) -> String {
    format!(
        "{}{}{}",
        if rf_core::links::is_ssl(ctx) { "https://" } else { "http://" },
        ctx.req.host,
        ctx.request_uri()
    )
}

/// `wp_loginout( $redirect, false )` — the filtered (`loginout`) link.
pub fn wp_loginout(ctx: &Ctx, redirect: &str) -> String {
    let link = if !rf_models::users::is_user_logged_in(ctx) {
        format!("<a href=\"{}\">{}</a>", esc_url(ctx, &rf_core::links::wp_login_url(ctx, redirect, false)), t(ctx, "Log in"))
    } else {
        format!("<a href=\"{}\">{}</a>", esc_url(ctx, &rf_auth::nonces::wp_logout_url(ctx, redirect)), t(ctx, "Log out"))
    };
    apply_filters_str(ctx, "loginout", link, &[])
}

/// `wp_login_form( $args )` with `'echo' => false` — returns the form markup.
pub fn wp_login_form(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({
        "echo": true,
        "redirect": current_url(ctx),
        "form_id": "loginform",
        "label_username": t(ctx, "Username or Email Address"),
        "label_password": t(ctx, "Password"),
        "label_remember": t(ctx, "Remember Me"),
        "label_log_in": t(ctx, "Log In"),
        "id_username": "user_login",
        "id_password": "user_pass",
        "id_remember": "rememberme",
        "id_submit": "wp-submit",
        "remember": true,
        "value_username": "",
        "value_remember": false,
        "required_username": false,
        "required_password": false,
    });
    let defaults = apply_filters(ctx, "login_form_defaults", defaults, &[]);
    let args = rf_core::util::wp_parse_args(args, &defaults);
    let a: Map<String, Value> = as_map(&args);
    let g = |k: &str| a.get(k).map(to_php_string).unwrap_or_default();
    let b = |k: &str| a.get(k).is_some_and(php_truthy);

    let login_form_top = to_php_string(&apply_filters(ctx, "login_form_top", Value::String(String::new()), std::slice::from_ref(&args)));
    let login_form_middle = to_php_string(&apply_filters(ctx, "login_form_middle", Value::String(String::new()), std::slice::from_ref(&args)));
    let login_form_bottom = to_php_string(&apply_filters(ctx, "login_form_bottom", Value::String(String::new()), std::slice::from_ref(&args)));

    let direction_style = if rf_l10n::is_rtl(ctx) { " style=\"direction: ltr;\"" } else { "" };

    let mut form = format!(
        "<form name=\"{0}\" id=\"{0}\" action=\"{1}\" method=\"post\">",
        esc_attr(ctx, &g("form_id")),
        esc_url(ctx, &rf_core::links::site_url_scheme(ctx, "wp-login.php", Some("login_post")))
    );
    form.push_str(&login_form_top);
    form.push_str(&format!(
        "<p class=\"login-username\">\n\t\t\t\t<label for=\"{0}\">{1}</label>\n\t\t\t\t<input type=\"text\" name=\"log\" id=\"{0}\" autocomplete=\"username\" class=\"input\" value=\"{2}\" size=\"20\"{3}{4} />\n\t\t\t</p>",
        esc_attr(ctx, &g("id_username")),
        esc_html(ctx, &g("label_username")),
        esc_attr(ctx, &g("value_username")),
        if b("required_username") { " required=\"required\"" } else { "" },
        direction_style
    ));
    form.push_str(&format!(
        "<p class=\"login-password\">\n\t\t\t\t<label for=\"{0}\">{1}</label>\n\t\t\t\t<input type=\"password\" name=\"pwd\" id=\"{0}\" autocomplete=\"current-password\" spellcheck=\"false\" class=\"input\" value=\"\" size=\"20\"{2}{3} />\n\t\t\t</p>",
        esc_attr(ctx, &g("id_password")),
        esc_html(ctx, &g("label_password")),
        if b("required_password") { " required=\"required\"" } else { "" },
        direction_style
    ));
    form.push_str(&login_form_middle);
    if b("remember") {
        form.push_str(&format!(
            "<p class=\"login-remember\"><label><input name=\"rememberme\" type=\"checkbox\" id=\"{}\" value=\"forever\"{} /> {}</label></p>",
            esc_attr(ctx, &g("id_remember")),
            if b("value_remember") { " checked=\"checked\"" } else { "" },
            esc_html(ctx, &g("label_remember"))
        ));
    }
    form.push_str(&format!(
        "<p class=\"login-submit\">\n\t\t\t\t<input type=\"submit\" name=\"wp-submit\" id=\"{}\" class=\"button button-primary\" value=\"{}\" />\n\t\t\t\t<input type=\"hidden\" name=\"redirect_to\" value=\"{}\" />\n\t\t\t</p>",
        esc_attr(ctx, &g("id_submit")),
        esc_attr(ctx, &g("label_log_in")),
        esc_url(ctx, &g("redirect"))
    ));
    form.push_str(&login_form_bottom);
    form.push_str("</form>");
    form
}

/// `render_block_core_loginout( $attributes )`.
pub fn render_block_core_loginout(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let attributes = as_map(attributes);
    let user_logged_in = rf_models::users::is_user_logged_in(ctx);
    let mut classes = if user_logged_in { "logged-in" } else { "logged-out" }.to_string();
    let redirect = if truthy(&attributes, "redirectToCurrent") { current_url(ctx) } else { String::new() };
    let mut contents = wp_loginout(ctx, &redirect);

    if !user_logged_in && !empty(&attributes, "displayLoginAsForm") {
        classes.push_str(" has-login-form");
        contents = wp_login_form(ctx, &json!({"echo": false}));
        if rf_theme::wp_is_block_theme(ctx) {
            let mut processor = rf_html::TagProcessor::new(contents.clone());
            while processor.next_tag("input") {
                if processor.get_attribute_str("type").as_deref() == Some("submit") && processor.get_attribute_str("name").as_deref() == Some("wp-submit") {
                    processor.add_class("wp-block-button__link");
                    processor.add_class(&rf_theme::wp_theme_get_element_class_name("button"));
                    contents = processor.get_updated_html();
                    break;
                }
            }
        }
    }
    let wrapper_attributes = wrapper(ctx, &[("class", &classes)]);
    format!("<div {wrapper_attributes}>{contents}</div>")
}
