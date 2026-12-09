//! `wp-admin/install.php` — the famous five-minute installation.
//!
//! Steps (`?step=`): `0` language chooser (only with a `translations_api` filter: RustFolio
//! is offline) falling through to `1`, the setup form; `2` validates the form and runs
//! [`rf_schema::install()`] (`wp_install()`), then prints the success page.
//!
//! Deviations from PHP (RustFolio runs no PHP):
//! * The requirements check only tests the MySQL server version: the PHP version and PHP
//!   extension checks always pass and the `db.php` drop-in exception does not exist.
//! * `stripslashes( $_POST['admin_password'] )` is not applied (RustFolio's request data is
//!   never slashed, so the raw value is what PHP sees after stripslashes).
//! * The pretty-permalink loopback probe of `wp_install()` is an HTTP request made with
//!   `ureq` (5 s timeout) when [`InstallSettings::permalink_probe`](crate::InstallSettings)
//!   is enabled. Outside parity mode (`RUSTFOLIO_BRANDING` on) the probe is skipped and
//!   pretty permalinks are enabled, since RustFolio serves them without any web server
//!   configuration.

use crate::common::{
    __, _x, begin_installing_request, checked, ensure_asset_base_url, esc_attr, esc_html, esc_url,
    get_submit_button, html_response, language_attributes, php_intval, php_trim, post, post_isset,
    sprintf, wp_admin_css, wp_print_scripts,
};
use crate::translations::{
    wp_can_install_language_pack, wp_download_language_pack, wp_get_available_translations,
    wp_install_language_form,
};
use rf_core::hooks::{do_action, has_filter as has_action};
use rf_core::{Ctx, Response, RfResult};

/// The script path this module handles.
pub const SCRIPT: &str = "wp-admin/install.php";

/// The minimum MySQL version (`$required_mysql_version`).
pub const REQUIRED_MYSQL_VERSION: &str = rf_schema::upgrade::REQUIRED_MYSQL_VERSION;

/// `display_header( $body_classes )`.
fn display_header(ctx: &Ctx, body_classes: &str) {
    ctx.header("Content-Type", "text/html; charset=utf-8");
    let mut classes = body_classes.to_string();
    if crate::common::is_rtl(ctx) {
        classes.push_str("rtl");
    }
    if !classes.is_empty() {
        classes = format!(" {classes}");
    }
    ctx.echo(&format!(
        "<!DOCTYPE html>\n<html {}>\n<head>\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\t<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" />\n\t<meta name=\"robots\" content=\"noindex,nofollow\" />\n\t<title>{}</title>\n\t",
        language_attributes(ctx),
        __(ctx, "WordPress &rsaquo; Installation"),
    ));
    wp_admin_css(ctx, "install");
    ctx.echo(&format!(
        "</head>\n<body class=\"wp-core-ui admin-color-modern{classes}\">\n<p id=\"logo\">{}</p>\n\n\t",
        __(ctx, "WordPress")
    ));
}

/// `$wpdb->users` (honours `CUSTOM_USER_TABLE`, which rf-core's `Db::users()` does not).
fn users_table(ctx: &Ctx) -> String {
    match ctx.cfg().constant("CUSTOM_USER_TABLE") {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => ctx.db().users(),
    }
}

fn users_table_exists(ctx: &Ctx) -> bool {
    let users = users_table(ctx);
    let like = rf_core::db::esc_like(&users);
    ctx.db()
        .get_var("SHOW TABLES LIKE ?", (like,))
        .ok()
        .flatten()
        .is_some()
}

