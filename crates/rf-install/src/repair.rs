//! `wp-admin/maint/repair.php` — database repair and optimization.
//!
//! Without `define( 'WP_ALLOW_REPAIR', true )` in wp-config.php the page explains how to
//! enable it (and checks the eight secret keys). With it, `?repair=1` runs `CHECK TABLE` /
//! `REPAIR TABLE` on every WordPress table (plus the `tables_to_repair` filter) and
//! `?repair=2` additionally `ANALYZE TABLE` / `OPTIMIZE TABLE`, exactly like PHP.
//!
//! Integration note: PHP defines `WP_REPAIRING`, which makes `is_blog_installed()` return
//! true when the options table is unreadable, so `wp_not_installed()` does not redirect to
//! install.php. The server's bootstrap must skip its not-installed redirect for this script.

use crate::common::{__, language_attributes, sprintf, wp_admin_css};
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Response, RfResult, Value, json};

/// The script path this module handles.
pub const SCRIPT: &str = "wp-admin/maint/repair.php";

/// `$wpdb->tables()` (scope `all`, single site): global tables first, then the blog tables,
/// with `CUSTOM_USER_TABLE` / `CUSTOM_USER_META_TABLE`.
pub fn wpdb_tables_all(ctx: &Ctx) -> Vec<String> {
    let db = ctx.db();
    let mut out = Vec::new();
    for t in [
        "users",
        "usermeta",
        "posts",
        "comments",
        "links",
        "options",
        "postmeta",
        "terms",
        "term_taxonomy",
        "term_relationships",
        "termmeta",
        "commentmeta",
    ] {
        let name = match (
            t,
            ctx.cfg().constant("CUSTOM_USER_TABLE"),
            ctx.cfg().constant("CUSTOM_USER_META_TABLE"),
        ) {
            ("users", Some(c), _) => c.to_string(),
            ("usermeta", _, Some(c)) => c.to_string(),
            _ => db.t(t),
        };
        out.push(name);
    }
    out
}

