//! Differential tests: admin-ajax.php / admin-post.php vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

const AJAX: &str = "wp-admin/admin-ajax.php";

fn norm(s: &str) -> String {
    let s = regex::Regex::new(r"^\d{10}$").unwrap().replace(s, "TIME").into_owned();
    let s = normalize(&s);
    let s = regex::Regex::new(r#""server_time":\d+"#).unwrap().replace_all(&s, r#""server_time":T"#).into_owned();
    regex::Regex::new(r"<time><!\[CDATA\[\d+\]\]></time>").unwrap().replace_all(&s, "<time>T</time>").into_owned()
}

fn same(what: &str, rs: &Out, ph: &Out) {
    assert_eq!(rs.status, ph.status, "{what}: status (rust body {:?}, php body {:?})", rs.body, ph.body);
    // PHP CLI does not record headers (headers_list() is empty), so only compare when known.
    if ph.content_type.is_some() {
        assert_eq!(rs.content_type, ph.content_type, "{what}: content type");
    }
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

#[test]
fn ajax_read_only_actions() {
    let db = "rf_test_admin_ajax_ro";
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, 1);
    let hb = nonce(&app, &cookies, 1, "heartbeat-nonce");
    let cases: Vec<(&str, Req)> = vec![
        ("ajax-no-action", Req::post(AJAX, "", "foo=1", &cookies)),
        ("ajax-unknown", Req::post(AJAX, "", "action=nope", &cookies)),
        ("ajax-logged-in", Req::get(AJAX, "action=logged-in", &cookies)),
        ("ajax-logged-out-logged-in", Req::get(AJAX, "action=logged-in", &Default::default())),
        ("ajax-date-format", Req::post(AJAX, "", "action=date_format&date=F+j%2C+Y+%5Ca%5Ct", &cookies)),
        ("ajax-time-format", Req::post(AJAX, "", "action=time_format&date=g%3Ai+A", &cookies)),
        ("ajax-heartbeat", Req::post(AJAX, "", &format!("action=heartbeat&_nonce={hb}&screen_id=dashboard&has_focus=false&interval=60"), &cookies)),
        ("ajax-heartbeat-data", Req::post(AJAX, "", &format!("action=heartbeat&_nonce={hb}&screen_id=dashboard&data%5Bwp-auth-check%5D=true"), &cookies)),
        ("ajax-heartbeat-bad-nonce", Req::post(AJAX, "", "action=heartbeat&_nonce=abcdef0123&screen_id=front", &cookies)),
        ("ajax-heartbeat-no-nonce", Req::post(AJAX, "", "action=heartbeat", &cookies)),
        ("ajax-heartbeat-nopriv", Req::post(AJAX, "", "action=heartbeat&data%5Bwp-auth-check%5D=true", &Default::default())),
        ("ajax-compression-1", Req::get(AJAX, "action=wp-compression-test&test=1", &cookies)),
        ("ajax-autocomplete", Req::get(AJAX, "action=autocomplete-user&term=adm", &cookies)),
        ("ajax-color-bad-nonce", Req::post(AJAX, "", "action=save-user-color-scheme&color_scheme=ocean&nonce=bad", &cookies)),
        ("admin-post-none", Req::post("wp-admin/admin-post.php", "", "action=nothing_here", &cookies)),
        ("admin-post-empty", Req::get("wp-admin/admin-post.php", "", &cookies)),
    ];
    for (what, r) in cases {
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        same(what, &rs, &ph);
    }
    // generate-password: random value, same shape.
    let r = Req::post(AJAX, "", "action=generate-password", &cookies);
    let rs = rust(&app, &r);
    let v: serde_json::Value = serde_json::from_str(&rs.body).unwrap();
    assert_eq!(v["success"], serde_json::json!(true));
    assert_eq!(v["data"].as_str().unwrap().chars().count(), 24);
    assert_eq!(rs.content_type.as_deref(), Some("application/json; charset=UTF-8"));
}

fn meta(app: &std::sync::Arc<rf_core::App>, key: &str) -> Vec<String> {
    sql_col(app, &format!("SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = '{key}'"))
}

#[test]
fn ajax_user_meta_flows() {
    let Some(p) = pair("rf_test_admin_ajax_meta", 1) else { return };
    let c = &p.cookies;
    let n = |a: &str| nonce(&p.rs, c, 1, a);
    let cases: Vec<(&str, Req, &str)> = vec![
        ("ajax-pointer", Req::post(AJAX, "", "action=dismiss-wp-pointer&pointer=wp496_privacy", c), "dismissed_wp_pointers"),
        ("ajax-pointer-again", Req::post(AJAX, "", "action=dismiss-wp-pointer&pointer=wp496_privacy", c), "dismissed_wp_pointers"),
        (
            "ajax-closed-postboxes",
            Req::post(AJAX, "", &format!("action=closed-postboxes&closed=dashboard_activity%2C%2Cdashboard_primary&hidden=dashboard_site_health%2Csubmitdiv&closedpostboxesnonce={}&page=dashboard", n("closedpostboxes")), c),
            "metaboxhidden_dashboard",
        ),
        (
            "ajax-hidden-columns",
            Req::post(AJAX, "", &format!("action=hidden-columns&hidden=email%2Crole&screenoptionnonce={}&page=users", n("screen-options-nonce")), c),
            "manageuserscolumnshidden",
        ),
        (
            "ajax-meta-box-order",
            Req::post(AJAX, "", &format!("action=meta-box-order&_ajax_nonce={}&page_columns=2&page=dashboard&order%5Bnormal%5D=dashboard_activity&order%5Bside%5D=dashboard_primary", n("meta-box-order")), c),
            "meta-box-order_dashboard",
        ),
        (
            "ajax-welcome",
            Req::post(AJAX, "", &format!("action=update-welcome-panel&visible=0&welcomepanelnonce={}", n("welcome-panel-nonce")), c),
            "show_welcome_panel",
        ),
        (
            "ajax-color",
            Req::post(AJAX, "", &format!("action=save-user-color-scheme&color_scheme=ocean&nonce={}", n("save-color-scheme")), c),
            "admin_color",
        ),
        ("ajax-bad-page", Req::post(AJAX, "", &format!("action=hidden-columns&hidden=a&screenoptionnonce={}&page=Bad%20Page", n("screen-options-nonce")), c), "manageuserscolumnshidden"),
        ("ajax-bad-nonce", Req::post(AJAX, "", "action=hidden-columns&hidden=a&screenoptionnonce=x&page=users", c), "manageuserscolumnshidden"),
    ];
    for (what, r, key) in cases {
        let rs = rust(&p.rs, &r);
        let Some(ph) = php(&p.php_db, &r) else { return };
        same(what, &rs, &ph);
        assert_eq!(meta(&p.rs, key), meta(&p.ph, key), "{what}: user meta {key}");
    }
    assert_eq!(meta(&p.rs, "closedpostboxes_dashboard"), meta(&p.ph, "closedpostboxes_dashboard"));
    assert_eq!(meta(&p.rs, "screen_layout_dashboard"), meta(&p.ph, "screen_layout_dashboard"));
}

#[test]
fn ajax_comment_and_term_actions() {
    let Some(p) = pair("rf_test_admin_ajax_cmt", 1) else { return };
    let c = &p.cookies;
    let ids = sql_col(&p.rs, "SELECT comment_ID FROM wp_comments ORDER BY comment_ID");
    assert!(!ids.is_empty(), "reference DB has comments");
    let id = &ids[0];
    let n = |a: &str| nonce(&p.rs, c, 1, a);
    let tags = sql_col(&p.rs, "SELECT t.term_id FROM wp_terms t JOIN wp_term_taxonomy tt ON tt.term_id = t.term_id WHERE tt.taxonomy = 'category' AND t.term_id <> 1 ORDER BY t.term_id");
    let mut cases: Vec<(String, Req)> = vec![
        ("dim-unapprove".into(), Req::post(AJAX, "", &format!("action=dim-comment&id={id}&_ajax_nonce={}&new=unapproved", n(&format!("approve-comment_{id}"))), c)),
        ("dim-approve".into(), Req::post(AJAX, "", &format!("action=dim-comment&id={id}&_ajax_nonce={}&new=approved", n(&format!("approve-comment_{id}"))), c)),
        ("dim-missing".into(), Req::post(AJAX, "", "action=dim-comment&id=99999", c)),
        ("spam".into(), Req::post(AJAX, "", &format!("action=delete-comment&id={id}&_ajax_nonce={}&spam=1", n(&format!("delete-comment_{id}"))), c)),
        ("spam-again".into(), Req::post(AJAX, "", &format!("action=delete-comment&id={id}&_ajax_nonce={}&spam=1", n(&format!("delete-comment_{id}"))), c)),
        // `_total=7` + 1 = 8 with `_per_page=4`: a page boundary, so PHP never reaches its
        // `mt_rand()` refresh branch (which made this case flaky).
        ("unspam-paged".into(), Req::post(AJAX, "", &format!("action=delete-comment&id={id}&_ajax_nonce={}&unspam=1&_total=7&_per_page=4&_page=1&_url=http%3A%2F%2F127.0.0.1%3A8081%2Fwp-admin%2Fedit-comments.php%3Fcomment_status%3Dspam", n(&format!("delete-comment_{id}"))), c)),
        ("trash".into(), Req::post(AJAX, "", &format!("action=delete-comment&id={id}&_ajax_nonce={}&trash=1", n(&format!("delete-comment_{id}"))), c)),
        ("delete-nonce-bad".into(), Req::post(AJAX, "", &format!("action=delete-comment&id={id}&_ajax_nonce=bad&delete=1"), c)),
    ];
    if let Some(t) = tags.first() {
        cases.push(("delete-tag".into(), Req::post(AJAX, "", &format!("action=delete-tag&tag_ID={t}&taxonomy=category&_wpnonce={}", n(&format!("delete-tag_{t}"))), c)));
    }
    for (what, r) in cases {
        let rs = rust(&p.rs, &r);
        let Some(ph) = php(&p.php_db, &r) else { return };
        same(&format!("ajax-{what}"), &rs, &ph);
        let q = "SELECT CONCAT(comment_ID, ':', comment_approved) FROM wp_comments ORDER BY comment_ID";
        assert_eq!(sql_col(&p.rs, q), sql_col(&p.ph, q), "{what}: comment states");
        let q = "SELECT term_id FROM wp_terms ORDER BY term_id";
        assert_eq!(sql_col(&p.rs, q), sql_col(&p.ph, q), "{what}: terms");
    }
}
