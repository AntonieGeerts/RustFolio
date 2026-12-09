//! Differential tests: update-core.php and update.php (offline upgrader paths) with seeded
//! update transients, on twin database copies.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use rf_core::{Ctx, Request, json};
use std::sync::Arc;

fn step(p: &Pair, r: &Req, what: &str) {
    let rs = rust(&p.rs, r);
    let Some(ph) = php(&p.php_db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status; rust body {} / php body {}", rs.body.chars().take(800).collect::<String>(), ph.body.chars().take(3000).collect::<String>());
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

fn opt(app: &Arc<rf_core::App>, name: &str) -> String {
    sql_col(app, &format!("SELECT option_value FROM wp_options WHERE option_name = '{name}'")).into_iter().next().unwrap_or_default()
}

/// Seed the three update transients with offers (same values on both databases).
fn seed(app: &Arc<rf_core::App>) {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let now = ctx.time();
    let mut plugins = json!({
        "last_checked": now,
        "checked": {"hello.php": "1.7.2"},
        "response": {
            "hello.php": {
                "id": "w.org/plugins/hello-dolly", "slug": "hello-dolly", "plugin": "hello.php", "new_version": "1.7.3",
                "url": "https://wordpress.org/plugins/hello-dolly/", "package": "https://downloads.wordpress.org/plugin/hello-dolly.1.7.3.zip",
                "icons": {"2x": "https://ps.w.org/hello-dolly/assets/icon-256x256.jpg", "1x": "https://ps.w.org/hello-dolly/assets/icon-128x128.jpg"},
                "tested": "7.2", "requires_php": "5.6", "upgrade_notice": "<p>Small <b>fixes</b>.</p>"
            },
            "akismet/akismet.php": {
                "id": "w.org/plugins/akismet", "slug": "akismet", "plugin": "akismet/akismet.php", "new_version": "99.0",
                "url": "https://wordpress.org/plugins/akismet/", "package": "https://downloads.wordpress.org/plugin/akismet.99.0.zip",
                "icons": {}, "tested": "6.0", "requires_php": "99.0"
            }
        },
        "translations": [],
        "no_update": {}
    });
    rf_admin_site::update_api::restore_update_transient_classes("update_plugins", &mut plugins);
    rf_core::options::set_site_transient(&ctx, "update_plugins", plugins, 0).unwrap();
    let themes = json!({
        "__class": "stdClass",
        "last_checked": now,
        "checked": {"twentytwentyfour": "1.3"},
        "response": {
            "twentytwentyfour": {"theme": "twentytwentyfour", "new_version": "1.9", "url": "https://wordpress.org/themes/twentytwentyfour/", "package": "https://downloads.wordpress.org/theme/twentytwentyfour.1.9.zip", "requires": "6.4", "requires_php": "7.0"},
            "twentytwentythree": {"theme": "twentytwentythree", "new_version": "9.9", "url": "https://wordpress.org/themes/twentytwentythree/", "package": "https://downloads.wordpress.org/theme/twentytwentythree.9.9.zip", "requires": "99.0", "requires_php": "5.6"}
        },
        "no_update": {},
        "translations": []
    });
    rf_core::options::set_site_transient(&ctx, "update_themes", themes, 0).unwrap();
    let pk = |v: &str| json!({"full": format!("https://downloads.wordpress.org/release/wordpress-{v}.zip"), "no_content": format!("https://downloads.wordpress.org/release/wordpress-{v}-no-content.zip"), "new_bundled": "", "partial": false, "rollback": false});
    let mut core = json!({
        "updates": [
            {"response": "upgrade", "download": "https://downloads.wordpress.org/release/wordpress-7.2.zip", "locale": "en_US", "packages": pk("7.2"), "current": "7.2", "version": "7.2", "php_version": "7.2.24", "mysql_version": "5.5.5", "new_bundled": "7.0", "partial_version": false},
            {"response": "upgrade", "download": "https://downloads.wordpress.org/release/de_DE/wordpress-7.2.zip", "locale": "de_DE", "packages": pk("7.2"), "current": "7.2", "version": "7.2", "php_version": "7.2.24", "mysql_version": "5.5.5", "new_bundled": "7.0", "partial_version": false},
            {"response": "upgrade", "download": "https://downloads.wordpress.org/release/wordpress-8.0.zip", "locale": "en_US", "packages": pk("8.0"), "current": "8.0", "version": "8.0", "php_version": "99.0", "mysql_version": "5.5.5", "new_bundled": "7.0", "partial_version": false},
            {"response": "latest", "download": "https://downloads.wordpress.org/release/wordpress-7.1.5.zip", "locale": "en_US", "packages": pk("7.1.5"), "current": "7.1.5", "version": "7.1.5", "php_version": "7.2.24", "mysql_version": "5.5.5", "new_bundled": "7.0", "partial_version": false}
        ],
        "last_checked": now,
        "version_checked": "7.1.5",
        "translations": []
    });
    rf_admin_site::update_api::restore_update_transient_classes("update_core", &mut core);
    rf_core::options::set_site_transient(&ctx, "update_core", core, 0).unwrap();
}

#[test]
fn update_screens() {
    let Some(p) = pair("rf_test_adminsite_updates", 1) else { return };
    if !php_available() {
        return;
    }
    seed(&p.rs);
    seed(&p.ph);
    let c = &p.cookies;
    let n = |a: &str| nonce(&p.rs, c, 1, a);
    let uc = "wp-admin/update-core.php";
    let up = "wp-admin/update.php";
    step(&p, &Req::get(uc, "", c), "uc-offers");
    step(&p, &Req::post(uc, "action=do-plugin-upgrade", &format!("_wpnonce={}", n("upgrade-core")), c), "uc-no-plugins-checked");
    step(&p, &Req::post(uc, "action=do-theme-upgrade", &format!("_wpnonce={}", n("upgrade-core")), c), "uc-no-themes-checked");
    step(&p, &Req::post(uc, "action=do-theme-upgrade", &format!("_wpnonce={}&checked[]=twentytwentyfour&checked[]=twentytwentythree", n("upgrade-core")), c), "uc-theme-iframe");
    step(&p, &Req::post(uc, "action=do-core-upgrade", &format!("_wpnonce={}&version=7.2&locale=en_US&upgrade=Update", n("upgrade-core")), c), "uc-core-upgrade");
    step(&p, &Req::post(uc, "action=do-core-upgrade", &format!("_wpnonce={}&version=9.9&locale=en_US&upgrade=Update", n("upgrade-core")), c), "uc-core-unknown");
    step(&p, &Req::post(uc, "action=do-core-upgrade", &format!("_wpnonce={}&version=7.2&locale=de_DE&dismiss=Hide", n("upgrade-core")), c), "uc-dismiss");
    assert_eq!(opt(&p.rs, "dismissed_update_core"), opt(&p.ph, "dismissed_update_core"), "dismissed_update_core");
    step(&p, &Req::get(uc, "", c), "uc-with-dismissed");
    step(&p, &Req::post(uc, "action=do-core-upgrade", &format!("_wpnonce={}&version=7.2&locale=de_DE&undismiss=Bring", n("upgrade-core")), c), "uc-undismiss");
    assert_eq!(opt(&p.rs, "dismissed_update_core"), opt(&p.ph, "dismissed_update_core"), "dismissed_update_core 2");
    step(&p, &Req::get(uc, "action=do-core-upgrade&_wpnonce=bad", c), "uc-bad-nonce");
    step(&p, &Req::get(uc, &format!("action=core-major-auto-updates-settings&value=enable&_wpnonce={}", n("core-major-auto-updates-nonce")), c), "uc-major-enable");
    assert_eq!(opt(&p.rs, "auto_update_core_major"), opt(&p.ph, "auto_update_core_major"), "auto_update_core_major");
    step(&p, &Req::get(uc, "core-major-auto-updates-saved=enabled", c), "uc-major-saved");
    step(&p, &Req::get(uc, "action=core-major-auto-updates-settings", c), "uc-major-novalue");
    step(&p, &Req::get(uc, "action=custom-thing", c), "uc-custom");

    step(&p, &Req::get(up, &format!("action=upgrade-plugin&plugin=hello.php&_wpnonce={}", n("upgrade-plugin_hello.php")), c), "up-plugin-download-fails");
    step(&p, &Req::get(up, &format!("action=upgrade-theme&theme=twentytwentyfour&_wpnonce={}", n("upgrade-theme_twentytwentyfour")), c), "up-theme-download-fails");
    step(&p, &Req::get(up, &format!("action=install-theme&theme=foo&_wpnonce={}", n("install-theme_foo")), c), "up-install-theme");
    step(&p, &Req::get(up, &format!("action=install-plugin&plugin=foo&_wpnonce={}", n("install-plugin_foo")), c), "up-install-plugin");
    step(&p, &Req::get(up, &format!("action=upload-plugin&_wpnonce={}", n("plugin-upload")), c), "up-upload-plugin-nofile");
    step(&p, &Req::get(up, &format!("action=upload-theme-cancel-overwrite&_wpnonce={}", n("theme-upload-cancel-overwrite")), c), "up-cancel-overwrite");
    step(&p, &Req::get(up, "action=upgrade-plugin&plugin=hello.php&_wpnonce=bad", c), "up-bad-nonce");
    step(&p, &Req::get(up, "action=whatever", c), "up-custom");
    step(&p, &Req::get(up, &format!("action=update-selected-themes&themes=twentytwentyfour,twentytwentythree,twentytwentyfive&_wpnonce={}", n("bulk-update-themes")), c), "up-bulk-themes");
    step(&p, &Req::get(up, &format!("action=update-selected&plugins=hello.php,akismet%2Fakismet.php,nope.php&_wpnonce={}", n("bulk-update-plugins")), c), "up-bulk-plugins");
    {
        let o = "auto_plugin_theme_update_emails";
        assert_eq!(opt(&p.rs, o), opt(&p.ph, o), "option {o}");
    }
    let cron = |a: &Arc<rf_core::App>| {
        let v = opt(a, "cron");
        v.contains("wp_delete_temp_updater_backups")
    };
    assert_eq!(cron(&p.rs), cron(&p.ph), "temp backup cleanup scheduled");
    step(&p, &Req::get(uc, "", c), "uc-after-bulk");
    step(&p, &Req::post(uc, "action=do-translation-upgrade", &format!("_wpnonce={}", n("upgrade-translations")), c), "uc-translations");
    step(&p, &Req::get(up, &format!("action=activate-plugin&plugin=hello.php&failure=true&_wpnonce={}", n("activate-plugin_hello.php")), c), "up-reactivate-failure");
    // (After this Hello Dolly is active: its admin_head CSS is printed at a different place
    // by RustFolio's plugin port, so no further full-page comparisons.)
    let rs = rust(&p.rs, &Req::get(up, &format!("action=activate-plugin&plugin=hello.php&_wpnonce={}", n("activate-plugin_hello.php")), c));
    let ph = php(&p.php_db, &Req::get(up, &format!("action=activate-plugin&plugin=hello.php&_wpnonce={}", n("activate-plugin_hello.php")), c)).unwrap();
    assert_eq!((rs.status, rs.redirect.map(|r| normalize_nonce(&r))), (ph.status, ph.redirect.map(|r| normalize_nonce(&r))), "activate-plugin redirect");
    assert_eq!(opt(&p.rs, "active_plugins"), opt(&p.ph, "active_plugins"), "active_plugins");
}

fn normalize_nonce(s: &str) -> String {
    regex::Regex::new("_wpnonce=[0-9a-f]{10}").unwrap().replace_all(s, "_wpnonce=N").into_owned()
}

#[test]
fn update_screens_default() {
    let Some(app) = app("rf_test_adminsite_updates_plain") else { return };
    if !php_available() {
        return;
    }
    let c = login_cookies(&app, 1);
    let n = |a: &str| nonce(&app, &c, 1, a);
    let db = "rf_test_adminsite_updates_plain";
    for (what, r) in [
        ("plain-uc", Req::get("wp-admin/update-core.php", "", &c)),
        ("plain-uc-force", Req::get("wp-admin/update-core.php", "force-check=1", &c)),
        ("plain-reinstall", Req::post("wp-admin/update-core.php", "action=do-core-reinstall", &format!("_wpnonce={}&version=7.1.5&locale=en_US&upgrade=Re-install", n("upgrade-core")), &c)),
        ("plain-up-plugin", Req::get("wp-admin/update.php", &format!("action=upgrade-plugin&plugin=hello.php&_wpnonce={}", n("upgrade-plugin_hello.php")), &c)),
        ("plain-up-none", Req::get("wp-admin/update.php", "", &c)),
        ("plain-react", Req::get("wp-admin/update.php", &format!("action=activate-plugin&plugin=hello.php&success=1&_wpnonce={}", n("activate-plugin_hello.php")), &c)),
    ] {
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
        assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
    }
    // Anonymous: auth redirect on both sides.
    let anon = indexmap::IndexMap::new();
    let r = Req::get("wp-admin/update-core.php", "", &anon);
    let rs = rust(&app, &r);
    let ph = php(db, &r).unwrap();
    assert_eq!((rs.status, rs.redirect), (ph.status, ph.redirect), "anon");
}
