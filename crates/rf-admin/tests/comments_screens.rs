//! Differential tests: edit-comments.php (WP_Comments_List_Table) and comment.php
//! vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use rf_core::json;
use std::sync::Arc;

/// `antispambot()` obfuscates e-mails at random: decode the entities of mailto links, and
/// the current-time `pagegen_timestamp` field.
fn norm(s: &str) -> String {
    let s = normalize(s);
    let ent = regex::Regex::new(r"&#(\d+);").unwrap();
    let decode = |t: &str| ent.replace_all(t, |c: &regex::Captures| char::from_u32(c[1].parse().unwrap()).unwrap().to_string()).into_owned();
    let s = regex::Regex::new(r#"href="mailto:([^"]*)">([^<]*)</a>"#)
        .unwrap()
        .replace_all(&s, |c: &regex::Captures| format!("href=\"mailto:{}\">{}</a>", decode(&c[1]), decode(&c[2])))
        .into_owned();
    regex::Regex::new(r#"name="pagegen_timestamp" value="[^"]*""#).unwrap().replace_all(&s, "name=\"pagegen_timestamp\" value=\"T\"").into_owned()
}

fn compare(app: &Arc<rf_core::App>, db: &str, r: &Req, what: &str) -> Option<(Out, Out)> {
    let rs = rust(app, r);
    let ph = php(db, r)?;
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
    Some((rs, ph))
}

/// Comments in every status: replies, a registered author, a pingback, a long URL, a page.
fn seed_comments(app: &Arc<rf_core::App>) -> Vec<u64> {
    let ctx = rf_core::Ctx::new(app.clone(), rf_core::Request::get("/"));
    let page = 2u64; // "Sample Page"
    let rows = [
        (1, "Alice", "alice@example.org", "https://www.alice.example/blog/", "1", "", 0, 0, "First! <b>bold</b> and a https://link.example"),
        (1, "Bob", "bob@example.org", "", "0", "", 0, 0, "Pending comment\n\nsecond paragraph"),
        (1, "Carol", "", "http://", "spam", "", 0, 0, "Buy things"),
        (1, "Dave", "dave@example.org", "http://dave.example", "trash", "", 0, 0, "Trashed one"),
        (page, "Eve", "eve@example.org", "https://a-very-long-domain-name-for-testing-purposes.example/with/a/long/path/", "1", "", 0, 0, "On the page"),
        (1, "admin", "admin@example.com", "", "1", "", 1, 1, "Reply by the post author"),
        (1, "Pinger", "", "https://ping.example/", "1", "pingback", 0, 0, "[&#8230;] pinged [&#8230;]"),
        (page, "Frank", "frank@example.org", "", "0", "", 0, 0, "Pending on page"),
    ];
    let mut ids = Vec::new();
    for (i, (post, author, email, url, approved, ty, user, parent, content)) in rows.iter().enumerate() {
        let id = rf_models::comments::wp_insert_comment(
            &ctx,
            &json!({
                "comment_post_ID": post, "comment_author": author, "comment_author_email": email,
                "comment_author_url": url, "comment_author_IP": format!("10.0.0.{}", i + 1),
                "comment_date": format!("2024-03-0{} 1{}:2{}:00", i % 9 + 1, i % 10, i % 6),
                "comment_date_gmt": format!("2024-03-0{} 1{}:2{}:00", i % 9 + 1, i % 10, i % 6),
                "comment_content": content, "comment_approved": approved, "comment_type": ty,
                "user_id": user, "comment_parent": if *parent > 0 { 1 } else { 0 },
            }),
        )
        .expect("insert comment");
        ids.push(id);
    }
    ids
}

#[test]
fn edit_comments_list() {
    let db = "rf_test_admin_comments";
    let Some(app) = app(db) else { return };
    let ids = seed_comments(&app);
    let cookies = login_cookies(&app, 1);
    for (q, what) in [
        ("", "comments"),
        ("comment_status=moderated", "comments-pending"),
        ("comment_status=approved", "comments-approved"),
        ("comment_status=spam", "comments-spam"),
        ("comment_status=trash", "comments-trash"),
        ("comment_status=mine&user_id=1", "comments-mine"),
        ("p=2", "comments-post"),
        ("p=2&comment_status=moderated", "comments-post-pending"),
        ("s=example", "comments-search"),
        ("comment_type=pings", "comments-pings"),
        ("orderby=comment_author&order=asc", "comments-orderby"),
        ("mode=excerpt", "comments-excerpt"),
        ("approved=2&spammed=1&ids=3", "comments-msgs"),
        (&format!("same={}", ids[0]), "comments-same"),
        ("error=2", "comments-error"),
    ] {
        compare(&app, db, &Req::get("wp-admin/edit-comments.php", q, &cookies), what);
    }
    // An author sees only the comments on posts they can edit/read.
    let uid = seed_users(&app, 2)[1];
    let author = login_cookies(&app, uid);
    compare(&app, db, &Req::get("wp-admin/edit-comments.php", "", &author), "comments-author");
    // A subscriber may not.
    let sub = login_cookies(&app, uid - 1);
    compare(&app, db, &Req::get("wp-admin/edit-comments.php", "", &sub), "comments-subscriber");
}

#[test]
fn comment_moderation_screens_and_actions() {
    let Some(p) = pair("rf_test_admin_commentmod", 1) else { return };
    if !php_available() {
        return;
    }
    let ids = seed_comments(&p.rs);
    assert_eq!(ids, seed_comments(&p.ph));
    let get = |q: &str, what: &str| compare(&p.rs, &p.php_db, &Req::get("wp-admin/comment.php", q, &p.cookies), what);
    for (i, id) in ids.iter().enumerate() {
        for a in ["approve", "trash", "spam", "delete"] {
            get(&format!("action={a}&c={id}"), &format!("comment-{a}-{i}"));
        }
    }
    get("action=approve&c=999", "comment-missing");
    get("action=nope", "comment-unknown");
    get("action=cdc&c=2", "comment-cdc");
    get(&format!("dt=spam&c={}", ids[0]), "comment-dt");
    let q = "SELECT CONCAT(comment_ID, ':', comment_approved) FROM wp_comments ORDER BY comment_ID";
    let meta = "SELECT CONCAT(comment_id, ':', meta_key, '=', meta_value) FROM wp_commentmeta WHERE meta_key <> '_wp_trash_meta_time' ORDER BY meta_id";
    let counts = "SELECT CONCAT(ID, ':', comment_count) FROM wp_posts ORDER BY ID";
    let referer = "http://127.0.0.1:8081/wp-admin/edit-comments.php?comment_status=all&paged=1";
    for (action, idx, nonce_action) in [
        ("approvecomment", 1, "approve-comment_"),
        ("unapprovecomment", 0, "approve-comment_"),
        ("spamcomment", 4, "delete-comment_"),
        ("unspamcomment", 2, "delete-comment_"),
        ("trashcomment", 5, "delete-comment_"),
        ("untrashcomment", 3, "delete-comment_"),
        ("deletecomment", 7, "delete-comment_"),
    ] {
        let id = ids[idx];
        let n = nonce(&p.rs, &p.cookies, 1, &format!("{nonce_action}{id}"));
        let r = Req::get("wp-admin/comment.php", &format!("action={action}&c={id}&_wpnonce={n}"), &p.cookies).with_referer(referer);
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).unwrap();
        assert_eq!((rs.status, &rs.redirect), (ph.status, &ph.redirect), "{action}");
        assert_eq!(sql_col(&p.rs, q), sql_col(&p.ph, q), "{action}: comments");
        assert_eq!(sql_col(&p.rs, meta), sql_col(&p.ph, meta), "{action}: meta");
        assert_eq!(sql_col(&p.rs, counts), sql_col(&p.ph, counts), "{action}: counts");
    }
    // noredir from the confirmation form.
    let id = ids[0];
    let n = nonce(&p.rs, &p.cookies, 1, &format!("approve-comment_{id}"));
    let r = Req::get("wp-admin/comment.php", &format!("action=approvecomment&c={id}&_wpnonce={n}&noredir=1"), &p.cookies)
        .with_referer(&format!("http://127.0.0.1:8081/wp-admin/comment.php?action=approve&c={id}"));
    let (rs, ph) = (rust(&p.rs, &r), php(&p.php_db, &r).unwrap());
    assert_eq!((rs.status, rs.redirect), (ph.status, ph.redirect));
    // Bulk actions.
    let n = nonce(&p.rs, &p.cookies, 1, "bulk-comments");
    for (i, body) in [
        format!("_wpnonce={n}&action=spam&delete_comments%5B%5D={}&delete_comments%5B%5D={}&comment_status=all", ids[0], ids[4]),
        format!("_wpnonce={n}&action=unspam&ids={},{}", ids[0], ids[4]),
        format!("_wpnonce={n}&action=trash&delete_comments%5B%5D={}", ids[1]),
        format!("_wpnonce={n}&delete_all=Empty+Trash&comment_status=trash&pagegen_timestamp=2030-01-01+00%3A00%3A00"),
    ]
    .iter()
    .enumerate()
    {
        let r = Req::get("wp-admin/edit-comments.php", body, &p.cookies).with_referer(referer);
        let (rs, ph) = (rust(&p.rs, &r), php(&p.php_db, &r).unwrap());
        assert_eq!((rs.status, &rs.redirect), (ph.status, &ph.redirect), "bulk {i}");
        assert_eq!(sql_col(&p.rs, q), sql_col(&p.ph, q), "bulk {i}: comments");
        assert_eq!(sql_col(&p.rs, counts), sql_col(&p.ph, counts), "bulk {i}: counts");
    }
    compare(&p.rs, &p.php_db, &Req::get("wp-admin/edit-comments.php", "comment_status=all&trashed=1&ids=2", &p.cookies), "comments-after-bulk");
}
