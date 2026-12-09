//! `wp-admin/setup-config.php` — creates `wp-config.php` from `wp-config-sample.php`.
//!
//! Steps (`?step=`): `-1` language chooser (only when a `translations_api` filter supplies
//! translations: RustFolio is offline), `0` introduction, `1` database form, `2` connection
//! test + config generation. Step 2 either writes `wp-config.php` (and raises the
//! [`ReloadSignal`](crate::config::ReloadSignal)) or shows the copy-and-paste textarea when
//! the directory is not writable.
//!
//! Deviations from PHP (all forced by RustFolio's architecture):
//! * The database connection is tested the way RustFolio connects (rf-core's
//!   `parse_db_host()` + the `mysql` crate: TCP unless `host:/socket` is given) instead of
//!   mysqli (which uses the default Unix socket for `localhost`).
//! * Without any `wp-config-sample.php` next to the web root, the embedded WordPress 7.1.5
//!   sample is used instead of dying with "Sorry, I need a wp-config-sample.php file".
//! * When the database is configured through the environment (`RUSTFOLIO_DB_*` /
//!   `WORDPRESS_DB_*`) and no wp-config.php exists, the screen refuses (409) instead of
//!   writing one.
//! * The secret keys always come from the CSPRNG (PHP falls back to the WordPress.org API /
//!   `wp_generate_password()` only when `random_int()` throws).

use crate::common::{
    __, _x, begin_installing_request, ensure_asset_base_url, esc_attr, html_response,
    htmlentities_compat, htmlspecialchars_quotes, is_dir_writable, is_file_writable,
    language_attributes, php_trim, sprintf, wp_admin_css, wp_print_scripts,
};
use crate::config::{
    ExistingConfig, config_write_path, existing_config, read_config_sample, request_reload,
};
use crate::translations::{
    wp_can_install_language_pack, wp_download_language_pack, wp_get_available_translations,
    wp_install_language_form,
};
use rf_auth::die::{DieArgs, wp_die};
use rf_core::{Ctx, Response, RfResult};

/// File mode of the wp-config.php written by setup-config.php (WordPress: 0666).
pub const WP_CONFIG_MODE: u32 = 0o640;

/// The script path this module handles.
pub const SCRIPT: &str = "wp-admin/setup-config.php";

/// `wp-admin/setup-config.php` request handler.
pub fn handle(ctx: &Ctx) -> RfResult<Response> {
    begin_installing_request(ctx, "setup-config.php", true);
    if ctx.app.has_db() {
        // PHP loads wp-settings.php without wp-config.php here: no database, no WPLANG —
        // everything is in English until a language is chosen.
        force_en_us(ctx);
    }
    ensure_asset_base_url(ctx, SCRIPT);
    rf_auth::redirect::nocache_headers(ctx);

    let (sample_path, mut config_file) = read_config_sample(ctx);

    match existing_config(ctx) {
        // The database is configured through the environment (RUSTFOLIO_DB_* /
        // WORDPRESS_DB_*, e.g. Docker): RustFolio is already configured, and a wp-config.php
        // written now could point the site at another database. RustFolio-only (PHP always
        // has a wp-config.php at this point).
        ExistingConfig::None if rf_core::Config::env_db_configured() => {
            let msg = format!(
                "<p>{}</p>",
                sprintf(
                    &__(
                        ctx,
                        "The database is configured through environment variables (%1$s). You may try <a href=\"%2$s\">installing now</a>."
                    ),
                    &["<code>RUSTFOLIO_DB_*</code> / <code>WORDPRESS_DB_*</code>", "install.php"],
                )
            );
            return Err(wp_die(ctx, msg, "", DieArgs::status(409)));
        }
        ExistingConfig::None => {}
        ExistingConfig::InRoot(_) => {
            // A server still in no-config mode must pick the file up.
            request_reload(ctx);
            let msg = format!(
                "<p>{}</p>",
                sprintf(
                    &__(
                        ctx,
                        "The file %1$s already exists. If you need to reset any of the configuration items in this file, please delete it first. You may try <a href=\"%2$s\">installing now</a>."
                    ),
                    &["<code>wp-config.php</code>", "install.php"],
                )
            );
            return Err(wp_die(ctx, msg, "", DieArgs::status(409)));
        }
        ExistingConfig::OneLevelUp(_) => {
            request_reload(ctx);
            let msg = format!(
                "<p>{}</p>",
                sprintf(
                    &__(
                        ctx,
                        "The file %1$s already exists one level above your WordPress installation. If you need to reset any of the configuration items in this file, please delete it first. You may try <a href=\"%2$s\">installing now</a>."
                    ),
                    &["<code>wp-config.php</code>", "install.php"],
                )
            );
            return Err(wp_die(ctx, msg, "", DieArgs::status(409)));
        }
    }

    let step = match ctx.req.query("step") {
        Some(s) => crate::common::php_intval(s),
        None if ctx.req.get.get("step").is_some() => 1, // (int) array( … ) === 1
        None => -1,
    };

    // $language: $_REQUEST['language'] stripped to [a-zA-Z0-9_] ($wp_local_package: none).
    let language: String = ctx
        .req
        .param("language")
        .filter(|l| !l.is_empty() && *l != "0")
        .map(|l| {
            l.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        })
        .unwrap_or_default();

    match step {
        -1 => {
            if wp_can_install_language_pack(ctx) && language.is_empty() {
                let languages = wp_get_available_translations(ctx);
                if !languages.is_empty() {
                    display_header(ctx, &["language-chooser"]);
                    ctx.echo("<h1 class=\"screen-reader-text\">Welcome to WordPress</h1>");
                    ctx.echo("<form id=\"setup\" method=\"post\" action=\"?step=0\">");
                    ctx.echo(&wp_install_language_form(ctx, &languages, None));
                    ctx.echo("</form>");
                    return Ok(finish(ctx));
                }
            }
            step_0(ctx, &language);
        }
        0 => step_0(ctx, &language),
        1 => step_1(ctx, &language),
        2 => step_2(ctx, &language, sample_path.as_deref(), &mut config_file)?,
        _ => {}
    }
    Ok(finish(ctx))
}

