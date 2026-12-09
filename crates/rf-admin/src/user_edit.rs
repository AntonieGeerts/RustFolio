//! User editing: `wp-admin/user-edit.php`, `wp-admin/profile.php`, `wp-admin/user-new.php`,
//! `edit_user()` / `add_user()` / `get_user_to_edit()` (wp-admin/includes/user.php) and
//! `admin_color_scheme_picker()` (misc.php).

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::screen::{HelpTab, get_current_screen};
use crate::template::{NoticeArgs, get_submit_button_attrs, submit_button, wp_admin_notice, wp_dropdown_roles};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Response, RfResult, Value, WpError, json};
use rf_models::User;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// Request-local overrides of `$_POST` values (PHP code that rewrites `$_POST[...]`, e.g.
/// `send_confirmation_on_profile_email()` resetting `$_POST['email']`).
#[derive(Default)]
pub struct PostOverrides(pub IndexMap<String, String>);

/// `$_POST[ $key ]` honouring [`PostOverrides`].
fn p(ctx: &Ctx, key: &str) -> Option<String> {
    if let Some(v) = ctx.st::<PostOverrides>().borrow().0.get(key) {
        return Some(v.clone());
    }
    post(ctx, key)
}

/// `get_user_to_edit( $user_id )`: the user with `filter = 'edit'`.
pub fn get_user_to_edit(ctx: &Ctx, user_id: u64) -> RfResult<Option<User>> {
    rf_models::users::get_userdata(ctx, user_id)
}

/// `$profile_user->$field` for a user filtered for `edit` (`sanitize_user_field( .., 'edit' )`).
pub fn edit_field(ctx: &Ctx, user: &User, field: &str) -> String {
    let raw = rf_models::users::user_get(ctx, user, field);
    to_php_string(&rf_models::users::sanitize_user_field(ctx, field, raw, user.id, "edit"))
}

/// `edit_user( $user_id )` (and `add_user()` with `user_id = 0`): validates `$_POST` and
/// updates/creates the user. `Ok(Err(errors))` = the `WP_Error` PHP returns.
pub fn edit_user(ctx: &Ctx, user_id: u64) -> RfResult<Result<u64, WpError>> {
    let update = user_id != 0;
    let mut user = Map::new();
    let mut user_login = String::new();
    if update {
        user.insert("ID".into(), json!(user_id));
        if let Some(u) = rf_models::users::get_userdata(ctx, user_id)? {
            user_login = u.user_login.clone();
        }
    } else if let Some(l) = p(ctx, "user_login") {
        user_login = rf_formatting::sanitize::sanitize_user(ctx, &l, true);
    }
    if update || post_isset(ctx, "user_login") {
        user.insert("user_login".into(), json!(user_login));
    }
    let mut errors = WpError::default();
    let pass1 = p(ctx, "pass1").map(|s| s.trim().to_string()).unwrap_or_default();
    let pass2 = p(ctx, "pass2").map(|s| s.trim().to_string()).unwrap_or_default();
    let current = current_user_id(ctx);
    if let Some(role) = p(ctx, "role")
        && can(ctx, "promote_users")
        && (user_id == 0 || can_id(ctx, "promote_user", user_id))
    {
        let new_role = sanitize_text_field(ctx, &role);
        let editable = crate::users::get_editable_roles(ctx);
        if !new_role.is_empty() && !editable.contains_key(&new_role) {
            return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to give users that role."), 403));
        }
        let potential_has_promote = rf_models::roles::wp_roles(ctx)
            .borrow()
            .roles
            .get(&new_role)
            .and_then(|r| r.get("capabilities"))
            .and_then(|c| c.get("promote_users"))
            .is_some_and(truthy);
        if current != user_id || potential_has_promote {
            user.insert("role".into(), json!(new_role));
        }
    }
    if let Some(email) = p(ctx, "email") {
        if rf_formatting::sanitize::is_email(ctx, &email).is_some() {
            user.insert("user_email".into(), json!(email));
        } else {
            errors.add("invalid_email", __(ctx, "<strong>Error:</strong> The email address is not correct."), Some(json!({"form-field": "email"})));
        }
    }
    if let Some(url) = p(ctx, "url") {
        if url.is_empty() || url == "0" || url == "http://" {
            user.insert("user_url".into(), json!(""));
        } else {
            let u = rf_formatting::escape::sanitize_url(ctx, &url, None);
            let protocols: Vec<String> = rf_formatting::escape::wp_allowed_protocols(ctx).iter().map(|p| regex::escape(p)).collect();
            let re = regex::Regex::new(&format!("(?is)^({}):", protocols.join("|"))).unwrap();
            let u = if re.is_match(&u) { u } else { format!("http://{u}") };
            user.insert("user_url".into(), json!(u));
        }
    }
    for f in ["first_name", "last_name", "nickname", "display_name"] {
        if let Some(v) = p(ctx, f) {
            user.insert(f.into(), json!(sanitize_text_field(ctx, &v)));
        }
    }
    if let Some(d) = p(ctx, "description") {
        user.insert("description".into(), json!(d.trim()));
    }
    let contact_user = if update { rf_models::users::get_userdata(ctx, user_id)? } else { None };
    for method in rf_models::users::wp_get_user_contact_methods(ctx, contact_user.as_ref()).keys() {
        if let Some(v) = p(ctx, method) {
            user.insert(method.clone(), json!(sanitize_text_field(ctx, &v)));
        }
    }
    if let Some(l) = p(ctx, "locale") {
        let mut locale = sanitize_text_field(ctx, &l);
        if locale == "site-default" {
            locale.clear();
        } else if locale.is_empty() {
            locale = "en_US".into();
        } else if !rf_l10n::get_available_languages(ctx, None).contains(&locale) {
            // wp_download_language_pack() needs api.wordpress.org: never available here.
            locale.clear();
        }
        user.insert("locale".into(), json!(locale));
    }
    if update {
        let flag = |k: &str| if p(ctx, k).as_deref() == Some("false") { "false" } else { "true" };
        user.insert("rich_editing".into(), json!(flag("rich_editing")));
        user.insert("syntax_highlighting".into(), json!(flag("syntax_highlighting")));
        user.insert("infinite_scrolling".into(), json!(flag("infinite_scrolling")));
        user.insert("admin_color".into(), json!(p(ctx, "admin_color").map(|c| sanitize_text_field(ctx, &c)).unwrap_or_else(|| "modern".into())));
        user.insert("show_admin_bar_front".into(), json!(if p(ctx, "admin_bar_front").is_some() { "true" } else { "false" }));
    }
    user.insert("comment_shortcuts".into(), json!(if p(ctx, "comment_shortcuts").as_deref() == Some("true") { "true" } else { "" }));
    let use_ssl = p(ctx, "use_ssl").is_some_and(|v| !v.is_empty() && v != "0");
    user.insert("use_ssl".into(), json!(if use_ssl { 1 } else { 0 }));
    if user.get("user_login").map(to_php_string).as_deref() == Some("") {
        errors.add("user_login", __(ctx, "<strong>Error:</strong> Please enter a username."), None);
    }
    if update && user.get("nickname").is_none_or(|v| !truthy(v)) {
        errors.add("nickname", __(ctx, "<strong>Error:</strong> Please enter a nickname."), None);
    }
    do_action(ctx, "check_passwords", &[json!(user_login), json!(pass1), json!(pass2)]);
    if !update && (pass1.is_empty() || pass1 == "0") {
        errors.add("pass", __(ctx, "<strong>Error:</strong> Please enter a password."), Some(json!({"form-field": "pass1"})));
    }
    if pass1.contains('\\') {
        errors.add("pass", __(ctx, "<strong>Error:</strong> Passwords may not contain the character \"\\\"."), Some(json!({"form-field": "pass1"})));
    }
    if (update || !(pass1.is_empty() || pass1 == "0")) && pass1 != pass2 {
        errors.add(
            "pass",
            __(ctx, "<strong>Error:</strong> Passwords do not match. Please enter the same password in both password fields."),
            Some(json!({"form-field": "pass1"})),
        );
    }
    if !(pass1.is_empty() || pass1 == "0") {
        // `$user->user_pass = $pass1`: the slashed `$_POST['pass1']` (wp_magic_quotes) is
        // what WordPress hashes, and what wp_signon() checks.
        user.insert("user_pass".into(), json!(rf_formatting::phpfn::addslashes(&pass1)));
    }
    if !update && let Some(l) = p(ctx, "user_login") && !rf_models::users::validate_username(ctx, &l) {
        errors.add("user_login", __(ctx, "<strong>Error:</strong> This username is invalid because it uses illegal characters. Please enter a valid username."), None);
    }
    if !update && rf_models::users::username_exists(ctx, &user_login)?.is_some() {
        errors.add("user_login", __(ctx, "<strong>Error:</strong> This username is already registered. Please choose another one."), None);
    }
    let illegal = crate::screen::value_to_str_list(&apply_filters(ctx, "illegal_user_logins", json!([]), &[]));
    if illegal.iter().any(|l| l.to_lowercase() == user_login.to_lowercase()) {
        errors.add("invalid_username", __(ctx, "<strong>Error:</strong> Sorry, that username is not allowed."), None);
    }
    let email = user.get("user_email").map(to_php_string).unwrap_or_default();
    if email.is_empty() || email == "0" {
        errors.add("empty_email", __(ctx, "<strong>Error:</strong> Please enter an email address."), Some(json!({"form-field": "email"})));
    } else if rf_formatting::sanitize::is_email(ctx, &email).is_none() {
        errors.add("invalid_email", __(ctx, "<strong>Error:</strong> The email address is not correct."), Some(json!({"form-field": "email"})));
    } else if let Some(owner) = rf_models::users::email_exists(ctx, &email)?
        && (!update || owner != user_id)
    {
        errors.add("email_exists", __(ctx, "<strong>Error:</strong> This email is already registered. Please choose another one."), Some(json!({"form-field": "email"})));
    }
    // `user_profile_update_errors` (by reference): callbacks return the WP_Error as a value.
    let errs_v = apply_filters(ctx, "user_profile_update_errors", rf_auth::users::wp_error_to_value(&errors), &[json!(update), Value::Object(user.clone())]);
    if let Some(e2) = rf_auth::users::wp_error_from_value(&errs_v) {
        errors = e2;
    }
    if errors.has_errors() {
        return Ok(Err(errors));
    }
    if update {
        rf_models::users::wp_update_user(ctx, &Value::Object(user))
    } else {
        let id = rf_models::users::wp_insert_user(ctx, &Value::Object(user))?;
        let notify = if post_isset(ctx, "send_user_notification") { "both" } else { "admin" };
        let idv = match &id {
            Ok(i) => json!(i),
            Err(e) => rf_auth::users::wp_error_to_value(e),
        };
        do_action(ctx, "edit_user_created_user", &[idv, json!(notify)]);
        Ok(id)
    }
}

