//! Differential tests: plugins.php actions (activate/deactivate Hello Dolly, bulk actions,
//! delete confirmation, recently active, auto-update toggles) on twin database copies.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

fn norm(s: &str) -> String {
    // Hello Dolly prints a random lyric.
    let re = regex::Regex::new(r#"<p id="dolly"><span class="screen-reader-text">Quote from Hello Dolly song, by Jerry Herman: </span><span dir="ltr"[^>]*>[^<]*</span></p>"#).unwrap();
    let s = re.replace_all(s, "<p id=\"dolly\">LYRIC</p>");
    // Hello Dolly's `admin_head` CSS: PHP prints it before admin-filters.php's head
    // callbacks (plugins load before admin.php); RustFolio boots plugin hooks after the
    // crates (an rf-install/integration ordering issue, not this crate's).
    let css = regex::Regex::new(r"(?s)\n\t<style type='text/css'>\n\t#dolly \{.*?</style>\n\t").unwrap();
    if std::env::var("RF_RAW").is_ok() {
        return s.into_owned();
    }
    normalize(&css.replace_all(&s, ""))
}

fn step(p: &Pair, r: &Req, what: &str) {
    let rs = rust(&p.rs, r);
    let Some(ph) = php(&p.php_db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status; rust body {}", rs.body.chars().take(800).collect::<String>());
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

fn opt(app: &std::sync::Arc<rf_core::App>, name: &str) -> String {
    sql_col(app, &format!("SELECT option_value FROM wp_options WHERE option_name = '{name}'")).into_iter().next().unwrap_or_default()
}

#[test]
fn plugin_actions() {
    let Some(p) = pair("rf_test_adminsite_plugact", 1) else { return };
    if !php_available() {
        return;
    }
    let c = &p.cookies;
    let n = |a: &str| nonce(&p.rs, c, 1, a);
    step(&p, &Req::get("wp-admin/plugins.php", &format!("action=activate&plugin=hello.php&plugin_status=all&paged=1&s&_wpnonce={}", n("activate-plugin_hello.php")), c), "activate");
    assert_eq!(opt(&p.rs, "active_plugins"), opt(&p.ph, "active_plugins"));
    step(&p, &Req::get("wp-admin/plugins.php", "activate=true&plugin_status=all&paged=1&s=", c), "after-activate");
    step(&p, &Req::get("wp-admin/plugins.php", "plugin_status=active", c), "active-view");
    step(&p, &Req::get("wp-admin/plugins.php", &format!("action=deactivate&plugin=hello.php&plugin_status=all&paged=1&s&_wpnonce={}", n("deactivate-plugin_hello.php")), c), "deactivate");
    assert_eq!(opt(&p.rs, "active_plugins"), opt(&p.ph, "active_plugins"));
    step(&p, &Req::get("wp-admin/plugins.php", "deactivate=true&plugin_status=all&paged=1&s=", c), "after-deactivate");
    step(&p, &Req::get("wp-admin/plugins.php", "plugin_status=recently_activated", c), "recent-view");
    let bulk = n("bulk-plugins");
    step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&action=activate-selected&checked%5B%5D=hello.php&plugin_status=all&paged=1"), c), "bulk-activate");
    assert_eq!(opt(&p.rs, "active_plugins"), opt(&p.ph, "active_plugins"));
    step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&action=deactivate-selected&checked%5B%5D=hello.php&plugin_status=all&paged=1"), c), "bulk-deactivate");
    assert_eq!(opt(&p.rs, "active_plugins"), opt(&p.ph, "active_plugins"));
    step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&clear-recent-list=1&plugin_status=recently_activated&paged=1"), c), "clear-recent");
    // Delete confirmation screen only (never delete the shared plugin files).
    step(&p, &Req::get("wp-admin/plugins.php", &format!("action=delete-selected&checked%5B0%5D=akismet%2Fakismet.php&plugin_status=all&paged=1&s&_wpnonce={bulk}"), c), "delete-confirm");
    step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&action=delete-selected&checked%5B%5D=hello.php&checked%5B%5D=akismet%2Fakismet.php"), c), "delete-confirm-multi");
    step(&p, &Req::get("wp-admin/plugins.php", "action=activate&plugin=hello.php&_wpnonce=bad", c), "bad-nonce");
    step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&action=update-selected&checked%5B%5D=hello.php"), c), "update-selected");
    step(&p, &Req::get("wp-admin/plugins.php", "error=true&plugin=hello.php", c), "error-notice");
    // `resume_plugin()` redirects first, then fails outside recovery mode.
    step(&p, &Req::get("wp-admin/plugins.php", &format!("action=resume&plugin=hello.php&plugin_status=all&paged=1&s&_wpnonce={}", n("resume-plugin_hello.php")), c), "resume");
    step(&p, &Req::get("wp-admin/plugins.php", "action=resume&plugin=hello.php&_wpnonce=bad", c), "resume-bad-nonce");
    step(&p, &Req::get("wp-admin/plugins.php", "action=clear-recent-list&plugin_status=recently_activated", c), "clear-recent-get");
    step(&p, &Req::get("wp-admin/plugins.php", &format!("action=error_scrape&plugin=hello.php&_wpnonce={}", n("plugin-activation-error_hello.php")), c), "error-scrape");
    step(&p, &Req::get("wp-admin/plugins.php", &format!("action=error_scrape&plugin=nope.php&_wpnonce={}", n("plugin-activation-error_nope.php")), c), "error-scrape-invalid");
    for (what, action) in [("bulk-enable-auto", "enable-auto-update-selected"), ("bulk-disable-auto", "disable-auto-update-selected")] {
        step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&action={action}&checked%5B%5D=hello.php&checked%5B%5D=akismet%2Fakismet.php&plugin_status=all&paged=1"), c), what);
        assert_eq!(opt(&p.rs, "auto_update_plugins"), opt(&p.ph, "auto_update_plugins"), "{what}: auto_update_plugins");
    }
    step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&action=activate-selected&plugin_status=all&paged=1"), c), "bulk-activate-none");
    step(&p, &Req::post("wp-admin/plugins.php", "", &format!("_wpnonce={bulk}&action=custom-bulk&checked%5B%5D=hello.php"), c).with_referer("http://127.0.0.1:8081/wp-admin/plugins.php?plugin_status=all"), "bulk-custom");
    step(&p, &Req::get("wp-admin/plugins.php", "plugin_status=search&s=akismet&paged=1", c), "search-status");
    step(&p, &Req::get("wp-admin/plugins.php", "error=true&charsout=12&plugin=hello.php", c), "charsout-notice");
}

/// Roadmap quick win 12: an active plugin whose files are not in RustFolio's plugins
/// directory (a PHP plugin of a site sharing the database) is left active outside parity
/// mode; in parity mode (WordPress behaviour) opening plugins.php deactivates it.
#[test]
fn foreign_active_plugins_are_kept() {
    let missing = "a:2:{i:0;s:27:\"missing-php-plugin/main.php\";i:1;s:9:\"hello.php\";}";
    let active = |app: &std::sync::Arc<rf_core::App>| sql_col(app, "SELECT option_value FROM wp_options WHERE option_name = 'active_plugins'");
    let seed = |app: &std::sync::Arc<rf_core::App>| {
        let ctx = rf_core::Ctx::new(app.clone(), rf_core::Request::get("/"));
        ctx.db()
            .query("UPDATE wp_options SET option_value = ? WHERE option_name = 'active_plugins'", (missing.to_string(),))
            .unwrap();
    };
    // RustFolio behaviour (parity off).
    let Some(rf_app) = app_with_config("rf_test_site_foreign_plugins", "define( 'RUSTFOLIO_PARITY', false );", |_| {}) else { return };
    seed(&rf_app);
    let cookies = login_cookies(&rf_app, 1);
    let out = rust(&rf_app, &Req::get("wp-admin/plugins.php", "", &cookies));
    assert_eq!(out.status, 200);
    assert_eq!(active(&rf_app), vec![missing.to_string()], "nothing deactivated");
    assert!(out.body.contains("RustFolio left them active"), "warning notice");
    assert!(out.body.contains("<code>missing-php-plugin/main.php</code>"));
    assert!(!out.body.contains("has been deactivated due to an error"));
    // Parity mode: WordPress deactivates the missing plugin.
    let Some(app) = app("rf_test_site_foreign_plugins_parity") else { return };
    seed(&app);
    let cookies = login_cookies(&app, 1);
    let out = rust(&app, &Req::get("wp-admin/plugins.php", "", &cookies));
    assert!(out.body.contains("has been deactivated due to an error"));
    assert!(!out.body.contains("RustFolio left them active"));
    let now = active(&app).join("");
    assert!(!now.contains("missing-php-plugin") && now.contains("hello.php"), "{now}");
}