/// Everything after the steps switch: `wp_print_scripts( 'language-chooser' )`, `</body></html>`.
fn finish(ctx: &Ctx) -> Response {
    wp_print_scripts(ctx, &["language-chooser"]);
    ctx.echo("</body>\n</html>\n");
    html_response(ctx, "text/html; charset=utf-8")
}

/// Make the request behave like PHP's setup-config.php, which runs without a database:
/// locale `en_US` and no `WPLANG`.
fn force_en_us(ctx: &Ctx) {
    rf_core::hooks::add_filter(
        ctx,
        "pre_determine_locale",
        "rf_install::setup_config_locale",
        10,
        |_, _, _| rf_core::json!("en_US"),
    );
    rf_core::hooks::add_filter(
        ctx,
        "locale",
        "rf_install::setup_config_locale",
        i32::MAX,
        |_, _, _| rf_core::json!("en_US"),
    );
    load_default_textdomain(ctx, "en_US");
}

/// `load_default_textdomain( $locale ); $GLOBALS['wp_locale'] = new WP_Locale();`
fn load_default_textdomain(ctx: &Ctx, locale: &str) -> bool {
    let r = rf_l10n::load_default_textdomain(ctx, Some(locale));
    rf_l10n::locale::reset_wp_locale(ctx);
    r
}

/// `setup_config_display_header( $body_classes )`.
fn display_header(ctx: &Ctx, body_classes: &[&str]) {
    let mut classes: Vec<String> = body_classes.iter().map(|s| s.to_string()).collect();
    classes.push("wp-core-ui".into());
    classes.push("admin-color-modern".into());
    if crate::common::is_rtl(ctx) {
        classes.push("rtl".into());
    }
    ctx.header("Content-Type", "text/html; charset=utf-8");
    ctx.echo(&format!(
        "<!DOCTYPE html>\n<html {}>\n<head>\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\t<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" />\n\t<meta name=\"robots\" content=\"noindex,nofollow\" />\n\t<title>{}</title>\n\t",
        language_attributes(ctx),
        __(ctx, "WordPress &rsaquo; Setup Configuration File"),
    ));
    wp_admin_css(ctx, "install");
    ctx.echo(&format!(
        "</head>\n<body class=\"{}\">\n<p id=\"logo\">{}</p>\n\t",
        classes.join(" "),
        __(ctx, "WordPress")
    ));
}