/// `add_user()`.
pub fn add_user(ctx: &Ctx) -> RfResult<Result<u64, WpError>> {
    edit_user(ctx, 0)
}

/// `admin_color_scheme_picker( $user_id )` (hooked to `admin_color_scheme_picker`).
pub fn admin_color_scheme_picker(ctx: &Ctx, user_id: u64) {
    let mut schemes = rf_assets::default_styles::admin_css_colors(ctx);
    schemes.sort_by(|a, b| a.key.cmp(&b.key));
    if schemes.iter().any(|s| s.key == "modern") {
        let mut ordered = Vec::new();
        for k in ["modern", "fresh", "light"] {
            if let Some(s) = schemes.iter().find(|s| s.key == k) {
                ordered.push(s.clone());
            }
        }
        for s in &schemes {
            if !["modern", "fresh", "light"].contains(&s.key.as_str()) {
                ordered.push(s.clone());
            }
        }
        schemes = ordered;
    }
    let mut current = to_php_string(&rf_models::users::get_user_option(ctx, "admin_color", user_id));
    if current.is_empty() || !schemes.iter().any(|s| s.key == current) {
        current = "modern".into();
    }
    e(ctx, &format!(
        "\t<fieldset id=\"color-picker\" class=\"scheme-list\">\n\t\t<legend class=\"screen-reader-text\"><span>{}</span></legend>\n\t\t",
        __(ctx, "Administration Color Scheme")
    ));
    e(ctx, &crate::util::wp_nonce_field(ctx, "save-color-scheme", "color-nonce", false));
    for s in &schemes {
        let mut icons = Map::new();
        for (k, v) in &s.icon_colors {
            icons.insert(k.clone(), json!(v));
        }
        e(ctx, &format!(
            "\t\t\t<div class=\"color-option {}\">\n\t\t\t\t<input name=\"admin_color\" id=\"admin_color_{k}\" type=\"radio\" value=\"{k}\" {} />\n\t\t\t\t<input type=\"hidden\" class=\"css_url\" value=\"{}\" />\n\t\t\t\t<input type=\"hidden\" class=\"icon_colors\" value=\"{}\" />\n\t\t\t\t<label for=\"admin_color_{k}\">{}</label>\n\t\t\t\t<div class=\"color-palette\">\n\t\t\t\t",
            if s.key == current { "selected" } else { "" },
            checked(&s.key, &current),
            esc_url(ctx, &s.url),
            esc_attr(ctx, &wp_json_encode(&json!({"icons": Value::Object(icons)}))),
            esc_html(ctx, &s.name),
            k = esc_attr(ctx, &s.key),
        ));
        for c in &s.colors {
            e(ctx, &format!("\t\t\t\t\t<div class=\"color-palette-shade\" style=\"background-color: {}\">&nbsp;</div>\n\t\t\t\t\t", esc_attr(ctx, c)));
        }
        e(ctx, "\t\t\t\t</div>\n\t\t\t</div>\n\t\t\t");
    }
    e(ctx, "\t</fieldset>\n\t");
}

fn sessions_count(ctx: &Ctx, user_id: u64) -> usize {
    rf_auth::sessions::SessionTokens::get_instance(ctx, user_id).get_all(ctx).map(|v| v.len()).unwrap_or(0)
}

/// `wp-admin/profile.php`.
pub fn profile_php(ctx: &Ctx) -> RfResult<Response> {
    user_edit_impl(ctx, true)
}

/// `wp-admin/user-edit.php`.
pub fn user_edit_php(ctx: &Ctx) -> RfResult<Response> {
    user_edit_impl(ctx, false)
}