/// `display_setup_form( $error )`.
fn display_setup_form(ctx: &Ctx, error: Option<&str>) {
    let user_table = users_table_exists(ctx);
    let mut blog_public = 1i64;
    if post_isset(ctx, "weblog_title") && post_isset(ctx, "blog_public") {
        blog_public = php_intval(&post(ctx, "blog_public"));
    }
    let weblog_title = php_trim(&post(ctx, "weblog_title")).to_string();
    let user_name = php_trim(&post(ctx, "user_name")).to_string();
    let admin_email = php_trim(&post(ctx, "admin_email")).to_string();

    let mut o = String::new();
    if let Some(error) = error {
        o.push_str(&format!(
            "<h1>{}</h1>\n<p class=\"message\">{error}</p>\n",
            _x(ctx, "Welcome", "Howdy")
        ));
    }
    o.push_str("<form id=\"setup\" method=\"post\" action=\"install.php?step=2\" novalidate=\"novalidate\">\n\t<table class=\"form-table\" role=\"presentation\">\n\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"weblog_title\">");
    o.push_str(&__(ctx, "Site Title"));
    o.push_str("</label></th>\n\t\t\t<td><input name=\"weblog_title\" type=\"text\" id=\"weblog_title\" size=\"25\" value=\"");
    o.push_str(&esc_attr(ctx, &weblog_title));
    o.push_str(
        "\" /></td>\n\t\t</tr>\n\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"user_login\">",
    );
    o.push_str(&__(ctx, "Username"));
    o.push_str("</label></th>\n\t\t\t<td>\n\t\t\t");
    if user_table {
        o.push_str(&__(ctx, "User(s) already exists."));
        o.push_str("<input name=\"user_name\" type=\"hidden\" value=\"admin\" />");
    } else {
        o.push_str("\t\t\t\t<input name=\"user_name\" type=\"text\" id=\"user_login\" size=\"25\" aria-describedby=\"user-name-desc\" value=\"");
        o.push_str(&esc_attr(
            ctx,
            &rf_formatting::sanitize_user(ctx, &user_name, true),
        ));
        o.push_str("\" />\n\t\t\t\t<p id=\"user-name-desc\">");
        o.push_str(&__(ctx, "Usernames can have only alphanumeric characters, spaces, underscores, hyphens, periods, and the @ symbol."));
        o.push_str("</p>\n\t\t\t\t");
    }
    o.push_str("\t\t\t</td>\n\t\t</tr>\n\t\t");
    if !user_table {
        let initial_password = if post_isset(ctx, "admin_password") {
            // stripslashes( $_POST['admin_password'] ): RustFolio's request data is unslashed.
            post(ctx, "admin_password")
        } else {
            rf_auth::password::wp_generate_password(ctx, 18, true, false)
        };
        o.push_str("\t\t<tr class=\"form-field form-required user-pass1-wrap\">\n\t\t\t<th scope=\"row\">\n\t\t\t\t<label for=\"pass1\">\n\t\t\t\t\t");
        o.push_str(&__(ctx, "Password"));
        o.push_str("\t\t\t\t</label>\n\t\t\t</th>\n\t\t\t<td>\n\t\t\t\t<div class=\"wp-pwd\">\n\t\t\t\t\t\t\t\t\t\t<div class=\"password-input-wrapper\">\n\t\t\t\t\t\t<input type=\"password\" name=\"admin_password\" id=\"pass1\" class=\"regular-text\" autocomplete=\"new-password\" spellcheck=\"false\" data-reveal=\"1\" data-pw=\"");
        o.push_str(&esc_attr(ctx, &initial_password));
        o.push_str("\" aria-describedby=\"pass-strength-result admin-password-desc\" />\n\t\t\t\t\t\t<div id=\"pass-strength-result\" aria-live=\"polite\"></div>\n\t\t\t\t\t</div>\n\t\t\t\t\t<button type=\"button\" class=\"button wp-hide-pw user-new-password-toggle hide-if-no-js\" data-start-masked=\"");
        o.push_str(if post_isset(ctx, "admin_password") {
            "1"
        } else {
            "0"
        });
        o.push_str("\" data-toggle=\"0\" aria-label=\"");
        o.push_str(&esc_attr(ctx, &__(ctx, "Hide password")));
        o.push_str("\">\n\t\t\t\t\t\t<span class=\"dashicons dashicons-hidden\"></span>\n\t\t\t\t\t\t<span class=\"text\">");
        o.push_str(&__(ctx, "Hide"));
        o.push_str("</span>\n\t\t\t\t\t</button>\n\t\t\t\t</div>\n\t\t\t\t<p id=\"admin-password-desc\"><span class=\"description important hide-if-no-js\">\n\t\t\t\t<strong>");
        o.push_str(&__(ctx, "Important:"));
        o.push_str("</strong>\n\t\t\t\t\t\t\t\t");
        o.push_str(&__(
            ctx,
            "You will need this password to log&nbsp;in. Please store it in a secure location.",
        ));
        o.push_str("</span></p>\n\t\t\t</td>\n\t\t</tr>\n\t\t<tr class=\"form-field form-required user-pass2-wrap hide-if-js\">\n\t\t\t<th scope=\"row\">\n\t\t\t\t<label for=\"pass2\">");
        o.push_str(&__(ctx, "Repeat Password"));
        o.push_str("\t\t\t\t\t<span class=\"description\">");
        o.push_str(&__(ctx, "(required)"));
        o.push_str("</span>\n\t\t\t\t</label>\n\t\t\t</th>\n\t\t\t<td>\n\t\t\t\t<input type=\"password\" name=\"admin_password2\" id=\"pass2\" autocomplete=\"new-password\" spellcheck=\"false\" />\n\t\t\t</td>\n\t\t</tr>\n\t\t<tr class=\"pw-weak\">\n\t\t\t<th scope=\"row\">");
        o.push_str(&__(ctx, "Confirm Password"));
        o.push_str("</th>\n\t\t\t<td>\n\t\t\t\t<label>\n\t\t\t\t\t<input type=\"checkbox\" name=\"pw_weak\" class=\"pw-checkbox\" />\n\t\t\t\t\t");
        o.push_str(&__(ctx, "Confirm use of weak password"));
        o.push_str("\t\t\t\t</label>\n\t\t\t</td>\n\t\t</tr>\n\t\t");
    }
    o.push_str("\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"admin_email\">");
    o.push_str(&__(ctx, "Your Email"));
    o.push_str("</label></th>\n\t\t\t<td><input name=\"admin_email\" type=\"email\" id=\"admin_email\" size=\"25\" aria-describedby=\"admin-email-desc\" value=\"");
    o.push_str(&esc_attr(ctx, &admin_email));
    o.push_str("\" />\n\t\t\t<p id=\"admin-email-desc\">");
    o.push_str(&__(
        ctx,
        "Double-check your email address before continuing.",
    ));
    o.push_str("</p></td>\n\t\t</tr>\n\t\t");
    let selector = has_action(ctx, "blog_privacy_selector");
    let title = if selector {
        __(ctx, "Site visibility")
    } else {
        __(ctx, "Search engine visibility")
    };
    o.push_str("\t\t<tr>\n\t\t\t<th scope=\"row\">");
    o.push_str(&title);
    o.push_str("</th>\n\t\t\t<td>\n\t\t\t\t<fieldset>\n\t\t\t\t\t<legend class=\"screen-reader-text\"><span>");
    o.push_str(&title);
    o.push_str("</span></legend>\n\t\t\t\t\t");
    if selector {
        o.push_str("\t\t\t\t\t\t<input id=\"blog-public\" type=\"radio\" name=\"blog_public\" value=\"1\" ");
        o.push_str(checked(1, blog_public));
        o.push_str(" />\n\t\t\t\t\t\t<label for=\"blog-public\">");
        o.push_str(&__(ctx, "Allow search engines to index this site"));
        o.push_str("</label><br />\n\t\t\t\t\t\t<input id=\"blog-norobots\" type=\"radio\" name=\"blog_public\"  aria-describedby=\"public-desc\" value=\"0\" ");
        o.push_str(checked(0, blog_public));
        o.push_str(" />\n\t\t\t\t\t\t<label for=\"blog-norobots\">");
        o.push_str(&__(
            ctx,
            "Discourage search engines from indexing this site",
        ));
        o.push_str("</label>\n\t\t\t\t\t\t<p id=\"public-desc\" class=\"description\">");
        o.push_str(&__(ctx, "Note: Discouraging search engines does not block access to your site &mdash; it is up to search engines to honor your request."));
        o.push_str("</p>\n\t\t\t\t\t\t");
        ctx.echo(&o);
        o.clear();
        do_action(ctx, "blog_privacy_selector", &[]);
    } else {
        o.push_str("\t\t\t\t\t\t<label for=\"blog_public\"><input name=\"blog_public\" type=\"checkbox\" id=\"blog_public\" aria-describedby=\"privacy-desc\" value=\"0\" ");
        o.push_str(checked(0, blog_public));
        o.push_str(" />\n\t\t\t\t\t\t");
        o.push_str(&__(
            ctx,
            "Discourage search engines from indexing this site",
        ));
        o.push_str("</label>\n\t\t\t\t\t\t<p id=\"privacy-desc\" class=\"description\">");
        o.push_str(&__(
            ctx,
            "It is up to search engines to honor this request.",
        ));
        o.push_str("</p>\n\t\t\t\t\t");
    }
    o.push_str("\t\t\t\t</fieldset>\n\t\t\t</td>\n\t\t</tr>\n\t</table>\n\t<p class=\"step\">");
    o.push_str(&get_submit_button(
        ctx,
        &__(ctx, "Install WordPress"),
        "large",
        "Submit",
        false,
        &[("id", "submit")],
    ));
    o.push_str("</p>\n\t<input type=\"hidden\" name=\"language\" value=\"");
    if let Some(l) = ctx.req.param("language") {
        o.push_str(&esc_attr(ctx, l));
    }
    o.push_str("\" />\n</form>\n\t");
    ctx.echo(&o);
}

