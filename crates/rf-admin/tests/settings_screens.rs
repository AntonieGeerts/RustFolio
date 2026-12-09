//! Differential tests: options-general.php, options-permalink.php, options-privacy.php
//! vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use std::sync::Arc;

/// Clock-dependent bits (current time previews).
fn norm_time(s: &str) -> String {
    let s = normalize(s);
    let rules: &[(&str, &str)] = &[
        (r"<code>\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}</code>", "<code>NOW</code>"),
        (r#"(<span class="(?:date-time-text format-i18n|example)">)[^<]*(</span>)"#, "${1}X${2}"),
    ];
    let mut s = s;
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

fn compare(app: &Arc<rf_core::App>, db: &str, r: &Req, what: &str) -> (Out, Out) {
    let rs = rust(app, r);
    let Some(ph) = php(db, r) else { return (rs.clone(), rs) };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm_time(&rs.body), &norm_time(&ph.body));
    (rs, ph)
}

fn exec(app: &Arc<rf_core::App>, sql: &str) {
    let ctx = rf_core::Ctx::new(app.clone(), rf_core::Request::get("/"));
    ctx.db().query(sql, ()).expect("sql");
}

fn section<'a>(s: &'a str, start: &str, end: &str) -> &'a str {
    let i = s.find(start).unwrap_or(0);
    let j = s[i..].find(end).map(|j| i + j).unwrap_or(s.len());
    &s[i..j]
}

#[test]
fn options_general_screen() {
    let db = "rf_test_admin_optgeneral";
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, 1);
    let r = Req::get("wp-admin/options-general.php", "", &cookies);
    // Site Icon section (media modal comes from rf-media): compare the section only.
    let rs = rust(&app, &r);
    if let Some(ph) = php(db, &r) {
        let a = "<tr class=\"hide-if-no-js site-icon-section\">";
        assert_same("options-general-site-icon", section(&rs.body, a, "<tr>\n<th scope=\"row\"><label for=\"siteurl\">"), section(&ph.body, a, "<tr>\n<th scope=\"row\"><label for=\"siteurl\">"));
    }
    // Full page without upload_files (no media modal).
    exec(&app, "UPDATE wp_options SET option_value = REPLACE(option_value, 's:12:\"upload_files\";b:1;', 's:12:\"upload_files\";b:0;') WHERE option_name = 'wp_user_roles'");
    compare(&app, db, &r, "options-general");
    // A city timezone (DST info), a pending admin email, custom formats, a negative offset.
    exec(&app, "UPDATE wp_options SET option_value = 'Europe/Paris' WHERE option_name = 'timezone_string'");
    exec(&app, "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('new_admin_email', 'new@example.org', 'auto')");
    exec(&app, "UPDATE wp_options SET option_value = 'D, d M' WHERE option_name = 'date_format'");
    compare(&app, db, &r, "options-general-paris");
    exec(&app, "UPDATE wp_options SET option_value = '' WHERE option_name = 'timezone_string'");
    exec(&app, "UPDATE wp_options SET option_value = '-5.5' WHERE option_name = 'gmt_offset'");
    exec(&app, "UPDATE wp_options SET option_value = 'Asia/Kolkata' WHERE option_name = 'timezone_string'");
    compare(&app, db, &r, "options-general-kolkata");
    exec(&app, "UPDATE wp_options SET option_value = '' WHERE option_name = 'timezone_string'");
    compare(&app, db, &r, "options-general-offset");
}

#[test]
fn options_permalink_screen_and_save() {
    // rf-rewrite's default filters (`option_{category,tag}_base` → `_wp_filter_taxonomy_base`).
    let rewrite_filters = |b: &mut rf_core::AppBuilder| {
        for o in ["option_category_base", "option_tag_base"] {
            b.hooks.add_filter(o, "_wp_filter_taxonomy_base", 10, |_c: &rf_core::Ctx, v: rf_core::Value, _a: &[rf_core::Value]| {
                let s = rf_core::php::to_php_string(&v);
                let s = s.strip_prefix("/index.php/").unwrap_or(&s).trim_matches('/').to_string();
                rf_core::Value::String(s)
            });
        }
    };
    let Some(rs_app) = app_with("rf_test_admin_optperma_rs", rewrite_filters) else { return };
    let Some(ph_app) = app("rf_test_admin_optperma_php") else { return };
    let cookies = login_cookies(&rs_app, 1);
    copy_sessions(&rs_app, &ph_app, 1);
    let p = Pair { rs: rs_app, ph: ph_app, php_db: "rf_test_admin_optperma_php".into(), cookies };
    let r = Req::get("wp-admin/options-permalink.php", "", &p.cookies);
    compare(&p.rs, &p.php_db, &r, "options-permalink");
    let n = nonce(&p.rs, &p.cookies, 1, "update-permalink");
    let referer = "http://127.0.0.1:8081/wp-admin/options-permalink.php";
    for (i, body) in [
        format!("_wpnonce={n}&_wp_http_referer=%2Fwp-admin%2Foptions-permalink.php&selection=%2Findex.php%2F%25year%25%2F%25monthnum%25%2F%25postname%25%2F&permalink_structure=%2Findex.php%2F%25year%25%2F%25monthnum%25%2F%25postname%25%2F&category_base=topics&tag_base=%2F%2Fkw%23x&submit=Save+Changes"),
        format!("_wpnonce={n}&selection=custom&permalink_structure=%2F%2Fblog%2F%25postname%25%23&category_base=&tag_base=&submit=Save+Changes"),
    ]
    .iter()
    .enumerate()
    {
        let r = Req::post("wp-admin/options-permalink.php", "", body, &p.cookies).with_referer(referer);
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).unwrap();
        assert_eq!(rs.status, ph.status);
        assert_eq!(rs.redirect, ph.redirect);
        let q = "SELECT CONCAT(option_name, '=', option_value) FROM wp_options WHERE option_name IN ('permalink_structure','category_base','tag_base','_transient_settings_errors') ORDER BY option_name";
        assert_eq!(sql_col(&p.rs, q), sql_col(&p.ph, q), "post {i}");
        // The follow-up screen (settings errors notice, custom selection).
        let r = Req::get("wp-admin/options-permalink.php", "settings-updated=true", &p.cookies);
        compare(&p.rs, &p.php_db, &r, &format!("options-permalink-after-{i}"));
    }
    // Bad nonce.
    let r = Req::post("wp-admin/options-permalink.php", "", "_wpnonce=bad&permalink_structure=x", &p.cookies).with_referer(referer);
    compare(&p.rs, &p.php_db, &r, "options-permalink-bad-nonce");
}

