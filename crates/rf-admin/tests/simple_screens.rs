//! Differential tests: tools.php / privacy.php / freedoms.php for every role (admin menu,
//! admin bar and access checks per role) vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

fn compare(app: &std::sync::Arc<rf_core::App>, db: &str, r: &Req, what: &str) {
    let rs = rust(app, r);
    let Some(ph) = php(db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

#[test]
fn simple_screens_per_role() {
    let db = "rf_test_admin_simple";
    let Some(app) = app(db) else { return };
    seed_users(&app, 4);
    let role_user = |role: &str| -> u64 {
        sql_col(&app, &format!("SELECT user_id FROM wp_usermeta WHERE meta_key = 'wp_capabilities' AND meta_value LIKE '%\"{role}\"%' ORDER BY user_id LIMIT 1"))[0].parse().unwrap()
    };
    for role in ["administrator", "editor", "author", "contributor", "subscriber"] {
        let cookies = login_cookies(&app, role_user(role));
        for script in ["tools.php", "privacy.php", "freedoms.php", "contribute.php", "import.php"] {
            compare(&app, db, &Req::get(&format!("wp-admin/{script}"), "", &cookies), &format!("{script}-{role}"));
        }
    }
    let cookies = login_cookies(&app, 1);
    for q in ["wp-privacy-policy-guide=1", "page=export_personal_data"] {
        compare(&app, db, &Req::get("wp-admin/tools.php", q, &cookies), q);
    }
    compare(&app, db, &Req::get("wp-admin/freedoms.php", "privacy-notice=1", &cookies), "freedoms-redirect");
    compare(&app, db, &Req::get("wp-admin/admin.php", "", &cookies), "admin-php");
    for script in ["my-sites.php", "link-manager.php", "link-add.php", "link.php"] {
        compare(&app, db, &Req::get(&format!("wp-admin/{script}"), "", &cookies), script);
    }
    compare(&app, db, &Req::get("wp-admin/admin.php", "page=nope", &cookies), "admin-php-bad-page");
    compare(&app, db, &Req::get("wp-admin/moderation.php", "", &cookies), "moderation");
    compare(&app, db, &Req::get("wp-admin/credits.php", "", &cookies), "credits-no-api");
    let ctx = ctx_as(&app, 1);
    let credits = rf_core::json!({
        "groups": {
            "core-developers": {"name": "Project Leaders", "type": "titles", "shuffle": false, "data": {
                "matt": ["Matt Mullenweg", "0b6b1a0d5c5c0f3c7c1e1b1d2c2a1f1e0b6b1a0d5c5c0f3c7c1e1b1d2c2a1f1e", "matt", "Cofounder, Project Lead"],
                "jane": ["Jane <Doe>", "1111111111111111111111111111111111111111111111111111111111111111", "jane", ""]
            }},
            "contributing-developers": {"name": "Noteworthy Contributors", "type": "compact", "shuffle": false, "data": {
                "bob": ["Bob", "2222222222222222222222222222222222222222222222222222222222222222", "bob", "Release Lead"]
            }},
            "props": {"name": "Core Contributors to WordPress %s", "placeholders": ["7.1"], "type": "list", "shuffle": false, "data": {"u1": "User One", "u2": "User & Two", "u3": "User Three"}},
            "validators": {"name": "Translators", "type": "compact", "shuffle": false, "data": {"v1": ["Val One", "3333333333333333333333333333333333333333333333333333333333333333", "v1", ""]}},
            "translators": {"name": "", "type": "list", "shuffle": false, "data": {"t1": "Trans One", "t2": "Trans Two"}},
            "libraries": {"name": "External Libraries", "type": "libraries", "data": [["Backbone.js", "https://backbonejs.org/"], ["jQuery", "https://jquery.com/"]]}
        },
        "data": {"profiles": "https://profiles.wordpress.org/%s/", "version": "7.1"}
    });
    rf_core::options::set_site_transient(&ctx, "wordpress_credits_en_US", credits, 86400).unwrap();
    compare(&app, db, &Req::get("wp-admin/credits.php", "", &cookies), "credits-cached");
    for q in ["invalid=foo%3Cb%3E", "invalid=movabletype", "invalid=mt", "invalid=0"] {
        compare(&app, db, &Req::get("wp-admin/import.php", q, &cookies), &format!("import-{q}"));
    }
}

/// `register_importer()` entries are listed (sorted by name with the popular fallbacks) and
/// run through `admin.php?import=` (Rust only: the reference has no importer plugin).
#[test]
fn registered_importer_listed_and_dispatched() {
    let db = "rf_test_admin_importer";
    let Some(app) = app_with(db, |b| {
        b.hooks.add_action("admin_init", "test_importer", 10, |ctx: &rf_core::Ctx, _: &[rf_core::Value]| {
            rf_admin::import_screen::register_importer(
                ctx,
                "aardvark",
                "Aardvark",
                "Import from Aardvark.",
                std::sync::Arc::new(|ctx: &rf_core::Ctx| ctx.echo("<p>AARDVARK RUNNING</p>")),
            );
        });
    }) else {
        return;
    };
    let cookies = login_cookies(&app, 1);
    let rs = rust(&app, &Req::get("wp-admin/import.php", "", &cookies));
    assert_eq!(rs.status, 200);
    let first = rs.body.find("<span class='importer-title'>").map(|i| &rs.body[i..i + 80]).unwrap();
    assert!(first.contains("Aardvark"), "{first}");
    assert!(rs.body.contains("admin.php?import=aardvark\" aria-label=\"Run Aardvark\">Run Importer</a>"));
    let rs = rust(&app, &Req::get("wp-admin/admin.php", "import=aardvark", &cookies));
    assert_eq!(rs.status, 200);
    assert!(rs.body.contains("AARDVARK RUNNING"));
}
