//! Differential tests: plugin-install.php and theme-install.php (offline WordPress.org).

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

#[test]
fn install_screens() {
    let db = "rf_test_adminsite_install";
    let Some(app) = app(db) else { return };
    if !php_available() {
        return;
    }
    let c = login_cookies(&app, 1);
    let n = |a: &str| nonce(&app, &c, 1, a);
    let pi = "wp-admin/plugin-install.php";
    let ti = "wp-admin/theme-install.php";
    let cases: Vec<(&str, Req)> = vec![
        ("pi-featured", Req::get(pi, "", &c)),
        ("pi-search-term", Req::get(pi, "tab=search&s=foo", &c)),
        ("pi-search-author", Req::get(pi, "tab=search&s=bob&type=author", &c)),
        ("pi-search-tag", Req::get(pi, "tab=search&s=Social+Media&type=tag", &c)),
        ("pi-popular", Req::get(pi, "tab=popular", &c)),
        ("pi-recommended", Req::get(pi, "tab=recommended&paged=2", &c)),
        ("pi-favorites", Req::get(pi, "tab=favorites", &c)),
        ("pi-favorites-user", Req::get(pi, &format!("tab=favorites&user=bob&_wpnonce={}", n("save_wporg_username_1")), &c)),
        ("pi-favorites-saved", Req::get(pi, "tab=favorites", &c)),
        ("pi-upload", Req::get(pi, "tab=upload", &c)),
        ("pi-beta", Req::get(pi, "tab=beta", &c)),
        ("pi-unknown", Req::get(pi, "tab=nope", &c)),
        ("pi-info", Req::get(pi, "tab=plugin-information&plugin=akismet&section=changelog", &c)),
        ("pi-referer", Req::get(pi, "tab=search&s=x&_wp_http_referer=%2Fwp-admin%2F&paged=3", &c)),
        ("ti", Req::get(ti, "", &c)),
        ("ti-upload", Req::get(ti, "tab=upload", &c)),
        ("ti-favorites", Req::get(ti, &format!("browse=favorites&user=alice&_wpnonce={}", n("save_wporg_username_1")), &c)),
    ];
    for (what, r) in cases {
        let ph = php(db, &r).unwrap();
        let rs = rust(&app, &r);
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
        assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
    }
    // A subscriber may not install.
    let anon = indexmap::IndexMap::new();
    for s in [pi, ti] {
        let r = Req::get(s, "", &anon);
        let (rs, ph) = (rust(&app, &r), php(db, &r).unwrap());
        assert_eq!((rs.status, rs.redirect), (ph.status, ph.redirect), "anon {s}");
    }
}
