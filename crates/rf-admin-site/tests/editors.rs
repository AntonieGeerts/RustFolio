//! Differential tests: plugin-editor.php, theme-editor.php and the `edit-theme-plugin-file`
//! Ajax action, with and without `DISALLOW_FILE_EDIT`. No request here writes a file (every
//! save attempt fails validation first).

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use std::sync::Arc;

fn step(p: &Pair, r: &Req, what: &str) {
    let rs = rust(&p.rs, r);
    let Some(ph) = php(&p.php_db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

fn opt(app: &Arc<rf_core::App>, name: &str) -> String {
    sql_col(app, &format!("SELECT option_value FROM wp_options WHERE option_name = '{name}'")).into_iter().next().unwrap_or_default()
}

#[test]
fn file_editors() {
    let Some(p) = pair("rf_test_adminsite_editors", 1) else { return };
    if !php_available() {
        return;
    }
    let c = &p.cookies;
    let n = |a: &str| nonce(&p.rs, c, 1, a);
    let pe = "wp-admin/plugin-editor.php";
    let te = "wp-admin/theme-editor.php";
    let aj = "wp-admin/admin-ajax.php";
    let cases: Vec<(&str, Req)> = vec![
        ("pe-default", Req::get(pe, "", c)),
        ("pe-hello", Req::get(pe, "plugin=hello.php", c)),
        ("pe-readme", Req::get(pe, "file=akismet/readme.txt", c)),
        ("pe-subdir-file", Req::get(pe, "file=akismet/views/config.php", c)),
        ("pe-traversal", Req::get(pe, "file=../../wp-config.php", c)),
        ("pe-not-allowed", Req::get(pe, "plugin=akismet/akismet.php&file=akismet/nonexist.php", c)),
        ("pe-success-notice", Req::get(pe, "a=1&plugin=hello.php", c)),
        ("pe-post-bad-nonce", Req::post(pe, "", "file=hello.php&plugin=hello.php&newcontent=x<b>&nonce=bad", c)),
        ("pe-post-missing-content", Req::post(pe, "", "file=hello.php&plugin=hello.php&nonce=bad", c)),
        ("te-default", Req::get(te, "", c)),
        ("te-functions", Req::get(te, "file=functions.php&theme=twentytwentyfive", c)),
        ("te-inactive-json", Req::get(te, "theme=twentytwentyfour&file=theme.json", c)),
        ("te-template", Req::get(te, "file=templates/home.html&theme=twentytwentythree", c)),
        ("te-pattern", Req::get(te, "a=1&file=patterns/footer.php", c)),
        ("te-error", Req::get(te, "error=1", c)),
        ("te-no-theme", Req::get(te, "theme=nonexist", c)),
        ("te-not-allowed", Req::get(te, "file=nonexist.php", c)),
        ("te-post-bad-nonce", Req::post(te, "", "theme=twentytwentyfive&file=style.css&newcontent=x&nonce=bad", c)),
        ("aj-bad-nonce", Req::post(aj, "", "action=edit-theme-plugin-file&file=hello.php&plugin=hello.php&newcontent=x&nonce=bad", c)),
        ("aj-bad-file", Req::post(aj, "", "action=edit-theme-plugin-file&theme=twentytwentyfive&file=../x.php&newcontent=x&nonce=bad", c)),
        ("aj-missing", Req::post(aj, "", "action=edit-theme-plugin-file", c)),
        (
            "aj-disallowed-theme-file",
            Req::post(aj, "", &format!("action=edit-theme-plugin-file&theme=twentytwentyfive&file=nonexist.css&newcontent=x&nonce={}", n("edit-theme_twentytwentyfive_nonexist.css")), c),
        ),
        (
            "aj-missing-theme",
            Req::post(aj, "", &format!("action=edit-theme-plugin-file&theme=nope&file=style.css&newcontent=x&nonce={}", n("edit-theme_nope_style.css")), c),
        ),
    ];
    for (what, r) in cases {
        step(&p, &r, what);
    }
    assert_eq!(opt(&p.rs, "recently_edited"), opt(&p.ph, "recently_edited"), "recently_edited");
    // A logged-out visitor is sent to the login screen.
    let anon = indexmap::IndexMap::new();
    for s in [pe, te] {
        let r = Req::get(s, "", &anon);
        let (rs, ph) = (rust(&p.rs, &r), php(&p.php_db, &r).unwrap());
        assert_eq!((rs.status, rs.redirect), (ph.status, ph.redirect), "anon {s}");
    }
}

#[test]
fn file_editors_disallowed() {
    let db = "rf_test_adminsite_editors_off";
    let Some(app) = app_with_config(db, "define( 'DISALLOW_FILE_EDIT', true );", |_| {}) else { return };
    if !php_available() {
        return;
    }
    let c = login_cookies(&app, 1);
    let defs = r#"{"DISALLOW_FILE_EDIT":true}"#;
    let cases: Vec<(&str, Req)> = vec![
        ("pe", Req::get("wp-admin/plugin-editor.php", "", &c)),
        ("te", Req::get("wp-admin/theme-editor.php", "file=style.css", &c)),
        ("aj", Req::post("wp-admin/admin-ajax.php", "", "action=edit-theme-plugin-file&file=hello.php&plugin=hello.php&newcontent=x&nonce=bad", &c)),
        ("plugins", Req::get("wp-admin/plugins.php", "", &c)),
        ("themes", Req::get("wp-admin/themes.php", "", &c)),
    ];
    for (what, r) in cases {
        let ph = php_env(db, &r, &[("RF_DEFINES", defs)]).unwrap();
        let rs = rust(&app, &r);
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
        assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
    }
}
