//! Differential tests: export/erase personal data screens, request actions, bulk actions
//! and the privacy Ajax handlers on twin database copies.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

fn norm(s: &str) -> String {
    // "N mins ago" style relative dates.
    let re = regex::Regex::new(r"\d+ (secs?|mins?|seconds?|minutes?) ago").unwrap();
    normalize(&re.replace_all(s, "N ago"))
}

fn step(p: &Pair, r: &Req, what: &str) {
    let rs = rust(&p.rs, r);
    let Some(ph) = php(&p.php_db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status; rust body {} / php body {}", rs.body.chars().take(800).collect::<String>(), ph.body.chars().take(1500).collect::<String>());
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

fn col(app: &std::sync::Arc<rf_core::App>, sql: &str) -> Vec<String> {
    sql_col(app, sql)
}

#[test]
fn privacy_screens() {
    screen("rf_test_adminsite_privscr");
}

fn screen(db: &str) {
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, 1);
    for script in ["export-personal-data.php", "erase-personal-data.php"] {
        for q in ["", "filter-status=request-pending", "orderby=requester&order=asc", "s=nobody"] {
            screens_compare(&app, db, &Req::get(&format!("wp-admin/{script}"), q, &cookies), &format!("{script}?{q}"));
        }
        screens_compare(&app, db, &Req::get(&format!("wp-admin/{script}"), "", &Default::default()), &format!("{script}-anon"));
    }
}

fn screens_compare(app: &std::sync::Arc<rf_core::App>, db: &str, r: &Req, what: &str) {
    let rs = rust(app, r);
    let Some(ph) = php(db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

#[test]
fn privacy_actions() {
    let Some(p) = pair("rf_test_adminsite_privact", 1) else { return };
    if !php_available() {
        return;
    }
    let c = &p.cookies;
    let n = |a: &str| nonce(&p.rs, c, 1, a);
    let req_nonce = n("personal-data-request");
    // Add requests (no confirmation email: status "confirmed").
    for (script, action, ty, who) in [
        ("export-personal-data.php", "add_export_personal_data_request", "export_personal_data", "admin"),
        ("export-personal-data.php", "add_export_personal_data_request", "export_personal_data", "someone%40example.com"),
        ("erase-personal-data.php", "add_remove_personal_data_request", "remove_personal_data", "admin"),
        ("erase-personal-data.php", "add_remove_personal_data_request", "remove_personal_data", "nosuchuser"),
        ("export-personal-data.php", "add_export_personal_data_request", "bogus", "admin"),
    ] {
        let body = format!("username_or_email_for_privacy_request={who}&_wpnonce={req_nonce}&_wp_http_referer=%2Fwp-admin%2F{script}&action={action}&type_of_action={ty}&submit=Send+Request");
        step(&p, &Req::post(&format!("wp-admin/{script}"), "", &body, c), &format!("add {script} {who} {ty}"));
        // Distinct post_date seconds: the list orders by post_date only.
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }
    // Duplicate request.
    let body = format!("username_or_email_for_privacy_request=admin&_wpnonce={req_nonce}&action=add_export_personal_data_request&type_of_action=export_personal_data");
    step(&p, &Req::post("wp-admin/export-personal-data.php", "", &body, c), "duplicate");
    let sel = "SELECT ID FROM wp_posts WHERE post_type='user_request' ORDER BY ID";
    assert_eq!(col(&p.rs, sel), col(&p.ph, sel));
    let ids = col(&p.rs, sel);
    assert!(ids.len() >= 3, "requests created: {ids:?}");
    step(&p, &Req::get("wp-admin/export-personal-data.php", "", c), "export list");
    step(&p, &Req::get("wp-admin/erase-personal-data.php", "", c), "erase list");
    step(&p, &Req::get("wp-admin/export-personal-data.php", "filter-status=request-confirmed", c), "export filtered");
    // Ajax: first exporter page (not the last exporter, so no file is written).
    let export_id = &ids[0];
    let sec = n(&format!("wp-privacy-export-personal-data-{export_id}"));
    for body in [
        format!("action=wp-privacy-export-personal-data&id={export_id}&exporter=1&page=1&security={sec}&sendAsEmail=false"),
        format!("action=wp-privacy-export-personal-data&id={export_id}&exporter=2&page=1&security={sec}&sendAsEmail=false"),
        format!("action=wp-privacy-export-personal-data&id={export_id}&exporter=9&page=1&security={sec}"),
        format!("action=wp-privacy-export-personal-data&id={export_id}&exporter=0&page=1&security={sec}"),
        format!("action=wp-privacy-export-personal-data&id={export_id}&page=1&security={sec}"),
        format!("action=wp-privacy-export-personal-data&id={export_id}&exporter=1&page=1&security=bad"),
        "action=wp-privacy-export-personal-data&exporter=1&page=1".to_string(),
    ] {
        step(&p, &Req::post("wp-admin/admin-ajax.php", "", &body, c), &format!("ajax {body}"));
    }
    let raw = format!("SELECT meta_value FROM wp_postmeta WHERE post_id={export_id} AND meta_key='_export_data_raw'");
    assert_eq!(col(&p.rs, &raw), col(&p.ph, &raw), "_export_data_raw");
    // Ajax erase (the comments eraser is the last one: completes the request).
    let erase_id = &ids[2];
    let sec = n(&format!("wp-privacy-erase-personal-data-{erase_id}"));
    for body in [
        format!("action=wp-privacy-erase-personal-data&id={erase_id}&eraser=2&page=1&security={sec}"),
        format!("action=wp-privacy-erase-personal-data&id={export_id}&eraser=1&page=1&security={}", n(&format!("wp-privacy-erase-personal-data-{export_id}"))),
        format!("action=wp-privacy-erase-personal-data&id={erase_id}&eraser=1&page=1&security={sec}"),
    ] {
        step(&p, &Req::post("wp-admin/admin-ajax.php", "", &body, c), &format!("ajax {body}"));
    }
    let cm = "SELECT CONCAT(comment_ID,'|',comment_author,'|',comment_author_email,'|',comment_author_IP,'|',user_id) FROM wp_comments ORDER BY comment_ID";
    assert_eq!(col(&p.rs, cm), col(&p.ph, cm), "comments after erasure");
    let st = "SELECT CONCAT(ID,'|',post_status) FROM wp_posts WHERE post_type='user_request' ORDER BY ID";
    assert_eq!(col(&p.rs, st), col(&p.ph, st), "request statuses");
    step(&p, &Req::get("wp-admin/erase-personal-data.php", "", c), "erase list after");
    // Bulk actions.
    let bulk = n("bulk-privacy_requests");
    let body = format!("_wpnonce={bulk}&action=complete&request_id%5B%5D={}&request_id%5B%5D={}", ids[0], ids[1]);
    step(&p, &Req::post("wp-admin/export-personal-data.php", "", &body, c), "bulk complete");
    assert_eq!(col(&p.rs, st), col(&p.ph, st), "statuses after complete");
    step(&p, &Req::get("wp-admin/export-personal-data.php", "filter-status=request-completed", c), "completed view");
    step(&p, &Req::get("wp-admin/export-personal-data.php", &format!("action=delete&request_id%5B0%5D={}&_wpnonce={bulk}", ids[1]), c), "delete link");
    assert_eq!(col(&p.rs, sel), col(&p.ph, sel), "after delete");
}