/// MySQL compatibility (`$mysql_compat`) and the server version.
pub fn mysql_compat(ctx: &Ctx) -> (bool, String) {
    let v = rf_schema::util::db_version(&rf_schema::util::db_server_info(ctx));
    (
        rf_schema::util::version_compare(&v, REQUIRED_MYSQL_VERSION) >= 0,
        v,
    )
}

/// `$version_url` of the requirement messages.
pub fn version_url(ctx: &Ctx) -> String {
    sprintf(
        &esc_url(
            ctx,
            &__(
                ctx,
                "https://wordpress.org/documentation/wordpress-version/version-%s/",
            ),
        ),
        &[&rf_formatting::sanitize_title(
            ctx,
            rf_core::WP_VERSION,
            "",
            "save",
        )],
    )
}

/// The `install.php` "already installed" body (after `display_header()`).
fn already_installed(ctx: &Ctx) {
    ctx.echo(&format!(
        "<h1>{}</h1><p>{}</p><p class=\"step\"><a href=\"{}\">{}</a></p></body></html>",
        __(ctx, "Already Installed"),
        __(ctx, "You appear to have already installed WordPress. To reinstall please clear your old database tables first."),
        esc_url(ctx, &rf_core::links::wp_login_url(ctx, "", false)),
        __(ctx, "Log In"),
    ));
}