#[test]
fn options_privacy_screens_and_flows() {
    let Some(p) = pair("rf_test_admin_optprivacy", 1) else { return };
    let get = |q: &str, what: &str| compare(&p.rs, &p.php_db, &Req::get("wp-admin/options-privacy.php", q, &p.cookies), what);
    get("", "options-privacy");
    // The guide caches the suggested texts in the policy page's meta.
    get("tab=policyguide", "options-privacy-guide");
    let meta = "SELECT REGEXP_REPLACE(meta_value, 's:5:\"added\";i:[0-9]+;', 'T') FROM wp_postmeta WHERE meta_key = '_wp_suggested_privacy_policy_content' ORDER BY meta_id";
    assert_eq!(sql_col(&p.rs, meta), sql_col(&p.ph, meta));
    assert_eq!(sql_col(&p.rs, meta).len(), 1);
    compare(&p.rs, &p.php_db, &Req::get("wp-admin/privacy-policy-guide.php", "", &p.cookies), "privacy-policy-guide");
    // Set the page (draft page 3), then clear it, then point to a missing page.
    let referer = "http://127.0.0.1:8081/wp-admin/options-privacy.php";
    for (i, (action, page)) in [("set-privacy-page", "3"), ("set-privacy-page", "0"), ("set-privacy-page", "0"), ("set-privacy-page", "999")].iter().enumerate() {
        let n = nonce(&p.rs, &p.cookies, 1, action);
        let body = format!("action={action}&_wpnonce={n}&page_for_privacy_policy={page}&submit=Use+This+Page");
        let r = Req::post("wp-admin/options-privacy.php", "", &body, &p.cookies).with_referer(referer);
        compare(&p.rs, &p.php_db, &r, &format!("options-privacy-set-{i}"));
    }
    // Create a new privacy page: redirect to the editor; same page content.
    let n = nonce(&p.rs, &p.cookies, 1, "create-privacy-page");
    let r = Req::post("wp-admin/options-privacy.php", "", &format!("action=create-privacy-page&_wpnonce={n}"), &p.cookies).with_referer(referer);
    let rs = rust(&p.rs, &r);
    let ph = php(&p.php_db, &r).unwrap();
    assert_eq!(rs.status, ph.status);
    assert_eq!(rs.redirect, ph.redirect);
    let q = "SELECT CONCAT(post_title, '|', post_status, '|', post_type, '|', post_name, '|', MD5(post_content)) FROM wp_posts ORDER BY ID DESC LIMIT 1";
    assert_eq!(sql_col(&p.rs, q), sql_col(&p.ph, q));
    get("", "options-privacy-after-create");
}

/// options.php `?adminhash=` (admin email change confirmation): the hash is compared with
/// `hash_equals` (roadmap quick win 16); same redirects and effects as PHP.
#[test]
fn options_adminhash_confirmation() {
    let db = "rf_test_admin_adminhash";
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, 1);
    let set_hash = || {
        exec(&app, "DELETE FROM wp_options WHERE option_name IN ('adminhash', 'new_admin_email')");
        exec(
            &app,
            "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('adminhash', 'a:2:{s:4:\"hash\";s:32:\"0123456789abcdef0123456789abcdef\";s:8:\"newemail\";s:15:\"new@example.org\";}', 'off'), ('new_admin_email', 'new@example.org', 'auto')",
        );
    };
    let admin_email = || sql_col(&app, "SELECT option_value FROM wp_options WHERE option_name = 'admin_email'");
    let before = admin_email();
    // Wrong hash (same length, one character off): nothing changes.
    set_hash();
    let out = rust(&app, &Req::get("wp-admin/options.php", "adminhash=0123456789abcdef0123456789abcdee", &cookies));
    assert_eq!(out.status, 302);
    assert!(out.redirect.as_deref().unwrap_or("").ends_with("options-general.php?updated=false"), "{:?}", out.redirect);
    assert_eq!(admin_email(), before);
    // Shorter prefix of the hash: rejected too.
    let out = rust(&app, &Req::get("wp-admin/options.php", "adminhash=0123456789abcdef", &cookies));
    assert!(out.redirect.as_deref().unwrap_or("").ends_with("updated=false"), "{:?}", out.redirect);
    // The right hash: admin_email updated, the pending options removed.
    let out = rust(&app, &Req::get("wp-admin/options.php", "adminhash=0123456789abcdef0123456789abcdef", &cookies));
    assert!(out.redirect.as_deref().unwrap_or("").ends_with("options-general.php?updated=true"), "{:?}", out.redirect);
    assert_eq!(admin_email(), vec!["new@example.org".to_string()]);
    assert!(sql_col(&app, "SELECT option_name FROM wp_options WHERE option_name IN ('adminhash', 'new_admin_email')").is_empty());
}