/// Step 0: "Before getting started".
fn step_0(ctx: &Ctx, language: &str) {
    let mut loaded_language: Option<String> = None;
    if !language.is_empty()
        && let Some(l) = wp_download_language_pack(ctx, language)
    {
        load_default_textdomain(ctx, &l);
        loaded_language = Some(l);
    }
    display_header(ctx, &[]);
    let mut step_1 = String::from("setup-config.php?step=1");
    if ctx.req.param_value("noapi").is_some() {
        step_1.push_str("&amp;noapi");
    }
    if let Some(l) = &loaded_language {
        step_1.push_str("&amp;language=");
        step_1.push_str(l);
    }
    let code = "<code>wp-config.php</code>";
    let mut o = String::new();
    o.push_str("<h1 class=\"screen-reader-text\">\n\t\t");
    o.push_str(&__(ctx, "Before getting started"));
    o.push_str("</h1>\n<p>");
    o.push_str(&__(
        ctx,
        "Welcome to WordPress. Before getting started, you will need to know the following items.",
    ));
    o.push_str("</p>\n<ol>\n");
    for item in [
        "Database name",
        "Database username",
        "Database password",
        "Database host",
        "Table prefix (if you want to run more than one WordPress in a single database)",
    ] {
        o.push_str(&format!("\t<li>{}</li>\n", __(ctx, item)));
    }
    o.push_str("</ol>\n<p>\n\t\t");
    o.push_str(&sprintf(
        &__(ctx, "This information is being used to create a %s file."),
        &[code],
    ));
    o.push_str("\t<strong>\n\t\t");
    o.push_str(&sprintf(
        &__(ctx, "If for any reason this automatic file creation does not work, do not worry. All this does is fill in the database information to a configuration file. You may also simply open %1$s in a text editor, fill in your information, and save it as %2$s."),
        &["<code>wp-config-sample.php</code>", code],
    ));
    o.push_str("\t</strong>\n\t\t");
    o.push_str(&sprintf(
        &__(
            ctx,
            "Need more help? <a href=\"%1$s\">Read the support article on %2$s</a>.",
        ),
        &[
            &__(
                ctx,
                "https://developer.wordpress.org/advanced-administration/wordpress/wp-config/",
            ),
            code,
        ],
    ));
    o.push_str("</p>\n<p>");
    o.push_str(&__(ctx, "In all likelihood, these items were supplied to you by your web host. If you do not have this information, then you will need to contact them before you can continue. If you are ready&hellip;"));
    o.push_str("</p>\n\n<p class=\"step\"><a href=\"");
    o.push_str(&step_1);
    o.push_str("\" class=\"button button-large\">");
    o.push_str(&__(ctx, "Let&#8217;s go!"));
    o.push_str("</a></p>\n\t\t");
    ctx.echo(&o);
}

