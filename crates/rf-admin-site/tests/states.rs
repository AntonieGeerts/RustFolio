//! Differential tests: the read-only screens under other site states — another active
//! theme, pretty permalinks, update offers with auto-updates and recently active plugins
//! (plugin update rows, `plugin_status` views), lower roles and logged-out visitors — plus
//! the plugin / theme information tabs (offline `WP_Error` die pages).
//!
//! Normalized: nonces/timestamps ([`normalize`]), the Customizer's random changeset UUID
//! and server dates, the Info tab's clock values, and rf-media's AVIF flag (see the
//! customize test).

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use indexmap::IndexMap;
use rf_core::{Ctx, Request, json};
use std::sync::Arc;

fn norm(s: &str) -> String {
    let mut s = normalize(s).replace("\"avif_upload_error\":true,", "");
    let rules: &[(&str, &str)] = &[
        (r#""uuid":"[0-9a-f-]{36}""#, r#""uuid":"UUID""#),
        (r#""(publishDate|initialServerDate)":"\d{4}-\d\d-\d\d \d\d:\d\d:\d\d""#, r#""$1":"DATE""#),
        (r#""initialServerTimestamp":\d+"#, r#""initialServerTimestamp":TS"#),
        (r#"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\+00:00"#, "ISO"),
        (r#"\w+day, \d\d-\w+-\d\d \d\d:\d\d:\d\d UTC"#, "UTC"),
        // The autoloaded `cron` option grows with the events the earlier requests of the
        // run scheduled (see tests/site_health.rs).
        (r#"autoloaded options \(size: [0-9.]+ [KMGT]?B\)"#, "autoloaded options (size: N)"),
    ];
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

fn compare(app: &Arc<rf_core::App>, db: &str, r: &Req, what: &str) {
    let rs = rust(app, r);
    let Some(ph) = php(db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status (rust body: {})", rs.body.chars().take(600).collect::<String>());
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

fn set(app: &Arc<rf_core::App>, name: &str, v: rf_core::Value) {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    rf_core::options::update_option(&ctx, name, v, None).unwrap();
}

fn run(app: &Arc<rf_core::App>, db: &str, cookies: &IndexMap<String, String>, label: &str, cases: &[(&str, &str)]) {
    for (script, q) in cases {
        compare(app, db, &Req::get(&format!("wp-admin/{script}"), q, cookies), &format!("{label}-{script}?{q}"));
    }
}

const SCREENS: &[(&str, &str)] = &[
    ("themes.php", ""),
    ("themes.php", "theme=twentytwentyfour"),
    ("plugins.php", ""),
    ("theme-editor.php", ""),
    ("theme-editor.php", "file=theme.json"),
    ("site-health.php", ""),
    ("site-health.php", "tab=debug"),
    ("customize.php", ""),
    ("customize.php", "theme=twentytwentyfive"),
    ("update-core.php", ""),
];

#[test]
fn other_active_theme() {
    let db = "rf_test_adminsite_st_theme";
    let Some(app) = app(db) else { return };
    set(&app, "stylesheet", json!("twentytwentythree"));
    set(&app, "template", json!("twentytwentythree"));
    let c = login_cookies(&app, 1);
    run(&app, db, &c, "tt3", SCREENS);
}

#[test]
fn pretty_permalinks() {
    let db = "rf_test_adminsite_st_pretty";
    let Some(app) = app(db) else { return };
    set(&app, "permalink_structure", json!("/%postname%/"));
    let c = login_cookies(&app, 1);
    run(&app, db, &c, "pretty", SCREENS);
}

/// Update offers (see the updates test), auto-updates on, recently active plugins.
fn seed_offers(app: &Arc<rf_core::App>) {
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
                "url": "https://wordpress.org/plugins/akismet/", "package": "", "icons": {}, "tested": "6.0", "requires_php": "99.0"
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
    rf_core::options::update_option(&ctx, "auto_update_plugins", json!(["hello.php"]), None).unwrap();
    rf_core::options::update_option(&ctx, "auto_update_themes", json!(["twentytwentyfour"]), None).unwrap();
    rf_core::options::update_option(&ctx, "recently_activated", json!({"hello.php": now - 60, "akismet/akismet.php": now - 8 * 86400}), None).unwrap();
}

#[test]
fn update_offers() {
    let db = "rf_test_adminsite_st_offers";
    let Some(app) = app(db) else { return };
    seed_offers(&app);
    let c = login_cookies(&app, 1);
    run(
        &app,
        db,
        &c,
        "offers",
        &[
            ("plugins.php", ""),
            ("plugins.php", "plugin_status=upgrade"),
            ("plugins.php", "plugin_status=auto-update-enabled"),
            ("plugins.php", "plugin_status=auto-update-disabled"),
            ("plugins.php", "plugin_status=recently_activated"),
            ("plugins.php", "plugin_status=inactive&s=dolly"),
            ("themes.php", ""),
            ("themes.php", "theme=twentytwentythree"),
            ("site-health.php", ""),
            ("update-core.php", ""),
        ],
    );
}

#[test]
fn info_tabs_and_roles() {
    let db = "rf_test_adminsite_st_roles";
    let Some(app) = app(db) else { return };
    let c = login_cookies(&app, 1);
    run(
        &app,
        db,
        &c,
        "admin",
        &[
            ("plugin-install.php", "tab=plugin-information&plugin=akismet"),
            ("plugin-install.php", "tab=plugin-information"),
            ("theme-install.php", "tab=theme-information&theme=foo"),
            ("theme-install.php", "tab=theme-information"),
            ("plugins.php", "plugin_status=nope"),
            ("plugins.php", "orderby=name&order=desc"),
            ("themes.php", "search=xyz"),
        ],
    );
    let all: &[(&str, &str)] = &[
        ("about.php", ""),
        ("themes.php", ""),
        ("theme-install.php", ""),
        ("plugins.php", ""),
        ("plugin-install.php", ""),
        ("plugin-editor.php", ""),
        ("theme-editor.php", ""),
        ("update-core.php", ""),
        ("update.php", "action=upgrade-plugin&plugin=hello.php"),
        ("site-health.php", ""),
        ("site-editor.php", ""),
        ("customize.php", ""),
        ("customize.php", "theme=twentytwentyfour"),
        ("export-personal-data.php", ""),
        ("erase-personal-data.php", ""),
    ];
    run(&app, db, &IndexMap::new(), "anon", all);
    // Subscriber, author, editor: same password hash and session on the shared database.
    let ids = seed_users(&app, 4);
    for (label, id) in [("subscriber", ids[0]), ("author", ids[1]), ("editor", ids[2])] {
        let uc = login_cookies(&app, id);
        run(&app, db, &uc, label, all);
    }
}

/// `deactivated_plugins_notice()`: shown once (then the option is emptied), never on
/// plugins.php.
#[test]
fn deactivated_plugins_notice() {
    let Some(p) = pair("rf_test_adminsite_st_deact", 1) else { return };
    if !php_available() {
        return;
    }
    let v = json!({
        "hello.php": {"plugin": "hello.php", "plugin_name": "Hello Dolly", "version_deactivated": "1.0", "version_compatible": "1.7"},
        "akismet/akismet.php": {"plugin": "akismet/akismet.php", "plugin_name": "Akismet <b>x</b>", "version_deactivated": "", "version_compatible": "6.0"}
    });
    set(&p.rs, "wp_force_deactivated_plugins", v.clone());
    set(&p.ph, "wp_force_deactivated_plugins", v);
    let opt = |a: &Arc<rf_core::App>| sql_col(a, "SELECT option_value FROM wp_options WHERE option_name = 'wp_force_deactivated_plugins'");
    for (what, script) in [("deact-plugins", "plugins.php"), ("deact-themes", "themes.php"), ("deact-themes-again", "themes.php")] {
        let r = Req::get(&format!("wp-admin/{script}"), "", &p.cookies);
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).unwrap();
        assert_eq!((rs.status, &rs.redirect), (ph.status, &ph.redirect), "{what}");
        assert_same(what, &norm(&rs.body), &norm(&ph.body));
        assert_eq!(opt(&p.rs), opt(&p.ph), "{what}: option");
        assert_eq!(rs.body.contains("plugin deactivated during WordPress upgrade."), what == "deact-themes", "{what}: notice shown");
    }
}

/// wp-config.php constants: `DISALLOW_FILE_MODS` (no install/update/edit capabilities),
/// `WP_AUTO_UPDATE_CORE`, `WP_POST_REVISIONS`, `WP_ENVIRONMENT_TYPE`.
#[test]
fn config_constants() {
    for (n, (config, defines)) in [
        ("define( 'DISALLOW_FILE_MODS', true );", r#"{"DISALLOW_FILE_MODS":true}"#),
        ("define( 'WP_AUTO_UPDATE_CORE', 'minor' ); define( 'WP_POST_REVISIONS', 3 ); define( 'WP_ENVIRONMENT_TYPE', 'staging' );", r#"{"WP_AUTO_UPDATE_CORE":"minor","WP_POST_REVISIONS":3,"WP_ENVIRONMENT_TYPE":"staging"}"#),
    ]
    .into_iter()
    .enumerate()
    {
        let db = format!("rf_test_adminsite_st_const{n}");
        let Some(app) = app_with_config(&db, config, |_| {}) else { return };
        let c = login_cookies(&app, 1);
        for (script, q) in [
            ("site-health.php", ""),
            ("site-health.php", "tab=debug"),
            ("plugins.php", ""),
            ("themes.php", ""),
            ("update-core.php", ""),
            ("plugin-install.php", ""),
            ("theme-install.php", ""),
            ("plugin-editor.php", ""),
            ("customize.php", ""),
        ] {
            let r = Req::get(&format!("wp-admin/{script}"), q, &c);
            let what = format!("const{n}-{script}?{q}");
            let rs = rust(&app, &r);
            let Some(ph) = php_env(&db, &r, &[("RF_DEFINES", defines)]) else { return };
            assert_eq!(rs.status, ph.status, "{what}: status");
            assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
            assert_same(&what, &norm(&rs.body), &norm(&ph.body));
        }
    }
}
