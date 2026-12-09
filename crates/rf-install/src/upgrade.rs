//! `wp-admin/upgrade.php` — the "Database Update Required" screen.
//!
//! * `?step=upgrade_db` runs [`rf_schema::wp_upgrade`] and prints `0` (used by the
//!   auto-updater / Ajax).
//! * `?step=0` (default) explains, `?step=1` runs the upgrade and prints "Update Complete"
//!   with a "Continue" link to `backto` (validated) or the home page.
//! * "No Update Required" when `db_version` is current or WordPress is not installed.
//!
//! Deviation: the PHP version / PHP extension requirement checks always pass (RustFolio runs
//! no PHP); the MySQL check is kept.

use crate::common::{
    __, begin_installing_request, ensure_asset_base_url, esc_url, language_attributes, sprintf,
    wp_admin_css,
};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Response, RfResult};

/// The script path this module handles.
pub const SCRIPT: &str = "wp-admin/upgrade.php";

/// `delete_site_transient( $transient )` while `WP_INSTALLING`: the action fires and only
/// the object cache entry is removed (PHP never touches the options table then).
fn delete_site_transient_installing(ctx: &Ctx, name: &str) {
    rf_core::hooks::do_action(
        ctx,
        &format!("delete_site_transient_{name}"),
        &[rf_core::json!(name)],
    );
    ctx.cache.borrow_mut().delete(name, "site-transient");
}

/// `wp-admin/upgrade.php` request handler.
pub fn handle(ctx: &Ctx) -> RfResult<Response> {
    begin_installing_request(ctx, "upgrade.php", false);
    crate::common::ensure_schema_translator(ctx);
    // wp-settings.php's wp_not_installed() (dies on a damaged database before any output).
    let installed = crate::common::is_blog_installed_early(ctx)?;
    ensure_asset_base_url(ctx, SCRIPT);
    rf_auth::redirect::nocache_headers(ctx);
    delete_site_transient_installing(ctx, "update_core");

    let step_raw = ctx.req.get.get("step").cloned();
    if step_raw.as_ref().and_then(|v| v.as_str()) == Some("upgrade_db") {
        rf_schema::wp_upgrade(ctx)?;
        ctx.echo("0");
        let mut r = Response::new(200);
        r.body = ctx.take_output().into_bytes();
        return Ok(r);
    }
    let step = match &step_raw {
        None => 0,
        Some(v) => rf_core::php::value_intval(v),
    };

    let (mysql_ok, mysql_version) = crate::install::mysql_compat(ctx);

    let html_type = to_php_string(&rf_core::options::get_option(ctx, "html_type"));
    let charset = to_php_string(&rf_core::options::get_option(ctx, "blog_charset"));
    let content_type = format!("{html_type}; charset={charset}");
    let bloginfo_html_type = rf_core::hooks::apply_filters_str(
        ctx,
        "bloginfo",
        html_type.clone(),
        &[rf_core::json!("html_type")],
    );

    let mut o = String::new();
    o.push_str(&format!(
        "<!DOCTYPE html>\n<html {}>\n<head>\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\t<meta http-equiv=\"Content-Type\" content=\"{bloginfo_html_type}; charset={charset}\" />\n\t<meta name=\"robots\" content=\"noindex,nofollow\" />\n\t<title>{}</title>\n\t",
        language_attributes(ctx),
        __(ctx, "WordPress &rsaquo; Update"),
    ));
    ctx.echo(&o);
    o.clear();
    wp_admin_css(ctx, "install");
    o.push_str(&format!(
        "</head>\n<body class=\"wp-core-ui admin-color-modern\">\n<p id=\"logo\">{}</p>\n\n",
        __(ctx, "WordPress")
    ));

    let db_version = rf_core::php::value_intval(&rf_core::options::get_option(ctx, "db_version"));
    if db_version == rf_core::WP_DB_VERSION as i64 || !installed {
        o.push_str(&format!(
            "\n<h1>{}</h1>\n<p>{}</p>\n<p class=\"step\"><a class=\"button button-large\" href=\"{}/\">{}</a></p>\n\n\t",
            __(ctx, "No Update Required"),
            __(ctx, "Your WordPress database is already up to date!"),
            esc_url(ctx, &to_php_string(&rf_core::options::get_option(ctx, "home"))),
            __(ctx, "Continue"),
        ));
    } else if !mysql_ok {
        let message = sprintf(
            &__(
                ctx,
                "You cannot update because <a href=\"%1$s\">WordPress %2$s</a> requires MySQL version %3$s or higher. You are running version %4$s.",
            ),
            &[
                &crate::install::version_url(ctx),
                rf_core::WP_VERSION,
                crate::install::REQUIRED_MYSQL_VERSION,
                &mysql_version,
            ],
        );
        o.push_str(&format!("<p>{message}</p>"));
    } else {
        match step {
            0 => {
                let goback = rf_auth::nonces::wp_get_referer(ctx)
                    .map(|g| rf_core::util::urlencode(&rf_formatting::sanitize_url(ctx, &g, None)))
                    .unwrap_or_default();
                o.push_str(&format!(
                    "\t<h1>{}</h1>\n<p>{}</p>\n<p>{}</p>\n<p class=\"step\"><a class=\"button button-large button-primary\" href=\"upgrade.php?step=1&amp;backto={goback}\">{}</a></p>\n\t\t\t",
                    __(ctx, "Database Update Required"),
                    __(ctx, "WordPress has been updated! Next and final step is to update your database to the newest version."),
                    __(ctx, "The database update process may take a little while, so please be patient."),
                    __(ctx, "Update WordPress Database"),
                ));
            }
            1 => {
                ctx.echo(&o);
                o.clear();
                rf_schema::wp_upgrade(ctx)?;
                let home = format!(
                    "{}/",
                    to_php_string(&rf_schema::util::get_option_raw(ctx, "home"))
                );
                let backto = match ctx.req.query("backto") {
                    Some(b) if !b.is_empty() && b != "0" => rf_core::util::urldecode(b),
                    _ => home.clone(),
                };
                let backto = esc_url(ctx, &backto);
                let backto = rf_auth::redirect::wp_validate_redirect(ctx, &backto, &home);
                o.push_str(&format!(
                    "\t<h1>{}</h1>\n\t<p>{}</p>\n\t<p class=\"step\"><a class=\"button button-large\" href=\"{backto}\">{}</a></p>\n\t\t\t",
                    __(ctx, "Update Complete"),
                    __(ctx, "Your WordPress database has been successfully updated!"),
                    __(ctx, "Continue"),
                ));
            }
            _ => {}
        }
    }
    o.push_str("</body>\n</html>\n");
    ctx.echo(&o);
    Ok(crate::common::html_response(ctx, &content_type))
}
