//! Differential tests: read-only GET screens as admin (and logged out) vs PHP.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

pub fn compare(app: &std::sync::Arc<rf_core::App>, db: &str, r: &Req, what: &str) {
    let rs = rust(app, r);
    let Some(ph) = php(db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status (rust body: {})", rs.body.chars().take(600).collect::<String>());
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

fn screen_test(db: &str, script: &str, queries: &[&str]) {
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, 1);
    for q in queries {
        compare(&app, db, &Req::get(&format!("wp-admin/{script}"), q, &cookies), &format!("{script}?{q}"));
    }
    compare(&app, db, &Req::get(&format!("wp-admin/{script}"), "", &Default::default()), &format!("{script}-anon"));
}

#[test]
fn about() {
    screen_test("rf_test_adminsite_about", "about.php", &["", "updated=1"]);
}

#[test]
fn plugins_list() {
    screen_test("rf_test_adminsite_plugins", "plugins.php", &["", "plugin_status=inactive", "plugin_status=active", "s=dolly", "s=nomatch", "plugin_status=mustuse", "activate=true"]);
}

#[test]
fn themes() {
    screen_test("rf_test_adminsite_themes", "themes.php", &["", "activated=true", "deleted=true", "delete-active-child=true", "error=resuming", "search=twenty", "broken=1"]);
}
