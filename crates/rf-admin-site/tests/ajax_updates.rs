//! Differential tests: the update Ajax actions of `updates.js` (auto-update toggles, the
//! wporg username, theme queries, install / update / delete / activate, the plugin list
//! searches) on twin database copies. Only error and database-only paths run: nothing is
//! installed into or deleted from the shared wp-eval web root.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use rf_core::{Ctx, Request, json};
use std::sync::Arc;

fn step(p: &Pair, cookies: &indexmap::IndexMap<String, String>, body: &str, what: &str) {
    let r = Req::post("wp-admin/admin-ajax.php", "", body, cookies);
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status; rust {} / php {}", rs.body.chars().take(600).collect::<String>(), ph.body.chars().take(1500).collect::<String>());
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

fn opt(app: &Arc<rf_core::App>, name: &str) -> String {
    sql_col(app, &format!("SELECT option_value FROM wp_options WHERE option_name = '{name}'")).into_iter().next().unwrap_or_default()
}

fn same_opt(p: &Pair, name: &str) -> String {
    let (a, b) = (opt(&p.rs, name), opt(&p.ph, name));
    assert_eq!(a, b, "option {name}");
    a
}

/// Update offers for hello.php (downloadable package), akismet (PHP requirement not met),
/// twentytwentyfour (downloadable) and twentytwentythree (WP requirement not met).
fn seed(app: &Arc<rf_core::App>) {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let now = ctx.time();
    let mut plugins = json!({
        "last_checked": now,
        "checked": {"hello.php": "1.7.2", "akismet/akismet.php": "5.7.2"},
        "response": {
            "hello.php": {
                "id": "w.org/plugins/hello-dolly", "slug": "hello-dolly", "plugin": "hello.php", "new_version": "1.7.3",
                "url": "https://wordpress.org/plugins/hello-dolly/", "package": "https://downloads.wordpress.org/plugin/hello-dolly.1.7.3.zip",
                "icons": {}, "tested": "7.2", "requires_php": "5.6"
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
        "checked": {"twentytwentyfour": "1.3", "twentytwentythree": "1.7", "twentytwentyfive": "1.5"},
        "response": {
            "twentytwentyfour": {"theme": "twentytwentyfour", "new_version": "1.9", "url": "https://wordpress.org/themes/twentytwentyfour/", "package": "https://downloads.wordpress.org/theme/twentytwentyfour.1.9.zip", "requires": "6.4", "requires_php": "7.0"},
            "twentytwentythree": {"theme": "twentytwentythree", "new_version": "9.9", "url": "https://wordpress.org/themes/twentytwentythree/", "package": "", "requires": "99.0", "requires_php": "5.6"}
        },
        "no_update": {},
        "translations": []
    });
    rf_core::options::set_site_transient(&ctx, "update_themes", themes, 0).unwrap();
}

#[test]
fn ajax_update_actions() {
    let Some(p) = pair("rf_test_adminsite_ajaxup", 1) else { return };
    if !php_available() {
        return;
    }
    let c = p.cookies.clone();
    let n = nonce(&p.rs, &c, 1, "updates");
    let s = |what: &str, body: &str| step(&p, &c, &body.replace("NONCE", &n), what);

    // Auto-update toggles: validation, then enable / disable with key-preserving arrays.
    s("toggle-bad-nonce", "action=toggle-auto-updates&_ajax_nonce=bad&type=plugin&asset=hello.php&state=enable");
    s("toggle-no-item", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&state=enable");
    s("toggle-bad-state", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=hello.php&state=on");
    s("toggle-bad-type", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=core&asset=hello.php&state=enable");
    s("toggle-missing", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=nope.php&state=enable");
    s("toggle-enable-hello", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=hello.php&state=enable");
    s("toggle-enable-akismet", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=akismet%252Fakismet.php&state=enable");
    s("toggle-enable-again", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=hello.php&state=enable");
    s("toggle-disable-hello", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=hello.php&state=disable");
    let v = same_opt(&p, "auto_update_plugins");
    assert!(v.contains("i:1;s:19:\"akismet/akismet.php\""), "keys preserved: {v}");
    s("toggle-reenable-hello", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=hello.php&state=enable");
    same_opt(&p, "auto_update_plugins");
    s("toggle-theme-enable", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=theme&asset=twentytwentyfour&state=enable");
    s("toggle-theme-enable2", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=theme&asset=twentytwentythree&state=enable");
    s("toggle-theme-disable", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=theme&asset=twentytwentyfour&state=disable");
    same_opt(&p, "auto_update_themes");

    // The WordPress.org username.
    let un = nonce(&p.rs, &c, 1, "save_wporg_username_1");
    s("username-bad-nonce", "action=save-wporg-username&_ajax_nonce=bad&username=foo");
    s("username-empty", &format!("action=save-wporg-username&_ajax_nonce={un}&username="));
    s("username", &format!("action=save-wporg-username&_ajax_nonce={un}&username=some%20one"));
    s("username-same", &format!("action=save-wporg-username&_ajax_nonce={un}&username=some%20one"));
    let meta = |a: &Arc<rf_core::App>| sql_col(a, "SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = 'wporg_favorites'");
    assert_eq!(meta(&p.rs), meta(&p.ph), "wporg_favorites");

    // Directory queries fail offline.
    s("query-themes", "action=query-themes&request[browse]=popular&request[page]=1");
    s("query-themes-favorites", "action=query-themes&request[browse]=favorites");
    s("install-plugin-none", "action=install-plugin&_ajax_nonce=NONCE");
    s("install-plugin", "action=install-plugin&_ajax_nonce=NONCE&slug=Some-Plugin!");
    s("install-theme-none", "action=install-theme&_ajax_nonce=NONCE&slug=");
    s("install-theme", "action=install-theme&_ajax_nonce=NONCE&slug=foo");
    s("install-bad-nonce", "action=install-theme&_ajax_nonce=bad&slug=foo");

    // Updates without offers: already up to date.
    s("update-plugin-none", "action=update-plugin&_ajax_nonce=NONCE&slug=hello-dolly");
    s("update-plugin-invalid", "action=update-plugin&_ajax_nonce=NONCE&slug=x&plugin=..%2Fx.php");
    s("update-plugin-current", "action=update-plugin&_ajax_nonce=NONCE&slug=hello-dolly&plugin=hello.php");
    s("update-theme-none", "action=update-theme&_ajax_nonce=NONCE");
    s("update-theme-current", "action=update-theme&_ajax_nonce=NONCE&slug=twentytwentyfive");

    // With offers: the download fails, or the requirements are not met.
    seed(&p.rs);
    seed(&p.ph);
    s("update-plugin-download", "action=update-plugin&_ajax_nonce=NONCE&slug=hello-dolly&plugin=hello.php");
    s("update-plugin-requires-php", "action=update-plugin&_ajax_nonce=NONCE&slug=akismet&plugin=akismet%2Fakismet.php");
    s("update-theme-download", "action=update-theme&_ajax_nonce=NONCE&slug=twentytwentyfour");
    s("update-theme-requires", "action=update-theme&_ajax_nonce=NONCE&slug=twenty%3Ctwentythree");
    same_opt(&p, "auto_plugin_theme_update_emails");

    // Activation (database only), then deletes that stop before touching files.
    s("activate-none", "action=activate-plugin&_ajax_nonce=NONCE&slug=hello-dolly&plugin=hello.php");
    s("activate-missing", "action=activate-plugin&_ajax_nonce=NONCE&slug=nope&name=Nope&plugin=nope%2Fnope.php");
    s("activate-hello", "action=activate-plugin&_ajax_nonce=NONCE&slug=hello-dolly&name=Hello%20Dolly&plugin=hello.php");
    same_opt(&p, "active_plugins");
    s("activate-hello-again", "action=activate-plugin&_ajax_nonce=NONCE&slug=hello-dolly&name=Hello%20Dolly&plugin=hello.php");
    s("delete-plugin-none", "action=delete-plugin&_ajax_nonce=NONCE&plugin=hello.php");
    s("delete-plugin-invalid", "action=delete-plugin&_ajax_nonce=NONCE&slug=x&plugin=..%2Fx.php");
    s("delete-plugin-active", "action=delete-plugin&_ajax_nonce=NONCE&slug=hello-dolly&plugin=hello.php");
    s("delete-theme-none", "action=delete-theme&_ajax_nonce=NONCE");
    s("delete-theme-missing", "action=delete-theme&_ajax_nonce=NONCE&slug=no-such-theme");

    // The plugin list searches.
    s("search-plugins", "action=search-plugins&_ajax_nonce=NONCE&pagenow=plugins&plugin_status=all&s=hello");
    s("search-plugins-none", "action=search-plugins&_ajax_nonce=NONCE&pagenow=plugins&plugin_status=all&s=zzzz");
    s("search-plugins-nopagenow", "action=search-plugins&_ajax_nonce=NONCE&s=akismet");
    s("search-install", "action=search-install-plugins&_ajax_nonce=NONCE&pagenow=plugin-install&tab=search&type=term&s=seo");
    s("search-install-nopagenow", "action=search-install-plugins&_ajax_nonce=NONCE&s=seo");

    // An editor: no update, install or plugin capabilities.
    let ids = seed_users(&p.rs, 3);
    assert_eq!(ids, seed_users(&p.ph, 3));
    let editor = ids[2];
    let hash = sql_col(&p.rs, &format!("SELECT user_pass FROM wp_users WHERE ID = {editor}"));
    let ctx = Ctx::new(p.ph.clone(), Request::get("/"));
    ctx.db().query("UPDATE wp_users SET user_pass = ? WHERE ID = ?", (hash[0].clone(), editor)).expect("copy hash");
    let ec = login_cookies(&p.rs, editor);
    copy_sessions(&p.rs, &p.ph, editor);
    let en = nonce(&p.rs, &ec, editor, "updates");
    let e = |what: &str, body: &str| step(&p, &ec, &body.replace("NONCE", &en), what);
    e("ed-toggle", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=plugin&asset=hello.php&state=enable");
    e("ed-toggle-theme", "action=toggle-auto-updates&_ajax_nonce=NONCE&type=theme&asset=twentytwentyfour&state=enable");
    e("ed-username", "action=save-wporg-username&_ajax_nonce=x&username=foo");
    e("ed-query-themes", "action=query-themes&request[browse]=popular");
    e("ed-install-plugin", "action=install-plugin&_ajax_nonce=NONCE&slug=foo");
    e("ed-install-theme", "action=install-theme&_ajax_nonce=NONCE&slug=foo");
    e("ed-update-plugin", "action=update-plugin&_ajax_nonce=NONCE&slug=hello-dolly&plugin=hello.php");
    e("ed-update-theme", "action=update-theme&_ajax_nonce=NONCE&slug=twentytwentyfour");
    e("ed-delete-plugin", "action=delete-plugin&_ajax_nonce=NONCE&slug=hello-dolly&plugin=hello.php");
    e("ed-delete-theme", "action=delete-theme&_ajax_nonce=NONCE&slug=twentytwentyfour");
    e("ed-activate", "action=activate-plugin&_ajax_nonce=NONCE&slug=akismet&name=Akismet&plugin=akismet%2Fakismet.php");
    e("ed-search-plugins", "action=search-plugins&_ajax_nonce=NONCE&pagenow=plugins&s=a");
    e("ed-search-install", "action=search-install-plugins&_ajax_nonce=NONCE&pagenow=plugin-install&s=a");
}
