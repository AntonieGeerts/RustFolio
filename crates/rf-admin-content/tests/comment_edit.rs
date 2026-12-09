//! Differential tests: comment.php?action=editcomment / editedcomment vs PHP.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;
use common::*;
use rf_core::json;

/// The current time (`cur_*` hidden fields of `touch_time()`) differs between the runs.
fn norm(s: &str) -> String {
    let s = normalize(s);
    regex::Regex::new(r#"(id="cur_[a-z]{2}" name="cur_[a-z]{2}" value=")\d+"#).unwrap().replace_all(&s, "${1}N").into_owned()
}

#[test]
fn editcomment_screens() {
    let db = "rf_test_adminc_cedit";
    let Some(app) = app(db) else { return };
    let ctx = rf_core::Ctx::new(app.clone(), rf_core::Request::get("/"));
    let mk = |post: u64, approved: &str, parent: u64, author: &str, content: &str| {
        rf_models::comments::wp_insert_comment(
            &ctx,
            &json!({"comment_post_ID": post, "comment_author": author, "comment_author_email": "x@example.org",
                "comment_author_url": "http://example.org/a b", "comment_content": content, "comment_approved": approved,
                "comment_parent": parent, "comment_date": "2024-05-06 07:08:09", "comment_date_gmt": "2024-05-06 07:08:09"}),
        )
        .unwrap()
    };
    let c2 = mk(1, "1", 1, "Bob <b>", "Reply & </textarea> more");
    let c3 = mk(1, "0", c2, "Carol", "Pending nested reply with a very long text that is longer than fifty characters");
    let c4 = mk(1, "spam", 0, "Spammer", "spam");
    let c5 = mk(1, "trash", 0, "T", "trashed");
    let c6 = mk(2, "1", 0, "On page", "page comment");
    drop(ctx);
    let cookies = login_cookies(&app, 1);
    for (q, what) in [
        ("action=editcomment&c=1".to_string(), "edit-1"),
        (format!("action=editcomment&c={c2}"), "edit-reply"),
        (format!("action=editcomment&c={c3}"), "edit-pending"),
        (format!("action=editcomment&c={c4}"), "edit-spam"),
        (format!("action=editcomment&c={c5}"), "edit-trash"),
        (format!("action=editcomment&c={c6}"), "edit-page"),
        ("action=editcomment&c=999999".to_string(), "edit-missing"),
        ("action=editcomment".to_string(), "edit-noid"),
    ] {
        let r = Req::get("wp-admin/comment.php", &q, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
        assert_same(what, &norm(&rs.body), &norm(&ph.body));
    }
    // A subscriber may not edit comments.
    let uid = seed_users(&app, 1)[0];
    let sub = login_cookies(&app, uid);
    let r = Req::get("wp-admin/comment.php", "action=editcomment&c=1", &sub);
    let rs = rust(&app, &r);
    if let Some(ph) = php(db, &r) {
        assert_eq!(rs.status, ph.status, "subscriber: status");
        assert_same("edit-subscriber", &norm(&rs.body), &norm(&ph.body));
    }
}

#[test]
fn editedcomment_saves() {
    let Some(p) = pair("rf_test_adminc_cedited", 1) else { return };
    if !php_available() {
        return;
    }
    let q = "SELECT CONCAT_WS('|', comment_ID, comment_author, comment_author_email, comment_author_url, comment_content, comment_approved, comment_date, comment_date_gmt, comment_parent, comment_post_ID) FROM wp_comments ORDER BY comment_ID";
    let n = nonce(&p.rs, &p.cookies, 1, "update-comment_1");
    for (i, body) in [
        format!("_wpnonce={n}&action=editedcomment&comment_ID=1&comment_post_ID=1&newcomment_author=New+Name&newcomment_author_email=new%40example.org&newcomment_author_url=http%3A%2F%2Fnew.example&content=Edited+%3Cb%3Ecomment%3C%2Fb%3E&comment_status=0&mm=03&jj=04&aa=2023&hh=05&mn=06&ss=07&hidden_mm=12&hidden_jj=08&hidden_aa=2026&hidden_hh=03&hidden_mn=59&referredby=http%3A%2F%2F127.0.0.1%3A8081%2Fwp-admin%2Fedit-comments.php"),
        format!("_wpnonce={n}&action=editedcomment&comment_ID=1&comment_post_ID=1&comment_parent=1&content=x"),
        format!("_wpnonce={n}&action=editedcomment&comment_ID=1&comment_post_ID=2&content=moved&comment_status=1"),
        "_wpnonce=bad&action=editedcomment&comment_ID=1&comment_post_ID=1&content=bad".to_string(),
    ]
    .iter()
    .enumerate()
    {
        let r = Req::post("wp-admin/comment.php", "", body, &p.cookies);
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).unwrap();
        assert_eq!((rs.status, &rs.redirect), (ph.status, &ph.redirect), "save {i}");
        if rs.status != 302 {
            assert_same(&format!("save-{i}"), &norm(&rs.body), &norm(&ph.body));
        }
        assert_eq!(sql_col(&p.rs, q), sql_col(&p.ph, q), "save {i}: comments");
    }
}