/// `wp-admin/install.php` request handler.
pub fn handle(ctx: &Ctx) -> RfResult<Response> {
    begin_installing_request(ctx, "install.php", false);
    crate::common::ensure_schema_translator(ctx);
    crate::common::ensure_l10n_php_languages(ctx);
    ensure_asset_base_url(ctx, SCRIPT);
    rf_auth::redirect::nocache_headers(ctx);

    let step = match ctx.req.query("step") {
        Some(s) => php_intval(s),
        None if ctx.req.get.get("step").is_some() => 1,
        None => 0,
    };

    if crate::common::is_blog_installed_early(ctx)? {
        display_header(ctx, "");
        already_installed(ctx);
        return Ok(html_response(ctx, "text/html; charset=utf-8"));
    }

    // Requirements: RustFolio has no PHP version / extension requirements.
    let (mysql_ok, mysql_version) = mysql_compat(ctx);
    if !mysql_ok {
        let compat = sprintf(
            &__(
                ctx,
                "You cannot install because <a href=\"%1$s\">WordPress %2$s</a> requires MySQL version %3$s or higher. You are running version %4$s.",
            ),
            &[
                &version_url(ctx),
                rf_core::WP_VERSION,
                REQUIRED_MYSQL_VERSION,
                &mysql_version,
            ],
        );
        display_header(ctx, "");
        ctx.echo(&format!(
            "<h1>{}</h1><p>{compat}</p></body></html>",
            __(ctx, "Requirements Not Met")
        ));
        return Ok(html_response(ctx, "text/html; charset=utf-8"));
    }

    if ctx.db().prefix.is_empty() {
        display_header(ctx, "");
        ctx.echo(&format!(
            "<h1>{}</h1><p>{}</p></body></html>",
            __(ctx, "Configuration Error"),
            sprintf(
                &__(
                    ctx,
                    "Your %s file has an empty database table prefix, which is not supported."
                ),
                &["<code>wp-config.php</code>"]
            ),
        ));
        return Ok(html_response(ctx, "text/html; charset=utf-8"));
    }

    if ctx.cfg().constant("DO_NOT_UPGRADE_GLOBAL_TABLES").is_some() {
        display_header(ctx, "");
        ctx.echo(&format!(
            "<h1>{}</h1><p>{}</p></body></html>",
            __(ctx, "Configuration Error"),
            sprintf(
                &__(
                    ctx,
                    "The constant %s cannot be defined when installing WordPress."
                ),
                &["<code>DO_NOT_UPGRADE_GLOBAL_TABLES</code>"]
            ),
        ));
        return Ok(html_response(ctx, "text/html; charset=utf-8"));
    }

    let language = match ctx.req.param("language") {
        Some(l) if !l.is_empty() && l != "0" => rf_l10n::sanitize_locale_name(ctx, l),
        _ => String::new(),
    };

    let mut scripts_to_print: Vec<&str> = vec!["jquery"];
    let mut step = step;
    if step == 0 {
        if wp_can_install_language_pack(ctx) && language.is_empty() {
            let languages = wp_get_available_translations(ctx);
            if !languages.is_empty() {
                scripts_to_print.push("language-chooser");
                display_header(ctx, "language-chooser");
                ctx.echo("<form id=\"setup\" method=\"post\" action=\"?step=1\">");
                ctx.echo(&wp_install_language_form(ctx, &languages, None));
                ctx.echo("</form>");
                return Ok(finish(ctx, &scripts_to_print));
            }
        }
        // Deliberately fall through if we can't reach the translations API.
        step = 1;
    }
    match step {
        1 => {
            if !language.is_empty()
                && let Some(l) = wp_download_language_pack(ctx, &language)
            {
                load_default_textdomain(ctx, &l);
            }
            scripts_to_print.push("user-profile");
            display_header(ctx, "");
            ctx.echo(&format!(
                "<h1>{}</h1>\n<p>{}</p>\n\n<h2>{}</h2>\n<p>{}</p>\n\n\t\t",
                _x(ctx, "Welcome", "Howdy"),
                __(ctx, "Welcome to the famous five-minute WordPress installation process! Just fill in the information below and you&#8217;ll be on your way to using the most extendable and powerful personal publishing platform in the world."),
                __(ctx, "Information needed"),
                __(ctx, "Please provide the following information. Do not worry, you can always change these settings later."),
            ));
            display_setup_form(ctx, None);
        }
        2 => {
            step_2(ctx, &language, &mut scripts_to_print)?;
        }
        _ => {}
    }
    Ok(finish(ctx, &scripts_to_print))
}