fn user_edit_impl(ctx: &Ctx, profile_constant: bool) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let action = req(ctx, "action").filter(|a| !a.is_empty() && a != "0").map(|a| sanitize_text_field(ctx, &a)).unwrap_or_default();
    let mut user_id = req(ctx, "user_id").map(|v| rf_core::php::absint(&json!(v))).unwrap_or(0);
    let mut wp_http_referer = req(ctx, "wp_http_referer")
        .filter(|v| !v.is_empty() && v != "0")
        .map(|v| rf_formatting::escape::sanitize_url(ctx, &v, None))
        .unwrap_or_default();
    let current = current_user_id(ctx);
    let is_profile = profile_constant || user_id == current;
    if user_id == 0 && is_profile {
        user_id = current;
    } else if user_id == 0 || rf_models::users::get_userdata(ctx, user_id)?.is_none() {
        return Err(die(ctx, &__(ctx, "Invalid user ID.")));
    }
    // The `$user_id` global `wp_admin_bar_edit_menu()` reads.
    ctx.st::<crate::admin_bar::EditMenuGlobals>().borrow_mut().user_id = Some(user_id);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "user-profile");
    let auth_user = rf_auth::users::get_userdata(ctx, user_id)?;
    let app_pw_available = auth_user.as_ref().is_some_and(|u| rf_auth::app_passwords::wp_is_application_passwords_available_for_user(ctx, u));
    if app_pw_available {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "application-passwords");
    }
    let title_fmt = if is_profile { __(ctx, "Profile") } else { __(ctx, "Edit User %s") };
    let edit_users = can(ctx, "edit_users");
    crate::state::set_submenu_file(ctx, if edit_users && !is_profile { "users.php" } else { "profile.php" });
    crate::state::set_parent_file(ctx, if edit_users { "users.php" } else { "profile.php" });
    let help = [
        "Your profile contains information about you (your &#8220;account&#8221;) as well as some personal options related to using WordPress.",
        "You can change your password, turn on keyboard shortcuts, change the color scheme of your WordPress administration screens, and turn off the WYSIWYG (Visual) editor, among other things. You can hide the Toolbar (formerly called the Admin Bar) from the front end of your site, however it cannot be disabled on the admin screens.",
        "You can select the language you wish to use while using the WordPress administration screen without affecting the language site visitors see.",
        "Your username cannot be changed, but you can use other fields to enter your real name or a nickname, and change which name to display on your posts.",
        "You can log out of other devices, such as your phone or a public computer, by clicking the Log Out Everywhere Else button.",
        "Required fields are indicated; the rest are optional. Profile information will only be displayed if your theme is set up to do so.",
        "Remember to click the Update Profile button when you are finished.",
    ]
    .iter()
    .map(|t| format!("<p>{}</p>", __(ctx, t)))
    .collect::<String>();
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &help));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/users-your-profile-screen/\">Documentation on User Profiles</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    wp_http_referer = rf_core::util::remove_query_arg(&["update", "delete_count", "user_id"], &wp_http_referer);
    let user_can_edit = can(ctx, "edit_posts") || can(ctx, "edit_pages");

    // Confirmed email change (send_confirmation_on_profile_email()).
    if is_profile && get_isset(ctx, "newuseremail") && current != 0 {
        let new_email = rf_models::users::get_user_meta(ctx, current, "_new_email", true);
        let hash = new_email.get("hash").map(to_php_string).unwrap_or_default();
        let given = get(ctx, "newuseremail").unwrap_or_default();
        if truthy(&new_email) && !hash.is_empty() && hash == given {
            let addr = esc_html(ctx, new_email.get("newemail").map(to_php_string).unwrap_or_default().trim());
            rf_models::users::wp_update_user(ctx, &json!({"ID": current, "user_email": addr}))?.ok();
            rf_models::users::delete_user_meta(ctx, current, "_new_email", None)?;
            return Err(redirect_exit(ctx, &rf_core::util::add_query_arg(&[("updated", Some("true"))], &self_admin_url(ctx, "profile.php"))));
        }
        let _ = rf_auth::redirect::wp_redirect(ctx, &rf_core::util::add_query_arg(&[("error", Some("new-email"))], &self_admin_url(ctx, "profile.php")), 302);
    } else if is_profile && get(ctx, "dismiss").is_some_and(|d| d == format!("{current}_new_email")) {
        check_admin_referer(ctx, &format!("dismiss-{current}_new_email"), "_wpnonce")?;
        rf_models::users::delete_user_meta(ctx, current, "_new_email", None)?;
        return Err(redirect_exit(ctx, &rf_core::util::add_query_arg(&[("updated", Some("true"))], &self_admin_url(ctx, "profile.php"))));
    }

    let mut errors: Option<WpError> = None;
    if action == "update" {
        check_admin_referer(ctx, &format!("update-user_{user_id}"), "_wpnonce")?;
        if !can_id(ctx, "edit_user", user_id) {
            return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit this user.")));
        }
        if is_profile {
            do_action(ctx, "personal_options_update", &[json!(user_id)]);
            if let Some(f) = crate::slots::slots(ctx).profile_email_override
                && let Some(email) = f(ctx)
            {
                ctx.st::<PostOverrides>().borrow_mut().0.insert("email".into(), email);
            }
        } else {
            do_action(ctx, "edit_user_profile_update", &[json!(user_id)]);
        }
        ctx.check_exit()?;
        match edit_user(ctx, user_id)? {
            Ok(_) => {
                let mut redirect = rf_core::util::add_query_arg(&[("updated", Some("1"))], &crate::links::get_edit_user_link(ctx, user_id));
                if !wp_http_referer.is_empty() {
                    redirect = rf_core::util::add_query_arg(&[("wp_http_referer", Some(&rf_core::util::urlencode(&wp_http_referer)))], &redirect);
                }
                return Err(redirect_exit(ctx, &redirect));
            }
            Err(e) => errors = Some(e),
        }
    }

    let Some(profile_user) = get_user_to_edit(ctx, user_id)? else {
        return Err(die(ctx, &__(ctx, "Invalid user ID.")));
    };
    if !can_id(ctx, "edit_user", user_id) {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit this user.")));
    }
    let pf = |f: &str| edit_field(ctx, &profile_user, f);
    let title = sprintf(&title_fmt, &[&pf("display_name")]);
    crate::state::set_title(ctx, &title);
    admin_header(ctx)?;
    e(ctx, "\n\t\t");
    if get_isset(ctx, "updated") {
        let mut message = if is_profile {
            format!("<p><strong>{}</strong></p>", __(ctx, "Profile updated."))
        } else {
            format!("<p><strong>{}</strong></p>", __(ctx, "User updated."))
        };
        if !wp_http_referer.is_empty() && !wp_http_referer.contains("user-new.php") && !is_profile {
            let target = rf_auth::redirect::wp_validate_redirect(ctx, &rf_formatting::escape::sanitize_url(ctx, &wp_http_referer, None), &self_admin_url(ctx, "users.php"));
            message.push_str(&format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &target), __(ctx, "&larr; Go to Users")));
        }
        wp_admin_notice(ctx, &message, &NoticeArgs { id: "message".into(), dismissible: true, additional_classes: vec!["updated".into()], paragraph_wrap: false, ..Default::default() });
    }
    if get_isset(ctx, "error") {
        let message = if get(ctx, "error").as_deref() == Some("new-email") { __(ctx, "Error while saving the new email address. Please try again.") } else { String::new() };
        wp_admin_notice(ctx, &message, &NoticeArgs { kind: "error".into(), ..Default::default() });
    }
    if let Some(errs) = &errors {
        wp_admin_notice(ctx, &errs.get_error_messages().join("</p>\n<p>"), &NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() });
    }
    e(ctx, &format!("\n\t\t<div class=\"wrap\" id=\"profile-page\">\n\t\t\t<h1 class=\"wp-heading-inline\">\n\t\t\t\t\t{}\t\t\t</h1>\n\n\t\t\t", esc_html(ctx, &title)));
    if !is_profile {
        e(ctx, "\t\t\t\t");
        if can(ctx, "create_users") {
            e(ctx, &format!("\t\t\t\t\t<a href=\"user-new.php\" class=\"page-title-action\">{}</a>\n\t\t\t\t", esc_html__(ctx, "Add User")));
        }
        e(ctx, "\t\t\t");
    }
    e(ctx, &format!(
        "\n\t\t\t<hr class=\"wp-header-end\">\n\n\t\t\t<form id=\"your-profile\" action=\"{}\" method=\"post\" novalidate=\"novalidate\"\n\t\t\t\t",
        esc_url(ctx, &self_admin_url(ctx, if is_profile { "profile.php" } else { "user-edit.php" }))
    ));
    do_action(ctx, "user_edit_form_tag", &[]);
    e(ctx, "\t\t\t\t>\n\t\t\t\t");
    e(ctx, &crate::util::wp_nonce_field(ctx, &format!("update-user_{user_id}"), "_wpnonce", true));
    e(ctx, "\t\t\t\t");
    if !wp_http_referer.is_empty() {
        e(ctx, &format!("\t\t\t\t\t<input type=\"hidden\" name=\"wp_http_referer\" value=\"{}\" />\n\t\t\t\t", esc_url(ctx, &wp_http_referer)));
    }
    e(ctx, &format!(
        "\t\t\t\t<p>\n\t\t\t\t\t<input type=\"hidden\" name=\"from\" value=\"profile\" />\n\t\t\t\t\t<input type=\"hidden\" name=\"checkuser_id\" value=\"{current}\" />\n\t\t\t\t</p>\n\n\t\t\t\t<h2>{}</h2>\n\n\t\t\t\t<table class=\"form-table\" role=\"presentation\">\n\t\t\t\t\t",
        __(ctx, "Personal Options")
    ));
    let rich = pf("rich_editing");
    if !(is_profile && !user_can_edit) && rich == "false" {
        e(ctx, &format!(
            "\t\t\t\t\t\t<tr class=\"user-rich-editing-wrap\">\n\t\t\t\t\t\t\t<th scope=\"row\">{}</th>\n\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t<label for=\"rich_editing\"><input name=\"rich_editing\" type=\"checkbox\" id=\"rich_editing\" value=\"false\" {} />\n\t\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t</tr>\n\t\t\t\t\t",
            __(ctx, "Visual Editor"),
            checked("false", &rich),
            __(ctx, "Disable the visual editor when writing")
        ));
    }
    e(ctx, "\n\t\t\t\t\t");
    let ucan = |cap: &str| rf_models::capabilities::user_can(ctx, profile_user.id, cap, &[]);
    let show_syntax = ucan("edit_theme_options") || ucan("edit_plugins") || ucan("edit_themes");
    e(ctx, "\n\t\t\t\t\t");
    if show_syntax {
        e(ctx, &format!(
            "\t\t\t\t\t<tr class=\"user-syntax-highlighting-wrap\">\n\t\t\t\t\t\t<th scope=\"row\">{}</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t<label for=\"syntax_highlighting\"><input name=\"syntax_highlighting\" type=\"checkbox\" id=\"syntax_highlighting\" value=\"false\" {} />\n\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\t\t\t\t\t",
            __(ctx, "Syntax Highlighting"),
            checked("false", &pf("syntax_highlighting")),
            __(ctx, "Disable syntax highlighting when editing code")
        ));
    }
    e(ctx, "\n\t\t\t\t\t");
    if rf_assets::default_styles::admin_css_colors(ctx).len() > 1 && has_filter(ctx, "admin_color_scheme_picker") {
        e(ctx, &format!("\t\t\t\t\t<tr class=\"user-admin-color-wrap\">\n\t\t\t\t\t\t<th scope=\"row\">{}</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t", __(ctx, "Administration Color Scheme")));
        do_action(ctx, "admin_color_scheme_picker", &[json!(user_id)]);
        e(ctx, "\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\t\t\t\t\t");
    }
    e(ctx, "\n\t\t\t\t\t");
    if !(is_profile && !user_can_edit) {
        e(ctx, &format!(
            "\t\t\t\t\t<tr class=\"user-comment-shortcuts-wrap\">\n\t\t\t\t\t\t<th scope=\"row\">{}</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t<label for=\"comment_shortcuts\">\n\t\t\t\t\t\t\t\t<input type=\"checkbox\" name=\"comment_shortcuts\" id=\"comment_shortcuts\" value=\"true\" {} />\n\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t\t{}\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\t\t\t\t\t",
            __(ctx, "Keyboard Shortcuts"),
            checked("true", &pf("comment_shortcuts")),
            __(ctx, "Enable keyboard shortcuts for comment moderation."),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/keyboard-shortcuts-classic-editor/#keyboard-shortcuts-for-comments\">Documentation on Keyboard Shortcuts</a>")
        ));
    }
    e(ctx, &format!(
        "\n\t\t\t\t\t<tr class=\"show-admin-bar user-admin-bar-front-wrap\">\n\t\t\t\t\t\t<th scope=\"row\">{}</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t<label for=\"admin_bar_front\">\n\t\t\t\t\t\t\t\t<input name=\"admin_bar_front\" type=\"checkbox\" id=\"admin_bar_front\" value=\"1\"{} />\n\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t</label><br />\n\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\n\t\t\t\t\t",
        __(ctx, "Toolbar"),
        checked_bool(crate::admin_bar::_get_admin_bar_pref(ctx, "front", profile_user.id)),
        __(ctx, "Show Toolbar when viewing site")
    ));
    if ucan("upload_files") {
        e(ctx, &format!(
            "\t\t\t\t\t<tr class=\"user-infinite-scrolling-wrap\">\n\t\t\t\t\t\t<th scope=\"row\">{}</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t<label for=\"infinite_scrolling\"><input name=\"infinite_scrolling\" type=\"checkbox\" id=\"infinite_scrolling\" value=\"false\" {} />\n\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\t\t\t\t\t",
            __(ctx, "Infinite Scrolling"),
            checked("false", &pf("infinite_scrolling")),
            __(ctx, "Disable infinite scrolling in the Media Library grid view")
        ));
    }
    e(ctx, "\n\t\t\t\t\t");
    let languages = rf_l10n::get_available_languages(ctx, None);
    let can_install = can(ctx, "install_languages") && crate::options_screens::wp_can_install_language_pack(ctx);
    e(ctx, "\t\t\t\t\t");
    if !languages.is_empty() || can_install {
        e(ctx, &format!(
            "\t\t\t\t\t<tr class=\"user-language-wrap\">\n\t\t\t\t\t\t<th scope=\"row\">\n\t\t\t\t\t\t\t\t\t\t\t\t\t\t<label for=\"locale\">{}<span class=\"dashicons dashicons-translation\" aria-hidden=\"true\"></span></label>\n\t\t\t\t\t\t</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t",
            __(ctx, "Language")
        ));
        let mut user_locale = to_php_string(&rf_models::users::user_get(ctx, &profile_user, "locale"));
        if user_locale == "en_US" {
            user_locale.clear();
        } else if user_locale.is_empty() || !languages.contains(&user_locale) {
            user_locale = "site-default".into();
        }
        let args = rf_l10n::DropdownLanguagesArgs {
            name: "locale".into(),
            id: "locale".into(),
            selected: user_locale,
            languages: languages.clone(),
            show_available_translations: can_install,
            show_option_site_default: true,
            ..Default::default()
        };
        e(ctx, &rf_l10n::wp_dropdown_languages(ctx, &args).unwrap_or_default());
        e(ctx, "\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\t\t\t\t\t");
    }
    e(ctx, "\n\t\t\t\t\t");
    let user_v = profile_user.to_value();
    do_action(ctx, "personal_options", std::slice::from_ref(&user_v));
    e(ctx, "\n\t\t\t\t</table>\n\t\t\t\t");
    if is_profile {
        do_action(ctx, "profile_personal_options", std::slice::from_ref(&user_v));
    }
    e(ctx, &format!(
        "\n\t\t\t\t<h2>{}</h2>\n\n\t\t\t\t<table class=\"form-table\" role=\"presentation\">\n\t\t\t\t\t<tr class=\"user-user-login-wrap\">\n\t\t\t\t\t\t<th><label for=\"user_login\">{}</label></th>\n\t\t\t\t\t\t<td><input type=\"text\" name=\"user_login\" id=\"user_login\" value=\"{}\" readonly=\"readonly\" class=\"regular-text ltr\" /> <span class=\"description\">{}</span></td>\n\t\t\t\t\t</tr>\n\n\t\t\t\t\t",
        __(ctx, "Name"),
        __(ctx, "Username"),
        esc_attr(ctx, &pf("user_login")),
        __(ctx, "Usernames cannot be changed.")
    ));
    if !is_profile && can_id(ctx, "promote_user", profile_user.id) {
        e(ctx, &format!(
            "\t\t\t\t\t\t<tr class=\"user-role-wrap\">\n\t\t\t\t\t\t\t<th><label for=\"role\">{}</label></th>\n\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t<select name=\"role\" id=\"role\">\n\t\t\t\t\t\t\t\t\t",
            __(ctx, "Role")
        ));
        let editable = crate::users::get_editable_roles(ctx);
        let user_role = profile_user.roles.iter().find(|r| editable.contains_key(*r)).cloned().unwrap_or_default();
        e(ctx, &wp_dropdown_roles(ctx, &user_role));
        if !user_role.is_empty() {
            e(ctx, &format!("<option value=\"\">{}</option>", __(ctx, "&mdash; No role for this site &mdash;")));
        } else {
            e(ctx, &format!("<option value=\"\" selected=\"selected\">{}</option>", __(ctx, "&mdash; No role for this site &mdash;")));
        }
        e(ctx, "\t\t\t\t\t\t\t</select>\n\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t</tr>\n\t\t\t\t\t");
    }
    e(ctx, "\n\t\t\t\t\t");
    for (field, label, autocomplete) in [("first_name", "First Name", "given-name"), ("last_name", "Last Name", "family-name")] {
        e(ctx, &format!(
            "\n\t\t\t\t\t<tr class=\"user-{}-wrap\">\n\t\t\t\t\t\t<th><label for=\"{field}\">{}</label></th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t",
            field.replace('_', "-"),
            __(ctx, label)
        ));
        if is_profile {
            e(ctx, &format!("\t\t\t\t\t\t\t<input type=\"text\" name=\"{field}\" id=\"{field}\" value=\"{}\" autocomplete=\"{autocomplete}\" class=\"regular-text\" />\n\t\t\t\t\t\t", esc_attr(ctx, &pf(field))));
        } else {
            e(ctx, &format!("\t\t\t\t\t\t\t<input type=\"text\" name=\"{field}\" id=\"{field}\" value=\"{}\" class=\"regular-text\" />\n\t\t\t\t\t\t", esc_attr(ctx, &pf(field))));
        }
        e(ctx, "\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n");
    }
    e(ctx, &format!(
        "\n\t\t\t\t\t<tr class=\"user-nickname-wrap\">\n\t\t\t\t\t\t<th><label for=\"nickname\">{} <span class=\"description\">{}</span></label></th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t",
        __(ctx, "Nickname"),
        __(ctx, "(required)")
    ));
    if is_profile {
        e(ctx, &format!("\t\t\t\t\t\t\t<input type=\"text\" name=\"nickname\" id=\"nickname\" value=\"{}\" autocomplete=\"nickname\" class=\"regular-text\" />\n\t\t\t\t\t\t", esc_attr(ctx, &pf("nickname"))));
    } else {
        e(ctx, &format!("\t\t\t\t\t\t\t<input type=\"text\" name=\"nickname\" id=\"nickname\" value=\"{}\" class=\"regular-text\" />\n\t\t\t\t\t\t", esc_attr(ctx, &pf("nickname"))));
    }
    e(ctx, &format!(
        "\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\n\t\t\t\t\t<tr class=\"user-display-name-wrap\">\n\t\t\t\t\t\t<th>\n\t\t\t\t\t\t\t<label for=\"display_name\">{}</label>\n\t\t\t\t\t\t</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t<select name=\"display_name\" id=\"display_name\">\n\t\t\t\t\t\t\t\t",
        __(ctx, "Display name publicly as")
    ));
    let (nick, login, first, last, display) = (pf("nickname"), pf("user_login"), pf("first_name"), pf("last_name"), pf("display_name"));
    let nonempty = |s: &str| !s.is_empty() && s != "0";
    let mut public: Vec<(String, String)> = vec![("display_nickname".into(), nick.clone()), ("display_username".into(), login.clone())];
    if nonempty(&first) {
        public.push(("display_firstname".into(), first.clone()));
    }
    if nonempty(&last) {
        public.push(("display_lastname".into(), last.clone()));
    }
    if nonempty(&first) && nonempty(&last) {
        public.push(("display_firstlast".into(), format!("{first} {last}")));
        public.push(("display_lastfirst".into(), format!("{last} {first}")));
    }
    if !public.iter().any(|(_, v)| *v == display) {
        public.insert(0, ("display_displayname".into(), display.clone()));
    }
    let mut seen: Vec<String> = Vec::new();
    for (_, v) in &public {
        let v = v.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B')).to_string();
        if seen.contains(&v) {
            continue;
        }
        seen.push(v);
    }
    e(ctx, "\t\t\t\t\t\t\t\t");
    for item in &seen {
        e(ctx, &format!("\t\t\t\t\t\t\t\t\t<option {}>{}</option>\n\t\t\t\t\t\t\t\t", selected(&display, item), esc_html(ctx, item)));
    }
    e(ctx, &format!(
        "\t\t\t\t\t\t\t</select>\n\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\t\t\t\t</table>\n\n\t\t\t\t<h2>{}</h2>\n\n\t\t\t\t<table class=\"form-table\" role=\"presentation\">\n\t\t\t\t\t<tr class=\"user-email-wrap\">\n\t\t\t\t\t\t<th><label for=\"email\">{} <span class=\"description\">{}</span></label></th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t",
        __(ctx, "Contact Info"),
        __(ctx, "Email"),
        __(ctx, "(required)")
    ));
    if profile_user.id == current {
        e(ctx, &format!(
            "\t\t\t\t\t\t\t\t<input type=\"email\" name=\"email\" id=\"email\" aria-describedby=\"email-description\" value=\"{}\" autocomplete=\"email\" class=\"regular-text ltr\" />\n\t\t\t\t\t\t\t\t<p class=\"description\" id=\"email-description\">\n\t\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t",
            esc_attr(ctx, &pf("user_email")),
            __(ctx, "If you change this, an email will be sent at your new address to confirm it. <strong>The new address will not become active until confirmed.</strong>")
        ));
    } else {
        e(ctx, &format!("\t\t\t\t\t\t\t\t<input type=\"email\" name=\"email\" id=\"email\" value=\"{}\" class=\"regular-text ltr\" />\n\t\t\t\t\t\t\t", esc_attr(ctx, &pf("user_email"))));
    }
    e(ctx, "\n\t\t\t\t\t\t\t");
    let new_email = rf_models::users::get_user_meta(ctx, current, "_new_email", true);
    let current_email = rf_models::users::get_userdata(ctx, current)?.map(|u| u.user_email).unwrap_or_default();
    let ne = new_email.get("newemail").map(to_php_string).unwrap_or_default();
    if truthy(&new_email) && ne != current_email && profile_user.id == current {
        let mut msg = sprintf(&__(ctx, "There is a pending change of your email to %s."), &[&format!("<code>{}</code>", esc_html(ctx, &ne))]);
        let url = rf_auth::nonces::wp_nonce_url(ctx, &self_admin_url(ctx, &format!("profile.php?dismiss={current}_new_email")), &format!("dismiss-{current}_new_email"), "_wpnonce");
        msg.push_str(&format!(" <a href=\"{}\">{}</a>", esc_url(ctx, &url), __(ctx, "Cancel")));
        wp_admin_notice(ctx, &msg, &NoticeArgs { additional_classes: vec!["updated".into(), "inline".into()], ..Default::default() });
    }
    e(ctx, &format!(
        "\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\n\t\t\t\t\t<tr class=\"user-url-wrap\">\n\t\t\t\t\t\t<th><label for=\"url\">{}</label></th>\n\t\t\t\t\t\t<td><input type=\"url\" name=\"url\" id=\"url\" value=\"{}\" class=\"regular-text code\" /></td>\n\t\t\t\t\t</tr>\n\n\t\t\t\t\t",
        __(ctx, "Website"),
        esc_attr(ctx, &pf("user_url"))
    ));
    for (name, desc) in rf_models::users::wp_get_user_contact_methods(ctx, Some(&profile_user)) {
        let label = to_php_string(&apply_filters(ctx, &format!("user_{name}_label"), json!(desc), &[]));
        e(ctx, &format!(
            "\t\t\t\t\t<tr class=\"user-{name}-wrap\">\n\t\t\t\t\t\t<th>\n\t\t\t\t\t\t\t<label for=\"{name}\">\n\t\t\t\t\t\t\t{label}\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t</th>\n\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t<input type=\"text\" name=\"{name}\" id=\"{name}\" value=\"{}\" class=\"regular-text\" />\n\t\t\t\t\t\t</td>\n\t\t\t\t\t</tr>\n\t\t\t\t\t",
            esc_attr(ctx, &pf(&name))
        ));
    }
    e(ctx, &format!(
        "\t\t\t\t</table>\n\n\t\t\t\t<h2>{}</h2>\n\n\t\t\t\t<table class=\"form-table\" role=\"presentation\">\n\t\t\t\t\t<tr class=\"user-description-wrap\">\n\t\t\t\t\t\t<th><label for=\"description\">{}</label></th>\n\t\t\t\t\t\t<td><textarea name=\"description\" id=\"description\" rows=\"5\" cols=\"30\">{}</textarea>\n\t\t\t\t\t\t<p class=\"description\">{}</p></td>\n\t\t\t\t\t</tr>\n\n\t\t\t\t\t",
        if is_profile { __(ctx, "About Yourself") } else { __(ctx, "About the user") },
        __(ctx, "Biographical Info"),
        pf("description"),
        __(ctx, "Share a little biographical information to fill out your profile. This may be shown publicly.")
    ));
    if truthy(&opt_value(ctx, "show_avatars")) {
        e(ctx, &format!("\t\t\t\t\t\t<tr class=\"user-profile-picture\">\n\t\t\t\t\t\t\t<th>{}</th>\n\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t", __(ctx, "Profile Picture")));
        e(ctx, &crate::avatar::get_avatar_user(ctx, user_id, 96));
        e(ctx, "\t\t\t\t\t\t\t\t<p class=\"description\">\n\t\t\t\t\t\t\t\t\t");
        let description = if is_profile {
            sprintf(&__(ctx, "<a href=\"%s\">You can change your profile picture on Gravatar</a>."), &[&__(ctx, "https://gravatar.com/")])
        } else {
            String::new()
        };
        e(ctx, &to_php_string(&apply_filters(ctx, "user_profile_picture_description", json!(description), std::slice::from_ref(&user_v))));
        e(ctx, "\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t</tr>\n\t\t\t\t\t");
    }
    e(ctx, "\t\t\t\t\t");
    let show_password_fields = apply_filters_bool(ctx, "show_password_fields", true, std::slice::from_ref(&user_v));
    e(ctx, "\t\t\t\t\t");
    if show_password_fields {
        e(ctx, &format!(
            "\t\t\t\t\t\t</table>\n\n\t\t\t\t\t\t<h2>{}</h2>\n\n\t\t\t\t\t\t<table class=\"form-table\" role=\"presentation\">\n\t\t\t\t\t\t\t<tr id=\"password\" class=\"user-pass1-wrap\">\n\t\t\t\t\t\t\t\t<th><label for=\"pass1\">{}</label></th>\n\t\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t\t<input type=\"hidden\" value=\" \" /><!-- #24364 workaround -->\n\t\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button wp-generate-pw hide-if-no-js\" aria-expanded=\"false\">{}</button>\n\t\t\t\t\t\t\t\t\t<div class=\"wp-pwd hide-if-js\">\n\t\t\t\t\t\t\t\t\t\t<div class=\"password-input-wrapper\">\n\t\t\t\t\t\t\t\t\t\t\t<input type=\"password\" name=\"pass1\" id=\"pass1\" class=\"regular-text ltr\" value=\"\" autocomplete=\"new-password\" spellcheck=\"false\" data-pw=\"{}\" aria-describedby=\"pass-strength-result\" />\n\t\t\t\t\t\t\t\t\t\t\t<div style=\"display:none\" id=\"pass-strength-result\" aria-live=\"polite\"></div>\n\t\t\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button wp-hide-pw user-new-password-toggle hide-if-no-js\" data-toggle=\"0\" aria-label=\"{}\">\n\t\t\t\t\t\t\t\t\t\t\t<span class=\"dashicons dashicons-hidden\" aria-hidden=\"true\"></span>\n\t\t\t\t\t\t\t\t\t\t\t<span class=\"text\">{}</span>\n\t\t\t\t\t\t\t\t\t\t</button>\n\t\t\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button wp-cancel-pw hide-if-no-js\" data-toggle=\"0\" aria-label=\"{}\">\n\t\t\t\t\t\t\t\t\t\t\t<span class=\"dashicons dashicons-no\" aria-hidden=\"true\"></span>\n\t\t\t\t\t\t\t\t\t\t\t<span class=\"text\">{}</span>\n\t\t\t\t\t\t\t\t\t\t</button>\n\t\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t\t</tr>\n\t\t\t\t\t\t\t<tr class=\"user-pass2-wrap hide-if-js\">\n\t\t\t\t\t\t\t\t<th scope=\"row\"><label for=\"pass2\">{}</label></th>\n\t\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t<input type=\"password\" name=\"pass2\" id=\"pass2\" class=\"regular-text\" value=\"\" autocomplete=\"new-password\" spellcheck=\"false\" aria-describedby=\"pass2-desc\" />\n\t\t\t\t\t\t\t\t\t",
            __(ctx, "Account Management"),
            __(ctx, "New Password"),
            __(ctx, "Set New Password"),
            esc_attr(ctx, &rf_auth::password::wp_generate_password(ctx, 24, true, false)),
            esc_attr__(ctx, "Hide password"),
            __(ctx, "Hide"),
            esc_attr__(ctx, "Cancel password change"),
            __(ctx, "Cancel"),
            __(ctx, "Repeat New Password"),
        ));
        if is_profile {
            e(ctx, &format!("\t\t\t\t\t\t\t\t\t\t<p class=\"description\" id=\"pass2-desc\">{}</p>\n\t\t\t\t\t\t\t\t\t", __(ctx, "Type your new password again.")));
        } else {
            e(ctx, &format!("\t\t\t\t\t\t\t\t\t\t<p class=\"description\" id=\"pass2-desc\">{}</p>\n\t\t\t\t\t\t\t\t\t", __(ctx, "Type the new password again.")));
        }
        e(ctx, &format!(
            "\t\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t\t</tr>\n\t\t\t\t\t\t\t<tr class=\"pw-weak\">\n\t\t\t\t\t\t\t\t<th>{}</th>\n\t\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t\t<label>\n\t\t\t\t\t\t\t\t\t\t<input type=\"checkbox\" name=\"pw_weak\" class=\"pw-checkbox\" />\n\t\t\t\t\t\t\t\t\t\t<span id=\"pw-weak-text-label\">{}</span>\n\t\t\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t\t</tr>\n\t\t\t\t\t\t\t",
            __(ctx, "Confirm Password"),
            __(ctx, "Confirm use of weak password")
        ));
    }
    e(ctx, "\n\t\t\t\t\t\t\t\t\t\t\t\t\t\t");
    let reset_allowed = auth_user.as_ref().map(|u| rf_auth::reset::wp_is_password_reset_allowed_for_user(ctx, u) == Ok(true)).unwrap_or(false);
    if !is_profile && reset_allowed {
        e(ctx, &format!(
            "\t\t\t\t\t\t\t\t<tr class=\"user-generate-reset-link-wrap hide-if-no-js\">\n\t\t\t\t\t\t\t\t\t<th>{}</th>\n\t\t\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t\t\t<div class=\"generate-reset-link\">\n\t\t\t\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button button-secondary\" id=\"generate-reset-link\">\n\t\t\t\t\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t\t\t\t\t</button>\n\t\t\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t\t\t\t<p class=\"description\">\n\t\t\t\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t\t\t</tr>\n\t\t\t\t\t\t\t",
            __(ctx, "Password Reset"),
            __(ctx, "Send Reset Link"),
            sprintf(&__(ctx, "Send %s a link to reset their password. This will not change their password, nor will it force a change."), &[&esc_html(ctx, &pf("display_name"))])
        ));
    }
    e(ctx, "\n\t\t\t\t\t\t\t");
    let sessions = sessions_count(ctx, profile_user.id);
    if is_profile && sessions == 1 {
        e(ctx, &format!(
            "\t\t\t\t\t\t\t\t<tr class=\"user-sessions-wrap hide-if-no-js\">\n\t\t\t\t\t\t\t\t\t<th>{}</th>\n\t\t\t\t\t\t\t\t\t<td aria-live=\"assertive\">\n\t\t\t\t\t\t\t\t\t\t<div class=\"destroy-sessions\"><button type=\"button\" disabled class=\"button\">{}</button></div>\n\t\t\t\t\t\t\t\t\t\t<p class=\"description\">\n\t\t\t\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t\t\t</tr>\n\t\t\t\t\t\t\t",
            __(ctx, "Sessions"),
            __(ctx, "Log Out Everywhere Else"),
            __(ctx, "You are only logged in at this location.")
        ));
    } else if is_profile && sessions > 1 {
        e(ctx, &format!(
            "\t\t\t\t\t\t\t\t<tr class=\"user-sessions-wrap hide-if-no-js\">\n\t\t\t\t\t\t\t\t\t<th>{}</th>\n\t\t\t\t\t\t\t\t\t<td aria-live=\"assertive\">\n\t\t\t\t\t\t\t\t\t\t<div class=\"destroy-sessions\"><button type=\"button\" class=\"button\" id=\"destroy-sessions\">{}</button></div>\n\t\t\t\t\t\t\t\t\t\t<p class=\"description\">\n\t\t\t\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t\t\t</tr>\n\t\t\t\t\t\t\t",
            __(ctx, "Sessions"),
            __(ctx, "Log Out Everywhere Else"),
            __(ctx, "Did you lose your phone or leave your account logged in at a public computer? You can log out everywhere else, and stay logged in here.")
        ));
    } else if !is_profile && sessions > 0 {
        e(ctx, &format!(
            "\t\t\t\t\t\t\t\t<tr class=\"user-sessions-wrap hide-if-no-js\">\n\t\t\t\t\t\t\t\t\t<th>{}</th>\n\t\t\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t\t\t<p><button type=\"button\" class=\"button\" id=\"destroy-sessions\">{}</button></p>\n\t\t\t\t\t\t\t\t\t\t<p class=\"description\">\n\t\t\t\t\t\t\t\t\t\t\t{}\t\t\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t\t\t</tr>\n\t\t\t\t\t\t\t",
            __(ctx, "Sessions"),
            __(ctx, "Log Out Everywhere"),
            sprintf(&__(ctx, "Log %s out of all locations."), &[&esc_html(ctx, &pf("display_name"))])
        ));
    }
    e(ctx, "\t\t\t\t\t\t</table>\n\n\t\t\t\t\t");
    let supported = rf_auth::app_passwords::wp_is_application_passwords_supported(ctx);
    let mut app_table = false;
    if app_pw_available || !supported {
        e(ctx, &format!(
            "\t\t\t\t\t\t<div class=\"application-passwords hide-if-no-js\" id=\"application-passwords-section\">\n\t\t\t\t\t\t\t<h2>{}</h2>\n\t\t\t\t\t\t\t<p>{}</p>\n\t\t\t\t\t\t\t",
            __(ctx, "Application Passwords"),
            __(ctx, "Application passwords allow authentication via non-interactive systems, such as XML-RPC or the REST API, without providing your actual password. Application passwords can be easily revoked. They cannot be used for traditional logins to your website.")
        ));
        if app_pw_available {
            e(ctx, "\t\t\t\t\t\t\t\t\n\t\t\t\t\t\t\t\t");
            if !crate::app_passwords::wp_is_site_protected_by_basic_auth(ctx, "front") {
                e(ctx, &format!(
                    "\t\t\t\t\t\t\t\t\t<div class=\"create-application-password form-wrap\">\n\t\t\t\t\t\t\t\t\t\t<div class=\"form-field\">\n\t\t\t\t\t\t\t\t\t\t\t<label for=\"new_application_password_name\">{}</label>\n\t\t\t\t\t\t\t\t\t\t\t<input type=\"text\" size=\"30\" id=\"new_application_password_name\" name=\"new_application_password_name\" class=\"input ltr\" aria-required=\"true\" aria-describedby=\"new_application_password_name_desc\" spellcheck=\"false\" />\n\t\t\t\t\t\t\t\t\t\t\t<p class=\"description\" id=\"new_application_password_name_desc\">{}</p>\n\t\t\t\t\t\t\t\t\t\t</div>\n\n\t\t\t\t\t\t\t\t\t\t",
                    __(ctx, "New Application Password Name"),
                    __(ctx, "Required to create an Application Password, but not to update the user.")
                ));
                do_action(ctx, "wp_create_application_password_form", std::slice::from_ref(&user_v));
                e(ctx, &format!(
                    "\n\t\t\t\t\t\t\t\t\t\t<button type=\"button\" name=\"do_new_application_password\" id=\"do_new_application_password\" class=\"button button-secondary\">{}</button>\n\t\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t\t\t",
                    __(ctx, "Add Application Password")
                ));
            } else {
                wp_admin_notice(
                    ctx,
                    &__(ctx, "Your website appears to use Basic Authentication, which is not currently compatible with Application Passwords."),
                    &NoticeArgs { kind: "error".into(), additional_classes: vec!["inline".into()], ..Default::default() },
                );
            }
            e(ctx, "\n\t\t\t\t\t\t\t\t<div class=\"application-passwords-list-table-wrapper\">\n\t\t\t\t\t\t\t\t\t");
            crate::app_passwords::display_application_passwords_list_table(ctx, user_id)?;
            app_table = true;
            e(ctx, "\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t");
        } else if !supported {
            e(ctx, &format!("\t\t\t\t\t\t\t\t<p>{}</p>\n\t\t\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t\t\t", __(ctx, "The application password feature requires HTTPS, which is not enabled on this site.")));
            e(ctx, &sprintf(
                &__(ctx, "If this is a development website, you can <a href=\"%s\">set the environment type accordingly</a> to enable application passwords."),
                &[&__(ctx, "https://developer.wordpress.org/apis/wp-config-php/#wp-environment-type")],
            ));
            e(ctx, "\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t");
        }
        e(ctx, "\t\t\t\t\t\t</div>\n\t\t\t\t\t");
    }
    e(ctx, "\n\t\t\t\t\t");
    if is_profile {
        do_action(ctx, "show_user_profile", std::slice::from_ref(&user_v));
    } else {
        do_action(ctx, "edit_user_profile", std::slice::from_ref(&user_v));
    }
    e(ctx, "\n\t\t\t\t\t");
    let display_caps = apply_filters(ctx, "additional_capabilities_display", Value::Bool(true), std::slice::from_ref(&user_v));
    e(ctx, "\n\t\t\t\t");
    if profile_user.caps.len() > profile_user.roles.len() && display_caps == Value::Bool(true) {
        e(ctx, &format!(
            "\t\t\t\t\t<h2>{}</h2>\n\n\t\t\t\t\t<table class=\"form-table\" role=\"presentation\">\n\t\t\t\t\t\t<tr class=\"user-capabilities-wrap\">\n\t\t\t\t\t\t\t<th scope=\"row\">{}</th>\n\t\t\t\t\t\t\t<td>\n\t\t\t\t\t\t\t\t",
            __(ctx, "Additional Capabilities"),
            __(ctx, "Capabilities")
        ));
        let roles = rf_models::roles::wp_roles(ctx);
        let mut output = String::new();
        for (cap, value) in &profile_user.caps {
            if roles.borrow().roles.contains_key(cap) {
                continue;
            }
            if !output.is_empty() {
                output.push_str(", ");
            }
            if *value {
                output.push_str(cap);
            } else {
                output.push_str(&sprintf(&__(ctx, "Denied: %s"), &[cap]));
            }
        }
        e(ctx, &output);
        e(ctx, "\t\t\t\t\t\t\t</td>\n\t\t\t\t\t\t</tr>\n\t\t\t\t\t</table>\n\t\t\t\t");
    }
    e(ctx, &format!(
        "\n\t\t\t\t<input type=\"hidden\" name=\"action\" value=\"update\" />\n\t\t\t\t<input type=\"hidden\" name=\"user_id\" id=\"user_id\" value=\"{user_id}\" />\n\n\t\t\t\t"
    ));
    submit_button(ctx, &if is_profile { __(ctx, "Update Profile") } else { __(ctx, "Update User") }, "primary", "submit", true, None);
    e(ctx, "\n\t\t\t</form>\n\t\t</div>\n\t\t");
    e(ctx, "<script>\n\tif (window.location.hash == '#password') {\n\t\tdocument.getElementById('pass1').focus();\n\t}\n</script>\n\n<script>\n\tjQuery( function( $ ) {\n\t\tvar languageSelect = $( '#locale' );\n\t\t$( 'form' ).on( 'submit', function() {\n\t\t\t/*\n\t\t\t * Don't show a spinner for English and installed languages,\n\t\t\t * as there is nothing to download.\n\t\t\t */\n\t\t\tif ( ! languageSelect.find( 'option:selected' ).data( 'installed' ) ) {\n\t\t\t\t$( '#submit', this ).after( '<span class=\"spinner language-install-spinner is-active\" />' );\n\t\t\t}\n\t\t});\n\t} );\n</script>\n\n");
    if app_table {
        e(ctx, &format!(
            "\t<script type=\"text/html\" id=\"tmpl-new-application-password\">\n\t\t<div class=\"notice notice-success is-dismissible new-application-password-notice\" role=\"alert\">\n\t\t\t<p class=\"application-password-display\">\n\t\t\t\t<label for=\"new-application-password-value\">\n\t\t\t\t\t{}\t\t\t\t</label>\n\t\t\t\t<input id=\"new-application-password-value\" type=\"text\" class=\"code\" readonly=\"readonly\" value=\"{{{{ data.password }}}}\" />\n\t\t\t\t<button type=\"button\" class=\"button copy-button\" data-clipboard-text=\"{{{{ data.password }}}}\">{}</button>\n\t\t\t\t<span class=\"success hidden\" aria-hidden=\"true\">{}</span>\n\t\t\t</p>\n\t\t\t<p>{}</p>\n\t\t\t<button type=\"button\" class=\"notice-dismiss\">\n\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t{}\t\t\t\t</span>\n\t\t\t</button>\n\t\t</div>\n\t</script>\n\n\t<script type=\"text/html\" id=\"tmpl-application-password-row\">\n\t\t",
            sprintf(&__(ctx, "Your new password for %s is:"), &["<strong>{{ data.name }}</strong>"]),
            __(ctx, "Copy"),
            __(ctx, "Copied!"),
            __(ctx, "Be sure to save this in a safe location. You will not be able to retrieve it."),
            __(ctx, "Dismiss this notice.")
        ));
        crate::app_passwords::print_js_template_row(ctx);
        e(ctx, "\t</script>\n");
    }
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/user-new.php` (single site: the "Add User" form and the `createuser` POST).
pub fn user_new_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "create_users") {
        return Err(die_status(
            ctx,
            &format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to create users.")),
            403,
        ));
    }
    let mut add_user_errors: Option<WpError> = None;
    match req(ctx, "action").as_deref() {
        Some("adduser") => {
            // Adding an existing user is multisite-only; single site falls through to
            // `get_user_by()` and the "does not exist"/permission paths.
            check_admin_referer(ctx, "add-user", "_wpnonce_add-user")?;
            let email = req(ctx, "email").unwrap_or_default();
            let details = if email.contains('@') {
                rf_models::users::get_user_by(ctx, "email", &email)?
            } else if can(ctx, "manage_network_users") {
                rf_models::users::get_user_by(ctx, "login", &email)?
            } else {
                return Err(redirect_exit(ctx, &rf_core::util::add_query_arg(&[("update", Some("enter_email"))], "user-new.php")));
            };
            let Some(details) = details else {
                return Err(redirect_exit(ctx, &rf_core::util::add_query_arg(&[("update", Some("does_not_exist"))], "user-new.php")));
            };
            if !can_id(ctx, "promote_user", details.id) {
                return Err(die_status(
                    ctx,
                    &format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to add users to this network.")),
                    403,
                ));
            }
            // Single site: every user is a member of the only blog.
            return Err(redirect_exit(ctx, &rf_core::util::add_query_arg(&[("update", Some("addexisting"))], "user-new.php")));
        }
        Some("createuser") => {
            check_admin_referer(ctx, "create-user", "_wpnonce_create-user")?;
            match edit_user(ctx, 0)? {
                Err(e) => add_user_errors = Some(e),
                Ok(id) => {
                    let redirect = if can(ctx, "list_users") {
                        format!("users.php?update=add&id={id}")
                    } else {
                        rf_core::util::add_query_arg(&[("update", Some("add"))], "user-new.php")
                    };
                    return Err(redirect_exit(ctx, &redirect));
                }
            }
        }
        _ => {}
    }
    crate::state::set_title(ctx, &__(ctx, "Add User"));
    crate::state::set_parent_file(ctx, "users.php");
    let help = format!(
        "<p>{}</p><p>{}</p><p>{}</p><p>{}</p>",
        __(ctx, "To add a new user to your site, fill in the form on this screen and click the Add User button at the bottom."),
        __(ctx, "New users are automatically assigned a password, which they can change after logging in. You can view or edit the assigned password by clicking the Show Password button. The username cannot be changed once the user has been added."),
        __(ctx, "By default, new users will receive an email letting them know they&#8217;ve been added as a user for your site. This email will also contain a password reset link. Uncheck the box if you do not want to send the new user a welcome email."),
        __(ctx, "Remember to click the Add User button at the bottom of this screen when you are finished.")
    );
    let roles_help = format!(
        "<p>{}</p><ul><li>{}</li><li>{}</li><li>{}</li><li>{}</li><li>{}</li></ul>",
        __(ctx, "Here is a basic overview of the different user roles and the permissions associated with each one:"),
        __(ctx, "Subscribers can read comments/comment/receive newsletters, etc. but cannot create regular site content."),
        __(ctx, "Contributors can write and manage their posts but not publish posts or upload media files."),
        __(ctx, "Authors can publish and manage their own posts, and are able to upload files."),
        __(ctx, "Editors can publish posts, manage posts as well as manage other people&#8217;s posts, etc."),
        __(ctx, "Administrators have access to all the administration features.")
    );
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &help));
        s.add_help_tab(ctx, HelpTab::new("user-roles", &__(ctx, "User Roles"), &roles_help));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/users-add-new-screen/\">Documentation on Adding New Users</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-ajax-response");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "user-profile");
    admin_header(ctx)?;
    let mut messages: Vec<String> = Vec::new();
    if get(ctx, "update").as_deref() == Some("add") {
        messages.push(__(ctx, "User added."));
    }
    e(ctx, "<div class=\"wrap\">\n<h1 id=\"add-new-user\">\n");
    if can(ctx, "create_users") {
        e(ctx, &__(ctx, "Add User"));
    } else if can(ctx, "promote_users") {
        e(ctx, &__(ctx, "Add Existing User"));
    }
    e(ctx, "</h1>\n\n");
    for msg in &messages {
        wp_admin_notice(ctx, msg, &NoticeArgs { id: "message".into(), additional_classes: vec!["updated".into()], dismissible: true, ..Default::default() });
    }
    e(ctx, "\n");
    if let Some(errs) = &add_user_errors {
        let mut m = String::new();
        for msg in errs.get_error_messages() {
            m.push_str(&format!("<p>{msg}</p>\n"));
        }
        wp_admin_notice(ctx, &m, &NoticeArgs { additional_classes: vec!["error".into()], paragraph_wrap: false, ..Default::default() });
    }
    e(ctx, "<div id=\"ajax-response\"></div>\n\n");
    if can(ctx, "create_users") {
        e(ctx, &format!(
            "<p>{}</p>\n<form method=\"post\" name=\"createuser\" id=\"createuser\" class=\"validate\" novalidate=\"novalidate\"\n\t",
            __(ctx, "Create a brand new user and add them to this site.")
        ));
        do_action(ctx, "user_new_form_tag", &[]);
        e(ctx, ">\n<input name=\"action\" type=\"hidden\" value=\"createuser\" />\n\t");
        e(ctx, &crate::util::wp_nonce_field(ctx, "create-user", "_wpnonce_create-user", true));
        e(ctx, "\t");
        let creating = post_isset(ctx, "createuser");
        let pv = |k: &str| if creating { post(ctx, k).unwrap_or_default() } else { String::new() };
        let new_user_role = pv("role");
        let send_notification = !(creating && !post_isset(ctx, "send_user_notification"));
        e(ctx, &format!(
            "<table class=\"form-table\" role=\"presentation\">\n\t<tr class=\"form-field form-required\">\n\t\t<th scope=\"row\"><label for=\"user_login\">{} <span class=\"description\">{}</span></label></th>\n\t\t<td><input name=\"user_login\" type=\"text\" id=\"user_login\" class=\"ltr\" value=\"{}\" aria-required=\"true\" autocapitalize=\"none\" autocorrect=\"off\" autocomplete=\"off\" maxlength=\"60\" /></td>\n\t</tr>\n\t<tr class=\"form-field form-required\">\n\t\t<th scope=\"row\"><label for=\"email\">{} <span class=\"description\">{}</span></label></th>\n\t\t<td><input name=\"email\" type=\"email\" id=\"email\" value=\"{}\" /></td>\n\t</tr>\n\t",
            __(ctx, "Username"),
            __(ctx, "(required)"),
            esc_attr(ctx, &pv("user_login")),
            __(ctx, "Email"),
            __(ctx, "(required)"),
            esc_attr(ctx, &pv("email"))
        ));
        e(ctx, &format!(
            "\t<tr class=\"form-field\">\n\t\t<th scope=\"row\"><label for=\"first_name\">{} </label></th>\n\t\t<td><input name=\"first_name\" type=\"text\" id=\"first_name\" value=\"{}\" /></td>\n\t</tr>\n\t<tr class=\"form-field\">\n\t\t<th scope=\"row\"><label for=\"last_name\">{} </label></th>\n\t\t<td><input name=\"last_name\" type=\"text\" id=\"last_name\" value=\"{}\" /></td>\n\t</tr>\n\t<tr class=\"form-field\">\n\t\t<th scope=\"row\"><label for=\"url\">{}</label></th>\n\t\t<td><input name=\"url\" type=\"url\" id=\"url\" class=\"code\" value=\"{}\" /></td>\n\t</tr>\n\t\t",
            __(ctx, "First Name"),
            esc_attr(ctx, &pv("first_name")),
            __(ctx, "Last Name"),
            esc_attr(ctx, &pv("last_name")),
            __(ctx, "Website"),
            esc_attr(ctx, &pv("url"))
        ));
        let languages = rf_l10n::get_available_languages(ctx, None);
        if !languages.is_empty() {
            e(ctx, &format!(
                "\t\t<tr class=\"form-field user-language-wrap\">\n\t\t\t<th scope=\"row\">\n\t\t\t\t<label for=\"locale\">\n\t\t\t\t\t\t\t\t\t\t{}<span class=\"dashicons dashicons-translation\" aria-hidden=\"true\"></span>\n\t\t\t\t</label>\n\t\t\t</th>\n\t\t\t<td>\n\t\t\t\t",
                __(ctx, "Language")
            ));
            let args = rf_l10n::DropdownLanguagesArgs {
                name: "locale".into(),
                id: "locale".into(),
                selected: "site-default".into(),
                languages,
                show_available_translations: false,
                show_option_site_default: true,
                ..Default::default()
            };
            e(ctx, &rf_l10n::wp_dropdown_languages(ctx, &args).unwrap_or_default());
            e(ctx, "\t\t\t</td>\n\t\t</tr>\n\t\t");
        }
        e(ctx, &format!(
            "\t<tr class=\"form-field form-required user-pass1-wrap\">\n\t\t<th scope=\"row\">\n\t\t\t<label for=\"pass1\">\n\t\t\t\t{}\t\t\t\t<span class=\"description hide-if-js\">{}</span>\n\t\t\t</label>\n\t\t</th>\n\t\t<td>\n\t\t\t<input type=\"hidden\" value=\" \" /><!-- #24364 workaround -->\n\t\t\t<button type=\"button\" class=\"button wp-generate-pw hide-if-no-js\">{}</button>\n\t\t\t<div class=\"wp-pwd\">\n\t\t\t\t\t\t\t\t<div class=\"password-input-wrapper\">\n\t\t\t\t\t<input type=\"password\" name=\"pass1\" id=\"pass1\" class=\"regular-text ltr\" autocomplete=\"new-password\" spellcheck=\"false\" data-reveal=\"1\" data-pw=\"{}\" aria-describedby=\"pass-strength-result\" />\n\t\t\t\t\t<div style=\"display:none\" id=\"pass-strength-result\" aria-live=\"polite\"></div>\n\t\t\t\t</div>\n\t\t\t\t<button type=\"button\" class=\"button wp-hide-pw user-new-password-toggle hide-if-no-js\" data-toggle=\"0\" aria-label=\"{}\">\n\t\t\t\t\t<span class=\"dashicons dashicons-hidden\" aria-hidden=\"true\"></span>\n\t\t\t\t\t<span class=\"text\">{}</span>\n\t\t\t\t</button>\n\t\t\t</div>\n\t\t</td>\n\t</tr>\n",
            __(ctx, "Password"),
            __(ctx, "(required)"),
            __(ctx, "Generate password"),
            esc_attr(ctx, &rf_auth::password::wp_generate_password(ctx, 24, true, false)),
            esc_attr__(ctx, "Hide password"),
            __(ctx, "Hide")
        ));
        e(ctx, &format!(
            "\t<tr class=\"form-field form-required user-pass2-wrap hide-if-js\">\n\t\t<th scope=\"row\"><label for=\"pass2\">{} <span class=\"description\">{}</span></label></th>\n\t\t<td>\n\t\t<input type=\"password\" name=\"pass2\" id=\"pass2\" autocomplete=\"new-password\" spellcheck=\"false\" aria-describedby=\"pass2-desc\" />\n\t\t<p class=\"description\" id=\"pass2-desc\">{}</p>\n\t\t</td>\n\t</tr>\n\t<tr class=\"pw-weak\">\n\t\t<th>{}</th>\n\t\t<td>\n\t\t\t<label>\n\t\t\t\t<input type=\"checkbox\" name=\"pw_weak\" class=\"pw-checkbox\" />\n\t\t\t\t{}\t\t\t</label>\n\t\t</td>\n\t</tr>\n\t<tr>\n\t\t<th scope=\"row\">{}</th>\n\t\t<td>\n\t\t\t<input type=\"checkbox\" name=\"send_user_notification\" id=\"send_user_notification\" value=\"1\" {} />\n\t\t\t<label for=\"send_user_notification\">{}</label>\n\t\t</td>\n\t</tr>\n\t\t",
            __(ctx, "Repeat Password"),
            __(ctx, "(required)"),
            __(ctx, "Type the password again."),
            __(ctx, "Confirm Password"),
            __(ctx, "Confirm use of weak password"),
            __(ctx, "Send User Notification"),
            checked_bool(send_notification),
            __(ctx, "Send the new user an email about their account")
        ));
        if can(ctx, "promote_users") {
            let role = if new_user_role.is_empty() { opt(ctx, "default_role") } else { new_user_role };
            e(ctx, &format!(
                "\t<tr class=\"form-field\">\n\t\t<th scope=\"row\"><label for=\"role\">{}</label></th>\n\t\t<td><select name=\"role\" id=\"role\">\n\t\t\t{}\t\t\t</select>\n\t\t</td>\n\t</tr>\n\t",
                __(ctx, "Role"),
                wp_dropdown_roles(ctx, &role)
            ));
        }
        e(ctx, "\t</table>\n\n\t");
        do_action(ctx, "user_new_form", &[json!("add-new-user")]);
        e(ctx, "\n\t");
        e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Add User"), "primary", "createuser", true, &[("id", "createusersub")]));
        e(ctx, "\n</form>\n");
    }
    e(ctx, "</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