/// Step 1: the database connection form.
fn step_1(ctx: &Ctx, language: &str) {
    load_default_textdomain(ctx, language);
    display_header(ctx, &[]);
    let autofocus = if rf_models::posts::wp_is_mobile(ctx) {
        ""
    } else {
        " autofocus"
    };
    let mut o = String::new();
    o.push_str("<h1 class=\"screen-reader-text\">\n\t\t");
    o.push_str(&__(ctx, "Set up your database connection"));
    o.push_str("</h1>\n<form method=\"post\" action=\"setup-config.php?step=2\">\n\t<p>");
    o.push_str(&__(ctx, "Below you should enter your database connection details. If you are not sure about these, contact your host."));
    o.push_str("</p>\n\t<table class=\"form-table\" role=\"presentation\">\n\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"dbname\">");
    o.push_str(&__(ctx, "Database Name"));
    o.push_str("</label></th>\n\t\t\t<td><input name=\"dbname\" id=\"dbname\" type=\"text\" aria-describedby=\"dbname-desc\" size=\"25\" placeholder=\"wordpress\"");
    o.push_str(autofocus);
    o.push_str(" />\n\t\t\t<p id=\"dbname-desc\">");
    o.push_str(&__(
        ctx,
        "The name of the database you want to use with WordPress.",
    ));
    o.push_str("</p></td>\n\t\t</tr>\n\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"uname\">");
    o.push_str(&__(ctx, "Username"));
    o.push_str("</label></th>\n\t\t\t<td><input name=\"uname\" id=\"uname\" type=\"text\" aria-describedby=\"uname-desc\" size=\"25\" placeholder=\"");
    o.push_str(&htmlspecialchars_quotes(&_x(
        ctx,
        "username",
        "example username",
    )));
    o.push_str("\" />\n\t\t\t<p id=\"uname-desc\">");
    o.push_str(&__(ctx, "Your database username."));
    o.push_str("</p></td>\n\t\t</tr>\n\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"pwd\">");
    o.push_str(&__(ctx, "Password"));
    o.push_str("</label></th>\n\t\t\t<td>\n\t\t\t\t<div class=\"wp-pwd\">\n\t\t\t\t\t<input name=\"pwd\" id=\"pwd\" type=\"password\" class=\"regular-text\" data-reveal=\"1\" aria-describedby=\"pwd-desc\" size=\"25\" placeholder=\"");
    o.push_str(&htmlspecialchars_quotes(&_x(
        ctx,
        "password",
        "example password",
    )));
    o.push_str("\" autocomplete=\"off\" spellcheck=\"false\" />\n\t\t\t\t\t<button type=\"button\" class=\"button wp-hide-pw user-new-password-toggle pwd-toggle hide-if-no-js\" data-toggle=\"0\" data-start-masked=\"1\" aria-label=\"");
    o.push_str(&esc_attr(ctx, &__(ctx, "Show password")));
    o.push_str("\">\n\t\t\t\t\t\t<span class=\"dashicons dashicons-visibility\"></span>\n\t\t\t\t\t\t<span class=\"text\">");
    o.push_str(&__(ctx, "Show"));
    o.push_str("</span>\n\t\t\t\t\t</button>\n\t\t\t\t</div>\n\t\t\t\t<p id=\"pwd-desc\">");
    o.push_str(&__(ctx, "Your database password."));
    o.push_str(
        "</p>\n\t\t\t</td>\n\t\t</tr>\n\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"dbhost\">",
    );
    o.push_str(&__(ctx, "Database Host"));
    o.push_str("</label></th>\n\t\t\t<td><input name=\"dbhost\" id=\"dbhost\" type=\"text\" aria-describedby=\"dbhost-desc\" size=\"25\" value=\"localhost\" />\n\t\t\t<p id=\"dbhost-desc\">\n\t\t\t");
    o.push_str(&sprintf(
        &__(
            ctx,
            "You should be able to get this info from your web host, if %s does not work.",
        ),
        &["<code>localhost</code>"],
    ));
    o.push_str(
        "\t\t\t</p></td>\n\t\t</tr>\n\t\t<tr>\n\t\t\t<th scope=\"row\"><label for=\"prefix\">",
    );
    o.push_str(&__(ctx, "Table Prefix"));
    o.push_str("</label></th>\n\t\t\t<td><input name=\"prefix\" id=\"prefix\" type=\"text\" aria-describedby=\"prefix-desc\" value=\"wp_\" size=\"25\" />\n\t\t\t<p id=\"prefix-desc\">");
    o.push_str(&__(
        ctx,
        "If you want to run multiple WordPress installations in a single database, change this.",
    ));
    o.push_str("</p></td>\n\t\t</tr>\n\t</table>\n\t\t");
    if ctx.req.get.get("noapi").is_some() {
        o.push_str("<input name=\"noapi\" type=\"hidden\" value=\"1\" />");
    }
    o.push_str("\t<input type=\"hidden\" name=\"language\" value=\"");
    o.push_str(&esc_attr(ctx, language));
    o.push_str("\" />\n\t<p class=\"step\"><input name=\"submit\" type=\"submit\" value=\"");
    o.push_str(&htmlspecialchars_quotes(&__(ctx, "Submit")));
    o.push_str("\" class=\"button button-large\" /></p>\n</form>\n\t\t");
    ctx.echo(&o);
    wp_print_scripts(ctx, &["password-toggle"]);
}

/// The values posted to step 2.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DbSettings {
    pub dbname: String,
    pub uname: String,
    pub pwd: String,
    pub dbhost: String,
    pub prefix: String,
}

/// Outcome of the connection test (`$wpdb->db_connect()` + `SELECT $prefix`).
#[derive(Debug, Clone, PartialEq)]
pub enum DbCheck {
    /// Connected, database selected, prefix not parseable as a value.
    Ok,
    /// `db_connect_fail`.
    ConnectFailed,
    /// `db_select_fail`.
    SelectFailed,
    /// MySQL accepted `SELECT $prefix`.
    PrefixIsValue,
}