/// `%i` of `$wpdb->prepare()`: a backtick-quoted identifier.
fn quote_identifier(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// `$wpdb->get_row( "<OP> TABLE %i" )->Msg_text` (`None` when no row / an error).
fn table_op(ctx: &Ctx, op: &str, table: &str) -> Option<String> {
    let sql = format!("{op} TABLE {}", quote_identifier(table));
    match ctx.db().get_row(&sql, ()) {
        Ok(Some(row)) => Some(row.get("Msg_text").unwrap_or("").to_string()),
        Ok(None) => None,
        Err(e) => {
            tracing::warn!("repair.php: {sql}: {e}");
            None
        }
    }
}

/// `wp-admin/maint/repair.php` request handler.
pub fn handle(ctx: &Ctx) -> RfResult<Response> {
    // The options table may be unreadable (that is what this page is for): the assets then
    // use wp_guess_url() like PHP's script loader.
    crate::common::ensure_asset_base_url(ctx, SCRIPT);
    let mut o = String::new();
    o.push_str(&format!(
        "<!DOCTYPE html>\n<html {}>\n<head>\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\t<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" />\n\t<meta name=\"robots\" content=\"noindex,nofollow\" />\n\t<title>{}</title>\n\t",
        language_attributes(ctx),
        __(ctx, "WordPress &rsaquo; Database Repair"),
    ));
    ctx.echo(&o);
    o.clear();
    wp_admin_css(ctx, "install");
    o.push_str(&format!(
        "</head>\n<body class=\"wp-core-ui admin-color-modern\">\n<p id=\"logo\">{}</p>\n\n",
        __(ctx, "WordPress")
    ));

    if !ctx.cfg().constant_bool("WP_ALLOW_REPAIR", false) {
        not_allowed(ctx, &mut o);
    } else if ctx.req.get.get("repair").is_some() {
        ctx.echo(&o);
        o.clear();
        repair(ctx, &mut o);
    } else {
        o.push_str(&format!(
            "<h1 class=\"screen-reader-text\">{}</h1>",
            __(ctx, "WordPress database repair")
        ));
        if ctx.req.query("referrer") == Some("is_blog_installed") {
            o.push_str(&format!(
                "<p>{}</p>",
                __(ctx, "One or more database tables are unavailable. To allow WordPress to attempt to repair these tables, press the &#8220;Repair Database&#8221; button. Repairing can take a while, so please be patient.")
            ));
        } else {
            o.push_str(&format!(
                "<p>{}</p>",
                __(ctx, "WordPress can automatically look for some common database problems and repair them. Repairing can take a while, so please be patient.")
            ));
        }
        o.push_str(&format!(
            "\t<p class=\"step\"><a class=\"button button-large\" href=\"repair.php?repair=1\">{}</a></p>\n\t<p>{}</p>\n\t<p class=\"step\"><a class=\"button button-large\" href=\"repair.php?repair=2\">{}</a></p>\n\t",
            __(ctx, "Repair Database"),
            __(ctx, "WordPress can also attempt to optimize the database. This improves performance in some situations. Repairing and optimizing the database can take a long time and the database will be locked while optimizing."),
            __(ctx, "Repair and Optimize Database"),
        ));
    }
    o.push_str("</body>\n</html>\n");
    ctx.echo(&o);
    Ok(crate::common::html_response(
        ctx,
        "text/html; charset=utf-8",
    ))
}

fn not_allowed(ctx: &Ctx, o: &mut String) {
    o.push_str(&format!(
        "<h1 class=\"screen-reader-text\">{}</h1>",
        __(ctx, "Allow automatic database repair")
    ));
    o.push_str("<p>");
    o.push_str(&sprintf(
        &__(ctx, "To allow use of this page to automatically repair database problems, please add the following line to your %s file. Once this line is added to your config, reload this page."),
        &["<code>wp-config.php</code>"],
    ));
    o.push_str("</p><p><code>define('WP_ALLOW_REPAIR', true);</code></p>");

    let mut default_keys = vec!["put your unique phrase here".to_string()];
    let translated = __(ctx, "put your unique phrase here");
    if !default_keys.contains(&translated) {
        default_keys.push(translated);
    }
    let mut missing_key = false;
    // $duplicated_keys[ constant( $key ) ] = isset( $duplicated_keys[ constant( $key ) ] );
    let mut duplicated: indexmap::IndexMap<String, bool> = indexmap::IndexMap::new();
    for key in [
        "AUTH_KEY",
        "SECURE_AUTH_KEY",
        "LOGGED_IN_KEY",
        "NONCE_KEY",
        "AUTH_SALT",
        "SECURE_AUTH_SALT",
        "LOGGED_IN_SALT",
        "NONCE_SALT",
    ] {
        match ctx.cfg().constant(key) {
            Some(v) => {
                let seen = duplicated.contains_key(v);
                duplicated.insert(v.to_string(), seen);
            }
            None => missing_key = true,
        }
    }
    for d in &default_keys {
        if let Some(v) = duplicated.get_mut(d) {
            *v = true;
        }
    }
    if duplicated.values().any(|v| *v) || missing_key {
        o.push_str(&format!(
            "<h2 class=\"screen-reader-text\">{}</h2>",
            __(ctx, "Check secret keys")
        ));
        o.push_str(&format!(
            "<p>{}</p>",
            sprintf(
                &__(ctx, "While you are editing your %1$s file, take a moment to make sure you have all 8 keys and that they are unique. You can generate these using the <a href=\"%2$s\">WordPress.org secret key service</a>."),
                &["<code>wp-config.php</code>", "https://api.wordpress.org/secret-key/1.1/salt/"],
            )
        ));
    }
}

fn repair(ctx: &Ctx, o: &mut String) {
    o.push_str(&format!(
        "<h1 class=\"screen-reader-text\">{}</h1>",
        __(ctx, "Database repair results")
    ));
    let mut optimize = ctx.req.query("repair") == Some("2");
    let mut okay = true;
    let mut problems: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();

    let mut tables = wpdb_tables_all(ctx);
    match apply_filters(ctx, "tables_to_repair", json!([]), &[]) {
        Value::Array(a) => tables.extend(a.iter().map(to_php_string)),
        Value::Object(m) => tables.extend(m.values().map(to_php_string)),
        Value::Null | Value::Bool(false) => {}
        v => tables.push(to_php_string(&v)),
    }

    for table in &tables {
        let check = table_op(ctx, "CHECK", table).unwrap_or_default();
        o.push_str("<p>");
        let code = format!("<code>{table}</code>");
        if check == "OK" {
            o.push_str(&sprintf(&__(ctx, "The %s table is okay."), &[&code]));
        } else {
            o.push_str(&sprintf(
                &__(ctx, "The %1$s table is not okay. It is reporting the following error: %2$s. WordPress will attempt to repair this table&hellip;"),
                &[&code, &format!("<code>{check}</code>")],
            ));
            let rep = table_op(ctx, "REPAIR", table).unwrap_or_default();
            o.push_str("<br />&nbsp;&nbsp;&nbsp;&nbsp;");
            if rep == "OK" {
                o.push_str(&sprintf(
                    &__(ctx, "Successfully repaired the %s table."),
                    &[&code],
                ));
            } else {
                o.push_str(&sprintf(
                    &__(ctx, "Failed to repair the %1$s table. Error: %2$s"),
                    &[&code, &format!("<code>{rep}</code>")],
                ));
                problems.insert(table.clone(), rep);
                okay = false;
            }
        }
        if okay && optimize {
            let analyze = table_op(ctx, "ANALYZE", table).unwrap_or_default();
            o.push_str("<br />&nbsp;&nbsp;&nbsp;&nbsp;");
            if analyze == "Table is already up to date" {
                o.push_str(&sprintf(
                    &__(ctx, "The %s table is already optimized."),
                    &[&code],
                ));
            } else {
                // PHP reuses $optimize for the OPTIMIZE result row (null when the query fails).
                let opt = table_op(ctx, "OPTIMIZE", table);
                optimize = opt.is_some();
                let opt = opt.unwrap_or_default();
                o.push_str("<br />&nbsp;&nbsp;&nbsp;&nbsp;");
                if opt == "OK" || opt == "Table is already up to date" {
                    o.push_str(&sprintf(
                        &__(ctx, "Successfully optimized the %s table."),
                        &[&code],
                    ));
                } else {
                    o.push_str(&sprintf(
                        &__(ctx, "Failed to optimize the %1$s table. Error: %2$s"),
                        &[&code, &format!("<code>{opt}</code>")],
                    ));
                }
            }
        }
        o.push_str("</p>");
    }

    if !problems.is_empty() {
        o.push_str(&sprintf(
            &format!(
                "<p>{}</p>",
                __(ctx, "Some database problems could not be repaired. Please copy-and-paste the following list of errors to the <a href=\"%s\">WordPress support forums</a> to get additional assistance.")
            ),
            &[&__(ctx, "https://wordpress.org/support/forum/how-to-and-troubleshooting")],
        ));
        let mut problem_output = String::new();
        for (table, problem) in &problems {
            problem_output.push_str(&format!("{table}: {problem}\n"));
        }
        o.push_str(&format!(
            "<p><textarea name=\"errors\" id=\"errors\" rows=\"20\" cols=\"60\">{}</textarea></p>",
            rf_formatting::esc_textarea(ctx, &problem_output)
        ));
    } else {
        o.push_str(&format!(
            "<p>{}</p><p><code>define('WP_ALLOW_REPAIR', true);</code></p>",
            __(ctx, "Repairs complete. Please remove the following line from wp-config.php to prevent this page from being used by unauthorized users.")
        ));
    }
}
