//! Differential tests: the Dashboard (`wp-admin/index.php`) vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use rf_core::json;

fn compare(app: &std::sync::Arc<rf_core::App>, db: &str, r: &Req, what: &str, needles: &[&str]) {
    // Rust runs first: it creates the Quick Draft auto-draft that PHP then reuses.
    let rs = rust(app, r);
    for n in needles {
        assert!(rs.body.contains(n), "{what}: missing {n:?}");
    }
    let Some(ph) = php(db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

#[test]
fn dashboard_widgets_per_role() {
    let db = "rf_test_admin_dashboard";
    let Some(app) = app(db) else { return };
    let users = seed_users(&app, 5);
    let ctx = ctx_as(&app, 1);
    let insert = |args: rf_core::Value| rf_models::posts::insert::wp_insert_post(&ctx, &args, true).unwrap().unwrap();
    insert(json!({"post_title": "Soon & later", "post_status": "future", "post_date": "2035-03-04 10:11:12"}));
    insert(json!({"post_title": "Old one", "post_status": "publish", "post_date": "2019-03-04 10:11:12"}));
    for i in 0..4 {
        insert(json!({"post_title": format!("Draft {i}"), "post_status": "draft", "post_content": "one two three four five six seven eight nine ten eleven twelve <b>bold</b>"}));
    }
    insert(json!({"post_title": "", "post_status": "draft", "post_content": "untitled body"}));
    let secret = insert(json!({"post_title": "Secret", "post_status": "publish", "post_password": "pw"}));
    let pid = insert(json!({"post_title": "Commented", "post_status": "publish"}));
    for (author, url, content, approved, kind) in [
        ("Pending Pat", "http://example.org/pat", "Waiting for <em>review</em>", "0", "comment"),
        ("Local Lou", "http://127.0.0.1:8081/lou", "Internal link author", "1", "comment"),
        ("Pinger", "http://example.org/ping", "A pingback excerpt", "1", "pingback"),
        ("Custom", "", "A custom note type", "1", "note_type"),
    ] {
        rf_models::comments::wp_insert_comment(
            &ctx,
            &json!({"comment_post_ID": pid, "comment_author": author, "comment_author_url": url, "comment_content": content, "comment_approved": approved, "comment_type": kind}),
        )
        .unwrap();
    }
    rf_models::comments::wp_insert_comment(&ctx, &json!({"comment_post_ID": secret, "comment_author": "Hidden", "comment_content": "On a protected post", "comment_approved": "1"})).unwrap();

    let cookies = login_cookies(&app, 1);
    compare(&app, db, &Req::get("wp-admin/index.php", "", &cookies), "dashboard-admin", &["Publishing Soon", "Pending Pat", "Pingback", "Note_type", "Your Recent Drafts", "No information yet", "View all drafts"]);
    for (i, uid) in users.iter().take(4).enumerate() {
        let c = login_cookies(&app, *uid);
        compare(&app, db, &Req::get("wp-admin/index.php", "", &c), &format!("dashboard-user{i}"), &["Activity"]);
    }

    // Site Health results, cached news, a saved events location, discouraged search
    // engines, a dismissed welcome panel and the e-mail reminder notice.
    rf_core::options::set_transient(&ctx, "health-check-site-status-result", json!(r#"{"good":10,"recommended":2,"critical":1}"#), 0).unwrap();
    let news_key = format!("dash_v2_{}", rf_core::util::md5_hex(b"dashboard_primary_en_US"));
    rf_core::options::set_transient(&ctx, &news_key, json!("<div class=\"rss-widget\"><ul><li>Cached news</li></ul></div>"), 0).unwrap();
    rf_models::users::update_user_meta(&ctx, 1, "community-events-location", json!({"ip": "127.0.0.0"})).unwrap();
    let ev_key = format!("community-events-{}", rf_core::util::md5_hex(b"127.0.0.0"));
    rf_core::options::set_site_transient(
        &ctx,
        &ev_key,
        json!({"location": {"ip": "127.0.0.0", "description": "Town"}, "events": [
            {"type": "meetup", "title": "Past &amp; gone", "end_unix_timestamp": 1000},
            {"type": "meetup", "title": "Meetup &amp; more", "end_unix_timestamp": 4_000_000_000u64},
            {"type": "meetup", "title": "M2", "end_unix_timestamp": 4_000_000_001u64},
            {"type": "meetup", "title": "M3", "end_unix_timestamp": 4_000_000_002u64},
            {"type": "wordcamp", "title": "WC", "end_unix_timestamp": 4_000_000_003u64},
        ]}),
        0,
    )
    .unwrap();
    rf_core::options::update_option(&ctx, "blog_public", json!("0"), None).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    rf_core::options::update_option(&ctx, "admin_email_lifespan", json!(now + 3 * 86400), None).unwrap();
    compare(&app, db, &Req::get("wp-admin/index.php", "admin_email_remind_later=1", &cookies), "dashboard-cached", &["Cached news", "Meetup & more", "Search engines discouraged", "reappear after", "has a critical issue", "<strong>3 items</strong>"]);
    rf_models::users::update_user_meta(&ctx, 1, "show_welcome_panel", json!(0)).unwrap();
    rf_core::options::set_transient(&ctx, "health-check-site-status-result", json!(r#"{"good":10,"recommended":0,"critical":0}"#), 0).unwrap();
    compare(&app, db, &Req::get("wp-admin/index.php", "", &cookies), "dashboard-dismissed", &["welcome-panel hidden", "Great job!"]);
}