/// Test the connection settings like setup-config.php: connect without a database, select
/// it, then check that `SELECT {prefix}` fails.
pub fn check_db_settings(s: &DbSettings) -> DbCheck {
    let (host, port, socket) = rf_core::config::parse_db_host(&s.dbhost);
    let mut b = mysql::OptsBuilder::new()
        .user(Some(s.uname.clone()))
        .pass(Some(s.pwd.clone()))
        .tcp_connect_timeout(Some(std::time::Duration::from_secs(30)));
    b = match socket {
        Some(sock) => b.socket(Some(sock)).ip_or_hostname(Some("localhost")),
        None => b.ip_or_hostname(Some(host)).tcp_port(port),
    };
    let mut conn = match mysql::Conn::new(b) {
        Ok(c) => c,
        Err(e) => {
            tracing::info!("setup-config: cannot connect to {}: {e}", s.dbhost);
            return DbCheck::ConnectFailed;
        }
    };
    if conn.select_db(&s.dbname).is_err() {
        return DbCheck::SelectFailed;
    }
    use mysql::prelude::Queryable;
    match conn.query_drop(format!("SELECT {}", s.prefix)) {
        Ok(()) => DbCheck::PrefixIsValue,
        Err(_) => DbCheck::Ok,
    }
}

/// `$wpdb->db_connect()`'s `db_connect_fail` message.
pub fn db_connect_fail_message(ctx: &Ctx, dbhost: &str) -> String {
    let mut m = format!(
        "<h1>{}</h1>\n",
        __(ctx, "Error establishing a database connection")
    );
    m.push_str(&format!(
        "<p>{}</p>\n",
        sprintf(
            &__(ctx, "This either means that the username and password information in your %1$s file is incorrect or that contact with the database server at %2$s could not be established. This could mean your host&#8217;s database server is down."),
            &["<code>wp-config.php</code>", &format!("<code>{}</code>", htmlspecialchars_quotes(dbhost))],
        )
    ));
    m.push_str("<ul>\n");
    m.push_str(&format!(
        "<li>{}</li>\n",
        __(
            ctx,
            "Are you sure you have the correct username and password?"
        )
    ));
    m.push_str(&format!(
        "<li>{}</li>\n",
        __(ctx, "Are you sure you have typed the correct hostname?")
    ));
    m.push_str(&format!(
        "<li>{}</li>\n",
        __(ctx, "Are you sure the database server is running?")
    ));
    m.push_str("</ul>\n");
    m.push_str(&format!(
        "<p>{}</p>\n",
        sprintf(
            &__(ctx, "If you are unsure what these terms mean you should probably contact your host. If you still need help you can always visit the <a href=\"%s\">WordPress support forums</a>."),
            &[&__(ctx, "https://wordpress.org/support/forums/")],
        )
    ));
    m
}

/// `$wpdb->select()`'s `db_select_fail` message.
pub fn db_select_fail_message(ctx: &Ctx, db: &str, user: &str) -> String {
    let db_h = htmlspecialchars_quotes(db);
    let mut m = format!("<h1>{}</h1>\n", __(ctx, "Cannot select database"));
    m.push_str(&format!(
        "<p>{}</p>\n",
        sprintf(
            &__(ctx, "The database server could be connected to (which means your username and password is okay) but the %s database could not be selected."),
            &[&format!("<code>{db_h}</code>")],
        )
    ));
    m.push_str("<ul>\n");
    m.push_str(&format!(
        "<li>{}</li>\n",
        __(ctx, "Are you sure it exists?")
    ));
    m.push_str(&format!(
        "<li>{}</li>\n",
        sprintf(
            &__(
                ctx,
                "Does the user %1$s have permission to use the %2$s database?"
            ),
            &[
                &format!("<code>{}</code>", htmlspecialchars_quotes(user)),
                &format!("<code>{db_h}</code>")
            ],
        )
    ));
    m.push_str(&format!(
        "<li>{}</li>\n",
        sprintf(
            &__(ctx, "On some systems the name of your database is prefixed with your username, so it would be like <code>username_%1$s</code>. Could that be the problem?"),
            &[&db_h],
        )
    ));
    m.push_str("</ul>\n");
    m.push_str(&format!(
        "<p>{}</p>\n",
        sprintf(
            &__(ctx, "If you do not know how to set up a database you should <strong>contact your host</strong>. If all else fails you may find help at the <a href=\"%s\">WordPress support forums</a>."),
            &[&__(ctx, "https://wordpress.org/support/forums/")],
        )
    ));
    m
}

