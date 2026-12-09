//! Differential tests: site-health.php (Status and Info tabs, notices, custom tabs, the
//! HTTPS update action), the Site Health Ajax actions, and the 403 for users without
//! `view_site_health_checks`.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

/// [`normalize`] plus the values that depend on the wall clock or the free disk space.
fn norm(s: &str) -> String {
    let mut s = normalize(s);
    let rules: &[(&str, &str)] = &[
        // WP_Debug_Data server time fields (table rows and the clipboard text).
        (r#"(<th scope="row">Current (?:UTC |Server )?time</th><td>)[^<]*"#, "${1}T"),
        (r#"((?:current|utc-time|server-time): )[^&\n]*"#, "${1}T"),
        // The autoloaded `cron` option: wp-admin/admin.php schedules `wp_scheduled_delete` &
        // co. on the PHP side only (rf-admin's bootstrap does not).
        (r#"autoloaded options \(size: [0-9.]+ [KMGT]?B\)"#, "autoloaded options (size: N)"),
        // The twin databases (Database name in the Info tab).
        (r#"rf_test_adminsite_health_(?:rs|php)"#, "DB"),
        // disk_free_space() of wp-content.
        (r#"[0-9.]+ [KMGT]?B available disk space"#, "N available disk space"),
    ];
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

fn step(p: &Pair, cookies: &indexmap::IndexMap<String, String>, r: Req, what: &str) {
    let r = Req { cookies: cookies.clone(), ..r };
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

fn transient(p: &Pair, side: &std::sync::Arc<rf_core::App>) -> Vec<String> {
    let _ = p;
    sql_col(side, "SELECT option_value FROM wp_options WHERE option_name = '_transient_health-check-site-status-result'")
}

#[test]
fn site_health_screens() {
    let Some(p) = pair("rf_test_adminsite_health", 1) else { return };
    if !php_available() {
        return;
    }
    let c = p.cookies.clone();
    let n = |a: &str| nonce(&p.rs, &c, 1, a);
    let sh = "wp-admin/site-health.php";
    let aj = "wp-admin/admin-ajax.php";
    let cases: Vec<(&str, Req)> = vec![
        ("sh-status", Req::get(sh, "", &c)),
        ("sh-info", Req::get(sh, "tab=debug", &c)),
        ("sh-https-updated", Req::get(sh, "https_updated=1", &c)),
        ("sh-https-not-updated", Req::get(sh, "https_updated=0", &c)),
        ("sh-custom-tab", Req::get(sh, "tab=custom", &c)),
        ("sh-version-check-test", Req::get(sh, "health-check-test-wp_version_check=1", &c)),
        ("sh-update-https-bad-nonce", Req::get(sh, "action=update_https&_wpnonce=bad", &c)),
        ("sh-update-https", Req::get(sh, &format!("action=update_https&_wpnonce={}", n("wp_update_https")), &c)),
        ("aj-result-bad-nonce", Req::post(aj, "", "action=health-check-site-status-result&_ajax_nonce=bad&counts[good]=1", &c)),
        ("aj-dotorg-bad-nonce", Req::post(aj, "", "action=health-check-dotorg-communication&_ajax_nonce=bad", &c)),
        ("aj-dotorg", Req::post(aj, "", &format!("action=health-check-dotorg-communication&_ajax_nonce={}", n("health-check-site-status")), &c)),
        ("aj-background", Req::post(aj, "", &format!("action=health-check-background-updates&_ajax_nonce={}", n("health-check-site-status")), &c)),
        ("aj-loopback-bad-nonce", Req::post(aj, "", "action=health-check-loopback-requests&_ajax_nonce=bad", &c)),
        ("aj-sizes-bad-nonce", Req::post(aj, "", "action=health-check-get-sizes&_ajax_nonce=bad", &c)),
    ];
    for (what, r) in cases {
        step(&p, &c, r, what);
    }

    // The issue counts are stored and then shown in the localized `SiteHealth` data.
    let body = format!(
        "action=health-check-site-status-result&_ajax_nonce={}&counts[good]=12&counts[recommended]=3&counts[critical]=1",
        n("health-check-site-status-result")
    );
    step(&p, &c, Req::post(aj, "", &body, &c), "aj-result");
    assert_eq!(transient(&p, &p.rs), transient(&p, &p.ph), "stored counts");
    assert_eq!(transient(&p, &p.rs), vec![r#"{"good":"12","recommended":"3","critical":"1"}"#.to_string()]);
    step(&p, &c, Req::get(sh, "", &c), "sh-status-with-counts");

    // Logged out: the login redirect.
    let anon = indexmap::IndexMap::new();
    step(&p, &anon, Req::get(sh, "", &anon), "sh-anon");

    // Without `view_site_health_checks` (an editor): the 403 screen and the Ajax error.
    let ids = seed_users(&p.rs, 3);
    let ids_ph = seed_users(&p.ph, 3);
    assert_eq!(ids, ids_ph);
    let editor = ids[2];
    // Same password hash on both sides (the auth cookie carries a fragment of it).
    let hash = sql_col(&p.rs, &format!("SELECT user_pass FROM wp_users WHERE ID = {editor}"));
    let ctx = rf_core::Ctx::new(p.ph.clone(), rf_core::Request::get("/"));
    ctx.db().query("UPDATE wp_users SET user_pass = ? WHERE ID = ?", (hash[0].clone(), editor)).expect("copy hash");
    let ec = login_cookies(&p.rs, editor);
    copy_sessions(&p.rs, &p.ph, editor);
    step(&p, &ec, Req::get(sh, "", &ec), "sh-editor");
    step(&p, &ec, Req::get(sh, "tab=debug", &ec), "sh-editor-info");
    let en = nonce(&p.rs, &ec, editor, "health-check-site-status-result");
    step(&p, &ec, Req::post(aj, "", &format!("action=health-check-site-status-result&_ajax_nonce={en}&counts[good]=1"), &ec), "aj-result-editor");
}
