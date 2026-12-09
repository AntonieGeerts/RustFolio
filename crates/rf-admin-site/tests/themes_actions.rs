//! Differential tests: themes.php actions (activate, resume, delete, auto-update toggles)
//! on twin database copies.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

fn step(p: &Pair, r: &Req, what: &str) {
    let rs = rust(&p.rs, r);
    let Some(ph) = php(&p.php_db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status; rust body {} / php body {}", rs.body.chars().take(800).collect::<String>(), ph.body.chars().take(3000).collect::<String>());
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

fn opt(app: &std::sync::Arc<rf_core::App>, name: &str) -> String {
    sql_col(app, &format!("SELECT option_value FROM wp_options WHERE option_name = '{name}'")).into_iter().next().unwrap_or_default()
}

#[test]
fn theme_actions() {
    let Some(p) = pair("rf_test_adminsite_themeact", 1) else { return };
    if !php_available() {
        return;
    }
    let c = &p.cookies;
    let n = |a: &str| nonce(&p.rs, c, 1, a);
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=activate&stylesheet=twentytwentyfour&_wpnonce={}", n("switch-theme_twentytwentyfour")), c), "activate");
    for o in ["stylesheet", "template", "current_theme", "theme_switched"] {
        assert_eq!(opt(&p.rs, o), opt(&p.ph, o), "option {o}");
    }
    step(&p, &Req::get("wp-admin/themes.php", "activated=true", c), "after-activate");
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=activate&stylesheet=twentytwentyfive&_wpnonce={}", n("switch-theme_twentytwentyfive")), c), "activate-back");
    for o in ["stylesheet", "template", "current_theme"] {
        assert_eq!(opt(&p.rs, o), opt(&p.ph, o), "option {o}");
    }
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=activate&stylesheet=nope&_wpnonce={}", n("switch-theme_nope")), c), "activate-missing");
    step(&p, &Req::get("wp-admin/themes.php", "action=activate&stylesheet=twentytwentyfour&_wpnonce=bad", c), "bad-nonce");
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=delete&stylesheet=nope&_wpnonce={}", n("delete-theme_nope")), c), "delete-missing");
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=resume&stylesheet=twentytwentyfour&_wpnonce={}", n("resume-theme_twentytwentyfour")), c), "resume");
    // The active theme: `resume_theme()` redirects first, then fails outside recovery mode.
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=resume&stylesheet=twentytwentyfive&_wpnonce={}", n("resume-theme_twentytwentyfive")), c), "resume-active");
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=enable-auto-update&stylesheet=twentytwentyfour&_wpnonce={}", n("updates")), c), "enable-auto-update");
    step(&p, &Req::get("wp-admin/themes.php", &format!("action=disable-auto-update&stylesheet=twentytwentyfour&_wpnonce={}", n("updates")), c), "disable-auto-update");
}