/// The eight secret keys: 64 characters each from WordPress' alphabet, CSPRNG.
pub fn generate_secret_keys() -> Vec<String> {
    use rand::Rng;
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*()-_ []{}<>~`+=,.;:/?|";
    let mut rng = rand::rngs::OsRng;
    (0..8)
        .map(|_| {
            (0..64)
                .map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char)
                .collect()
        })
        .collect()
}

/// PHP `addcslashes( $s, "\\'" )`.
fn addcslashes_quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// Fill the sample's lines (PHP `file()` lines) with the database settings, prefix and
/// keys — the loop of setup-config.php step 2. `charset_utf8mb4` is PHP's
/// `'utf8mb4' === $wpdb->charset || ! $wpdb->charset` (always true for a fresh `wpdb`).
pub fn build_config_lines(
    lines: &mut [String],
    s: &DbSettings,
    secret_keys: &[String],
    charset_utf8mb4: bool,
) {
    static DEFINE_RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"^define\(\s*'([A-Z_]+)',([ ]+)").unwrap()
    });
    let mut key = 0usize;
    for line in lines.iter_mut() {
        if line.starts_with("$table_prefix =") {
            *line = format!("$table_prefix = '{}';\r\n", addcslashes_quote(&s.prefix));
            continue;
        }
        let Some(m) = DEFINE_RE.captures(line) else {
            continue;
        };
        let constant = m[1].to_string();
        let padding = m[2].to_string();
        match constant.as_str() {
            "DB_NAME" | "DB_USER" | "DB_PASSWORD" | "DB_HOST" => {
                let v = match constant.as_str() {
                    "DB_NAME" => &s.dbname,
                    "DB_USER" => &s.uname,
                    "DB_PASSWORD" => &s.pwd,
                    _ => &s.dbhost,
                };
                *line = format!(
                    "define( '{constant}',{padding}'{}' );\r\n",
                    addcslashes_quote(v)
                );
            }
            "DB_CHARSET" => {
                if charset_utf8mb4 {
                    *line = format!("define( '{constant}',{padding}'utf8mb4' );\r\n");
                }
            }
            "AUTH_KEY" | "SECURE_AUTH_KEY" | "LOGGED_IN_KEY" | "NONCE_KEY" | "AUTH_SALT"
            | "SECURE_AUTH_SALT" | "LOGGED_IN_SALT" | "NONCE_SALT" => {
                // PHP: $secret_keys[ $key++ ] (a missing key is null → '').
                let k = secret_keys.get(key).cloned().unwrap_or_default();
                key += 1;
                *line = format!("define( '{constant}',{padding}'{k}' );\r\n");
            }
            _ => {}
        }
    }
}

/// Step 2: test the connection, build the configuration, write it (or show it).
fn step_2(
    ctx: &Ctx,
    language: &str,
    sample_path: Option<&std::path::Path>,
    config_file: &mut [String],
) -> RfResult<()> {
    load_default_textdomain(ctx, language);
    let s = DbSettings {
        dbname: php_trim(&crate::common::post(ctx, "dbname")).to_string(),
        uname: php_trim(&crate::common::post(ctx, "uname")).to_string(),
        pwd: php_trim(&crate::common::post(ctx, "pwd")).to_string(),
        dbhost: php_trim(&crate::common::post(ctx, "dbhost")).to_string(),
        prefix: php_trim(&crate::common::post(ctx, "prefix")).to_string(),
    };

    let mut step_1 = String::from("setup-config.php?step=1");
    let mut install = String::from("install.php");
    if ctx.req.param_value("noapi").is_some() {
        step_1.push_str("&amp;noapi");
    }
    if !language.is_empty() {
        step_1.push_str("&amp;language=");
        step_1.push_str(language);
        install.push_str("?language=");
        install.push_str(language);
    } else {
        install.push_str("?language=en_US");
    }
    let tryagain_link = format!(
        "</p><p class=\"step\"><a href=\"{step_1}\" onclick=\"javascript:history.go(-1);return false;\" class=\"button button-large\">{}</a>",
        __(ctx, "Try Again")
    );

    if s.prefix.is_empty() || s.prefix == "0" {
        return Err(wp_die(
            ctx,
            format!(
                "{}{tryagain_link}",
                __(
                    ctx,
                    "<strong>Error:</strong> \"Table Prefix\" must not be empty."
                )
            ),
            "",
            DieArgs::default(),
        ));
    }
    if !s
        .prefix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(wp_die(
            ctx,
            format!(
                "{}{tryagain_link}",
                __(
                    ctx,
                    "<strong>Error:</strong> \"Table Prefix\" can only contain numbers, letters, and underscores."
                )
            ),
            "",
            DieArgs::default(),
        ));
    }

    match check_db_settings(&s) {
        DbCheck::ConnectFailed => {
            return Err(wp_die(
                ctx,
                format!("{}{tryagain_link}", db_connect_fail_message(ctx, &s.dbhost)),
                "",
                DieArgs::default(),
            ));
        }
        DbCheck::SelectFailed => {
            return Err(wp_die(
                ctx,
                format!(
                    "{}{tryagain_link}",
                    db_select_fail_message(ctx, &s.dbname, &s.uname)
                ),
                "",
                DieArgs::default(),
            ));
        }
        DbCheck::PrefixIsValue => {
            return Err(wp_die(
                ctx,
                __(ctx, "<strong>Error:</strong> \"Table Prefix\" is invalid."),
                "",
                DieArgs::default(),
            ));
        }
        DbCheck::Ok => {}
    }

    let secret_keys = generate_secret_keys();
    build_config_lines(config_file, &s, &secret_keys, true);

    let path_to_wp_config = config_write_path(ctx, sample_path);
    let dir = path_to_wp_config
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    let code = "<code>wp-config.php</code>";

    if !is_dir_writable(&dir) {
        display_header(ctx, &[]);
        let config_text: String = config_file.iter().map(|l| htmlentities_compat(l)).collect();
        let mut o = String::new();
        o.push_str("<p>\n\t\t\t");
        o.push_str(&sprintf(&__(ctx, "Unable to write to %s file."), &[code]));
        o.push_str("</p>\n<p id=\"wp-config-description\">\n\t\t\t");
        o.push_str(&sprintf(
            &__(
                ctx,
                "You can create the %s file manually and paste the following text into it.",
            ),
            &[code],
        ));
        o.push_str(
            "</p>\n<p class=\"configuration-rules-label\"><label for=\"wp-config\">\n\t\t\t",
        );
        o.push_str(&sprintf(&__(ctx, "Configuration rules for %s:"), &[code]));
        o.push_str("\t</label></p>\n<textarea id=\"wp-config\" cols=\"98\" rows=\"15\" class=\"code\" readonly=\"readonly\" aria-describedby=\"wp-config-description\">");
        o.push_str(&config_text);
        o.push_str("</textarea>\n<p>");
        o.push_str(&__(
            ctx,
            "After you&#8217;ve done that, click &#8220;Run the installation&#8221;.",
        ));
        o.push_str("</p>\n<p class=\"step\"><a href=\"");
        o.push_str(&install);
        o.push_str("\" class=\"button button-large\">");
        o.push_str(&__(ctx, "Run the installation"));
        o.push_str("</a></p>\n<script>\n(function(){\nif ( ! /iPad|iPod|iPhone/.test( navigator.userAgent ) ) {\n\tvar el = document.getElementById('wp-config');\n\tel.focus();\n\tel.select();\n}\n})();\n</script>\n\t\t\t");
        ctx.echo(&o);
        return Ok(());
    }

    let mut error_message = String::new();
    let written = match std::fs::File::create(&path_to_wp_config) {
        Ok(mut f) => {
            use std::io::Write;
            for line in config_file.iter() {
                if let Err(e) = f.write_all(line.as_bytes()) {
                    tracing::error!("setup-config: writing {}: {e}", path_to_wp_config.display());
                }
            }
            true
        }
        Err(e) => {
            tracing::warn!(
                "setup-config: cannot open {}: {e}",
                path_to_wp_config.display()
            );
            if path_to_wp_config.exists() && !is_file_writable(&path_to_wp_config) {
                error_message = sprintf(
                    &__(
                        ctx,
                        "You need to make the file %1$s writable before you can save your changes. See <a href=\"%2$s\">Changing File Permissions</a> for more information.",
                    ),
                    &[
                        code,
                        &__(
                            ctx,
                            "https://developer.wordpress.org/advanced-administration/server/file-permissions/",
                        ),
                    ],
                );
            } else {
                error_message = sprintf(&__(ctx, "Unable to write to %s file."), &[code]);
            }
            false
        }
    };
    // WordPress does `chmod( $path_to_wp_config, 0666 )`, which makes the database password
    // and the salts world-readable and -writable. RustFolio writes the file itself and is
    // the only reader, so it uses 0640 (roadmap quick win 14, security audit F10; output-neutral).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            &path_to_wp_config,
            std::fs::Permissions::from_mode(WP_CONFIG_MODE),
        );
    }
    display_header(ctx, &[]);
    if written {
        request_reload(ctx);
        let mut o = String::new();
        o.push_str("<h1 class=\"screen-reader-text\">\n\t\t\t\t");
        o.push_str(&__(ctx, "Successful database connection"));
        o.push_str("</h1>\n<p>");
        o.push_str(&__(ctx, "All right, sparky! You&#8217;ve made it through this part of the installation. WordPress can now communicate with your database. If you are ready, time now to&hellip;"));
        o.push_str("</p>\n\n<p class=\"step\"><a href=\"");
        o.push_str(&install);
        o.push_str("\" class=\"button button-large\">");
        o.push_str(&__(ctx, "Run the installation"));
        o.push_str("</a></p>\n\t\t\t\t");
        ctx.echo(&o);
    } else {
        ctx.echo(&format!("<p>{error_message}</p>"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_lines_are_filled_like_php() {
        let mut lines = crate::config::php_file_lines(crate::config::WP_CONFIG_SAMPLE);
        let s = DbSettings {
            dbname: "db".into(),
            uname: "u'ser".into(),
            pwd: "p\\w".into(),
            dbhost: "127.0.0.1:3307".into(),
            prefix: "rf_".into(),
        };
        let keys: Vec<String> = (0..8).map(|i| format!("key{i}")).collect();
        build_config_lines(&mut lines, &s, &keys, true);
        let text = lines.concat();
        assert!(text.contains("define( 'DB_NAME', 'db' );\r\n"));
        assert!(text.contains("define( 'DB_USER', 'u\\'ser' );\r\n"));
        assert!(text.contains("define( 'DB_PASSWORD', 'p\\\\w' );\r\n"));
        assert!(text.contains("define( 'DB_HOST', '127.0.0.1:3307' );\r\n"));
        assert!(text.contains("define( 'AUTH_KEY',         'key0' );\r\n"));
        assert!(text.contains("define( 'NONCE_SALT',       'key7' );\r\n"));
        assert!(text.contains("$table_prefix = 'rf_';\r\n"));
        // rf-core reads it back.
        let cfg = rf_core::Config::parse_wp_config(&text, "web".into());
        assert_eq!(cfg.db_user, "u'ser");
        assert_eq!(cfg.db_password, "p\\w");
        assert_eq!(cfg.table_prefix, "rf_");
        assert_eq!(cfg.db_port, 3307);
        assert_eq!(cfg.salt_constant("LOGGED_IN_SALT"), "key6");
    }

    #[test]
    fn secret_keys_shape() {
        let keys = generate_secret_keys();
        assert_eq!(keys.len(), 8);
        for k in &keys {
            assert_eq!(k.chars().count(), 64);
            assert!(!k.contains('\'') && !k.contains('\\'));
        }
        assert_ne!(keys[0], keys[1]);
    }

    #[test]
    fn generated_config_with_random_keys_parses() {
        for _ in 0..50 {
            let mut lines = crate::config::php_file_lines(crate::config::WP_CONFIG_SAMPLE);
            let keys = generate_secret_keys();
            build_config_lines(
                &mut lines,
                &DbSettings {
                    prefix: "wp_".into(),
                    ..Default::default()
                },
                &keys,
                true,
            );
            let cfg = rf_core::Config::parse_wp_config(&lines.concat(), "web".into());
            assert_eq!(cfg.salt_constant("AUTH_KEY"), keys[0]);
            assert_eq!(cfg.salt_constant("NONCE_SALT"), keys[7]);
        }
    }
}