/// `load_default_textdomain( $locale ); $GLOBALS['wp_locale'] = new WP_Locale();`
fn load_default_textdomain(ctx: &Ctx, locale: &str) -> bool {
    let r = rf_l10n::load_default_textdomain(ctx, Some(locale));
    if r {
        rf_l10n::locale::reset_wp_locale(ctx);
    }
    r
}

fn finish(ctx: &Ctx, scripts: &[&str]) -> Response {
    if !rf_models::posts::wp_is_mobile(ctx) {
        ctx.echo("<script>var t = document.getElementById('weblog_title'); if (t){ t.focus(); }</script>\n\t");
    }
    wp_print_scripts(ctx, scripts);
    ctx.echo("<script>\njQuery( function( $ ) {\n\t$( '.hide-if-no-js' ).removeClass( 'hide-if-no-js' );\n} );\n</script>\n</body>\n</html>\n");
    html_response(ctx, "text/html; charset=utf-8")
}

fn step_2(ctx: &Ctx, language: &str, scripts_to_print: &mut Vec<&str>) -> RfResult<()> {
    let loaded_language = if !language.is_empty() && load_default_textdomain(ctx, language) {
        language.to_string()
    } else {
        "en_US".to_string()
    };
    scripts_to_print.push("user-profile");
    display_header(ctx, "");

    let weblog_title = php_trim(&post(ctx, "weblog_title")).to_string();
    let user_name = php_trim(&post(ctx, "user_name")).to_string();
    let admin_password = post(ctx, "admin_password");
    let admin_password_check = post(ctx, "admin_password2");
    let admin_email = php_trim(&post(ctx, "admin_email")).to_string();
    let public = if post_isset(ctx, "blog_public") {
        php_intval(&post(ctx, "blog_public"))
    } else {
        1
    };

    let error = if user_name.is_empty() || user_name == "0" {
        Some(__(ctx, "Please provide a valid username."))
    } else if rf_formatting::sanitize_user(ctx, &user_name, true) != user_name {
        Some(__(ctx, "The username you provided has invalid characters."))
    } else if admin_password != admin_password_check {
        Some(__(ctx, "Your passwords do not match. Please try again."))
    } else if admin_email.is_empty() || admin_email == "0" {
        Some(__(ctx, "You must provide an email address."))
    } else if rf_formatting::sanitize::is_email(ctx, &admin_email).is_none() {
        Some(__(
            ctx,
            "Sorry, that is not a valid email address. Email addresses look like <code>username@example.com</code>.",
        ))
    } else {
        None
    };
    if let Some(e) = error {
        display_setup_form(ctx, Some(&e));
        return Ok(());
    }

    let hash = |p: &str| rf_auth::wp_hash_password(ctx, p);
    let mail = |ctx: &Ctx, m: &rf_schema::InstalledEmail| {
        let headers: Vec<String> = m
            .headers
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect();
        rf_auth::reset::wp_mail(
            ctx,
            &rf_auth::reset::MailMessage {
                to: m.to.clone(),
                subject: m.subject.clone(),
                message: m.message.clone(),
                headers,
                attachments: Vec::new(),
            },
        )
    };
    // RustFolio routes every request itself (no .htaccess / rewrite module to detect), so
    // outside parity mode pretty permalinks are known to work and the loopback request is
    // skipped. It often cannot succeed anyway: in a container or behind a reverse proxy the
    // public address is not reachable from the server. Parity mode probes like WordPress.
    let parity = ctx.cfg().parity();
    let probe = move |c: &Ctx, url: &str| {
        if parity { pingback_probe(url) } else { Some(rf_core::links::site_url(c, "xmlrpc.php")) }
    };
    let use_probe = ctx
        .reg::<crate::InstallSettings>()
        .is_none_or(|s| s.permalink_probe != Some(false));
    let result = rf_schema::install(
        ctx,
        rf_schema::InstallArgs {
            blog_title: weblog_title,
            user_name: user_name.clone(),
            user_email: admin_email,
            is_public: public != 0,
            user_password: admin_password,
            language: loaded_language,
            site_url: crate::common::wp_guess_url(ctx, SCRIPT),
            hash_password: &hash,
            mail: Some(&mail),
            pingback_probe: if use_probe { Some(&probe) } else { None },
        },
    )?;
    // wp_install() stores the posted integer verbatim (`update_option( 'blog_public',
    // $is_public )`, sanitized with `(int)`); rf-schema only knows public / not public.
    if public != 0 && public != 1 {
        rf_core::options::update_option(ctx, "blog_public", rf_core::json!(public), None)?;
    }

    let mut o = String::new();
    o.push_str("\n<h1>");
    o.push_str(&__(ctx, "Success!"));
    o.push_str("</h1>\n\n<p>");
    o.push_str(&__(
        ctx,
        "WordPress has been installed. Thank you, and enjoy!",
    ));
    o.push_str("</p>\n\n<table class=\"form-table install-success\">\n\t<tr>\n\t\t<th>");
    o.push_str(&__(ctx, "Username"));
    o.push_str("</th>\n\t\t<td>");
    o.push_str(&esc_html(
        ctx,
        &rf_formatting::sanitize_user(ctx, &user_name, true),
    ));
    o.push_str("</td>\n\t</tr>\n\t<tr>\n\t\t<th>");
    o.push_str(&__(ctx, "Password"));
    o.push_str("</th>\n\t\t<td>\n\t\t\t");
    let check = post(ctx, "admin_password2");
    if !(result.password.is_empty() || result.password == "0") && (check.is_empty() || check == "0")
    {
        o.push_str("\t\t\t\t<code>");
        o.push_str(&esc_html(ctx, &result.password));
        o.push_str("</code><br />\n\t\t\t");
    }
    o.push_str("\t\t\t<p>");
    o.push_str(&result.password_message);
    o.push_str("</p>\n\t\t</td>\n\t</tr>\n</table>\n\n<p class=\"step\"><a href=\"");
    o.push_str(&esc_url(ctx, &rf_core::links::wp_login_url(ctx, "", false)));
    o.push_str("\">");
    o.push_str(&__(ctx, "Log In"));
    o.push_str("</a></p>\n\n\t\t\t");
    ctx.echo(&o);
    Ok(())
}

/// `wp_remote_get( $url, array( 'timeout' => 5 ) )` → the `X-Pingback` header.
fn pingback_probe(url: &str) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .http_status_as_error(false)
        .max_redirects(5)
        .build()
        .into();
    let resp = agent.get(url).call().ok()?;
    resp.headers()
        .get("x-pingback")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}
