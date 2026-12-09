//! Differential tests: customize.php — the Customizer controls page for the block theme
//! (default, with `url` / `return` / `autofocus`, a draft changeset whose values are
//! previewed, an invalid changeset UUID, the 403 without `customize`, the login redirect).
//!
//! Normalized on both sides: the random changeset UUID of a new changeset, the server
//! date/time values of `_wpCustomizeSettings` and rf-media's AVIF support flag in
//! `_wpPluploadSettings` (see the site-editor test).

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

fn norm(s: &str) -> String {
    let mut s = normalize(s).replace("\"avif_upload_error\":true,", "");
    let rules: &[(&str, &str)] = &[
        (r#""uuid":"[0-9a-f-]{36}""#, r#""uuid":"UUID""#),
        (r#""(publishDate|initialServerDate)":"\d{4}-\d\d-\d\d \d\d:\d\d:\d\d""#, r#""$1":"DATE""#),
        (r#""initialServerTimestamp":\d+"#, r#""initialServerTimestamp":TS"#),
    ];
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

fn step(p: &Pair, cookies: &indexmap::IndexMap<String, String>, query: &str, what: &str) {
    step_req(p, &Req::get("wp-admin/customize.php", query, cookies), what);
}

fn step_req(p: &Pair, r: &Req, what: &str) {
    let r = r.clone();
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

const UUID: &str = "0b0b0b0b-1111-4222-8333-444455556666";

fn seed_autosave(app: &std::sync::Arc<rf_core::App>) {
    let ctx = rf_core::Ctx::new(app.clone(), rf_core::Request::get("/"));
    let id = sql_col(app, &format!("SELECT ID FROM wp_posts WHERE post_name = '{UUID}'"))[0].clone();
    let content = r#"{"blogname":{"value":"Autosaved <name>","type":"option","user_id":1},"twentytwentyfive::custom_logo":{"value":7,"type":"theme_mod","user_id":1},"twentytwentyfour::custom_logo":{"value":8,"type":"theme_mod","user_id":1}}"#;
    ctx.db()
        .query(
            "INSERT INTO wp_posts (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_name, to_ping, pinged, post_modified, post_modified_gmt, post_content_filtered, post_parent, post_type) VALUES (1, '2026-01-02 00:00:00', '2026-01-02 00:00:00', ?, '', '', 'inherit', 'closed', 'closed', ?, '', '', '2026-01-02 00:00:00', '2026-01-02 00:00:00', '', ?, 'revision')",
            (content.to_string(), format!("{id}-autosave-v1"), id),
        )
        .expect("seed autosave");
}

fn seed_changeset(app: &std::sync::Arc<rf_core::App>) {
    let ctx = rf_core::Ctx::new(app.clone(), rf_core::Request::get("/"));
    let content = r#"{"blogname":{"value":"Draft &amp; Name","type":"option","user_id":1},"blogdescription":{"value":"A tagline","type":"option","user_id":1}}"#;
    ctx.db()
        .query(
            "INSERT INTO wp_posts (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_name, to_ping, pinged, post_modified, post_modified_gmt, post_content_filtered, post_type) VALUES (1, '2026-01-01 00:00:00', '2026-01-01 00:00:00', ?, '', '', 'draft', 'closed', 'closed', ?, '', '', '2026-01-01 00:00:00', '2026-01-01 00:00:00', '', 'customize_changeset')",
            (content.to_string(), UUID.to_string()),
        )
        .expect("seed changeset");
}

#[test]
fn customize() {
    let Some(p) = pair("rf_test_adminsite_customize", 1) else { return };
    if !php_available() {
        return;
    }
    let c = p.cookies.clone();
    let cases: &[(&str, &str)] = &[
        ("cz-default", ""),
        ("cz-url-return-autofocus", "url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D1&return=http%3A%2F%2F127.0.0.1%3A8081%2Fwp-admin%2Fthemes.php%3Fupdated%3D1%26foo%3Dbar&autofocus%5Bsection%5D=static_front_page&autofocus%5Bbogus%5D=x"),
        ("cz-foreign-url", "url=https%3A%2F%2Fexample.com%2F&return=https%3A%2F%2Fexample.com%2F"),
        ("cz-invalid-uuid", "changeset_uuid=not-a-uuid"),
        ("cz-empty-uuid", "changeset_uuid="),
        // Live preview of an installed theme (`_wp_customize_include()` + `setup_theme()`).
        ("cz-preview-theme", "theme=twentytwentyfour&return=%2Fwp-admin%2Fthemes.php"),
        ("cz-preview-customize-theme", "customize_theme=twentytwentythree"),
        ("cz-preview-active-theme", "theme=twentytwentyfive"),
        ("cz-preview-missing-theme", "theme=nope"),
        ("cz-preview-invalid-theme", "theme=..%2Ftwentytwentyfour"),
        ("cz-preview-invalid-uuid", "theme=twentytwentyfour&changeset_uuid=bad"),
        ("cz-return-unregistered-page", "return=%2Fwp-admin%2Fthemes.php%3Fpage%3Dnope"),
    ];
    for (what, q) in cases {
        step(&p, &c, q, what);
    }
    let anon = indexmap::IndexMap::new();
    step(&p, &anon, "", "cz-anon");
    step(&p, &anon, "theme=twentytwentyfour", "cz-anon-preview");
    // `wp_is_mobile()` / `is_ios()` body classes and browser flags.
    let ios = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
    step_req(&p, &Req::get("wp-admin/customize.php", "", &c).with_ua(ios), "cz-ios");
    let android = "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Mobile Safari/537.36";
    step_req(&p, &Req::get("wp-admin/customize.php", "", &c).with_ua(android), "cz-android");
    // Stashed theme mods of a theme switch are the previewed theme's defaults.
    for a in [&p.rs, &p.ph] {
        let ctx = rf_core::Ctx::new(a.clone(), rf_core::Request::get("/"));
        let stash = rf_core::json!({"twentytwentyfour": {"custom_css[twentytwentyfour]": {"value": "p{color:red}", "type": "custom_css", "user_id": 1}}});
        rf_core::options::update_option(&ctx, "customize_stashed_theme_mods", stash, Some(false)).unwrap();
    }
    step(&p, &c, "theme=twentytwentyfour", "cz-preview-stashed");

    // A draft changeset is picked up and its values previewed.
    seed_changeset(&p.rs);
    seed_changeset(&p.ph);
    step(&p, &c, "", "cz-draft-changeset");
    let lock = |a| sql_col(a, &format!("SELECT COUNT(*) FROM wp_postmeta pm JOIN wp_posts p ON p.ID = pm.post_id WHERE p.post_name = '{UUID}' AND pm.meta_key = '_edit_lock'"));
    assert_eq!(lock(&p.rs), lock(&p.ph), "changeset lock written");
    step(&p, &c, &format!("changeset_uuid={UUID}"), "cz-changeset-uuid");
    // The user's autosave revision: flagged, and loaded with `customize_autosaved=on`.
    seed_autosave(&p.rs);
    seed_autosave(&p.ph);
    step(&p, &c, &format!("changeset_uuid={UUID}"), "cz-autosave-revision");
    step(&p, &c, &format!("changeset_uuid={UUID}&customize_autosaved=on"), "cz-autosaved");
    // The changeset of another theme while previewing it.
    step(&p, &c, &format!("changeset_uuid={UUID}&theme=twentytwentyfour"), "cz-changeset-preview");

    // An editor lacks `customize`.
    let ids = seed_users(&p.rs, 3);
    assert_eq!(ids, seed_users(&p.ph, 3));
    let editor = ids[2];
    let hash = sql_col(&p.rs, &format!("SELECT user_pass FROM wp_users WHERE ID = {editor}"));
    let ctx = rf_core::Ctx::new(p.ph.clone(), rf_core::Request::get("/"));
    ctx.db().query("UPDATE wp_users SET user_pass = ? WHERE ID = ?", (hash[0].clone(), editor)).expect("copy hash");
    let ec = login_cookies(&p.rs, editor);
    copy_sessions(&p.rs, &p.ph, editor);
    step(&p, &ec, "", "cz-editor");
}
