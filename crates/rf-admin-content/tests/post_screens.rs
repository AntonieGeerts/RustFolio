//! Differential tests (Rust vs PHP, logged in as admin) for edit.php, post.php / post-new.php
//! (block editor bootstrap), the post.php actions and the sample-permalink Ajax action.
//!
//! Normalised: nonces are identical on both sides (same session); the current-time fields of
//! the Quick Edit `touch_time()` (`ss`, `cur_*`), the auto-draft IDs of post-new.php, and the
//! parts produced by other crates that are known to differ (REST preload data, the
//! server-side block definitions, plupload settings) — see `common::strip_external()`.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;
use common::*;

#[test]
fn edit_list_screens() {
    let db = "rf_test_adminc_list";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let cookies = login_cookies(&app, 1);
    for q in [
        "",
        "post_type=page",
        "post_status=draft",
        "post_status=trash",
        "post_status=pending",
        "post_status=future",
        "post_status=private",
        "show_sticky=1",
        "s=hello",
        "paged=2",
        "orderby=title&order=asc",
        "mode=excerpt",
        "post_type=wp_block",
        "author=1",
        "post_format=post-format-aside",
    ] {
        let r = Req::get("wp-admin/edit.php", q, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "status {q}");
        assert_eq!(rs.redirect, ph.redirect, "redirect {q}");
        assert_same(&format!("edit-{}", q.replace(['=', '&'], "_")), &time_norm(&rs.body), &time_norm(&ph.body));
    }
}

#[test]
fn block_editor_screens() {
    let db = "rf_test_adminc_blocks";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let cookies = login_cookies(&app, 1);
    let pages = sql_col(&app, "SELECT ID FROM wp_posts WHERE post_type='page' AND post_status='publish' ORDER BY ID LIMIT 1");
    let mut qs = vec!["post=75&action=edit".to_string()];
    if let Some(p) = pages.first() {
        qs.push(format!("post={p}&action=edit"));
    }
    // The post lock written by the first side is read back by the second.
    let lock = regex::Regex::new(r#""activePostLock":"\d+:1""#).unwrap();
    for q in &qs {
        let r = Req::get("wp-admin/post.php", q, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "status {q}");
        let rb = lock.replace_all(&strip_external(&normalize(&rs.body)), "LOCK").into_owned();
        let pb = lock.replace_all(&strip_external(&normalize(&ph.body)), "LOCK").into_owned();
        assert_same(&format!("post-{}", q.replace(['=', '&'], "_")), &rb, &pb);
    }
    // post-new.php: each side creates its own auto-draft.
    for q in ["", "post_type=page"] {
        let r = Req::get("wp-admin/post-new.php", q, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        let id_of = |s: &str| regex::Regex::new(r"name='post_ID' value='(\d+)'").unwrap().captures(s).map(|c| c[1].to_string()).unwrap_or_default();
        let fix = |s: &str| {
            let id = id_of(s);
            let s = strip_external(&normalize(s));
            let re = regex::Regex::new(&format!(r#"(post_ID' value='|post=|"post", |"page", |"id":|"post":\{{"id":|preview-|post_id=|"postId":|nonce":"[0-9a-f]+","id":){id}\b"#)).unwrap();
            let s = re.replace_all(&s, "${1}ID").into_owned();
            // Nonces bound to the auto-draft ID.
            let re = regex::Regex::new(r#"("nonce":"|"unlockNonce":"|id="_wpnonce" name="_wpnonce" value=")[0-9a-f]{10}"#).unwrap();
            let s = re.replace_all(&s, "${1}N").into_owned();
            regex::Regex::new(r#""activePostLock":"\d+:1""#).unwrap().replace_all(&s, "LOCK").into_owned()
        };
        assert_eq!(rs.status, ph.status);
        assert_same(&format!("post-new-{q}"), &fix(&rs.body), &fix(&ph.body));
    }
}

#[test]
fn post_php_errors_and_redirects() {
    let db = "rf_test_adminc_perr";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let cookies = login_cookies(&app, 1);
    for (script, q) in [
        ("wp-admin/post.php", "post=99999&action=edit"),
        ("wp-admin/post.php", ""),
        ("wp-admin/post.php", "action=edit"),
        ("wp-admin/post.php", "post=75&action=bogus"),
        ("wp-admin/post-new.php", "post_type=nope"),
        ("wp-admin/post-new.php", "post_type=attachment"),
    ] {
        let r = Req::get(script, q, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "{script}?{q}");
        assert_eq!(rs.redirect, ph.redirect, "{script}?{q}");
        assert_same(&format!("err-{}", q.replace(['=', '&'], "_")), &normalize(&rs.body), &normalize(&ph.body));
    }
}

#[test]
fn post_actions_trash_untrash_delete() {
    let Some(p) = pair("rf_test_adminc_pact", 1) else { return };
    if !php_available() {
        return;
    }
    let status = |app: &std::sync::Arc<rf_core::App>| sql_col(app, "SELECT post_status FROM wp_posts WHERE ID=1");
    for action in ["trash", "untrash", "delete"] {
        let n = nonce(&p.rs, &p.cookies, 1, &format!("{action}-post_1"));
        let q = format!("post=1&action={action}&_wpnonce={n}");
        let r = Req::get("wp-admin/post.php", &q, &p.cookies).with_referer("http://127.0.0.1:8083/wp-admin/edit.php?paged=1");
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).expect("php");
        assert_eq!(rs.status, ph.status, "{action}");
        assert_eq!(rs.redirect, ph.redirect, "{action}");
        assert_eq!(status(&p.rs), status(&p.ph), "{action}");
    }
}

#[test]
fn sample_permalink_ajax() {
    let db = "rf_test_adminc_sperm";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let cookies = login_cookies(&app, 1);
    let n = nonce(&app, &cookies, 1, "samplepermalink");
    for body in [
        format!("action=sample-permalink&post_id=75&samplepermalinknonce={n}&new_title=Hello%20there"),
        format!("action=sample-permalink&post_id=75&samplepermalinknonce={n}&new_title=x&new_slug=a-new-slug"),
        format!("action=sample-permalink&post_id=0&samplepermalinknonce={n}"),
        "action=sample-permalink&post_id=75&samplepermalinknonce=bad".to_string(),
    ] {
        let r = Req::post("wp-admin/admin-ajax.php", "", &body, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "{body}");
        assert_same("sample-permalink", &rs.body, &ph.body);
    }
}

#[test]
fn classic_attachment_editor_renders() {
    let db = "rf_test_adminc_attach";
    let Some(app) = app_cmp(db) else { return };
    let cookies = login_cookies(&app, 1);
    let ids = sql_col(&app, "SELECT ID FROM wp_posts WHERE post_type='attachment' ORDER BY ID LIMIT 1");
    let Some(id) = ids.first() else { return };
    let rs = rust(&app, &Req::get("wp-admin/post.php", &format!("post={id}&action=edit"), &cookies));
    assert_eq!(rs.status, 200);
    for needle in ["<form name=\"post\" action=\"post.php\" method=\"post\" id=\"post\"", "id=\"submitdiv\"", "id=\"edit-slug-box\"", "<!-- /poststuff -->"] {
        assert!(rs.body.contains(needle), "missing {needle}");
    }
}
