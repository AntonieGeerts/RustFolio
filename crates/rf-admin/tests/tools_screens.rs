//! Differential tests: Tools > Export (form + WXR downloads) vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use rf_core::json;

/// `normalize()` plus the export timestamps (`created=`, the channel `pubDate`).
fn norm(s: &str) -> String {
    let s = normalize(s);
    let s = regex::Regex::new(r#"created="[0-9: -]+""#).unwrap().replace_all(&s, "created=\"T\"").into_owned();
    regex::Regex::new(r"(<channel>\n(?:.*\n){3}\t<pubDate>)[^<]*").unwrap().replace_all(&s, "${1}T").into_owned()
}

fn compare(app: &std::sync::Arc<rf_core::App>, db: &str, r: &Req, what: &str) {
    let rs = rust(app, r);
    let Some(ph) = php(db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    if ph.content_type.is_some() {
        assert_eq!(rs.content_type, ph.content_type, "{what}: content type");
    }
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

/// Terms with meta, a child category, a commented post with comment meta, a sticky post,
/// an `_edit_lock` (skipped) and a custom meta field, and a draft page by another author.
fn seed(app: &std::sync::Arc<rf_core::App>) {
    let users = seed_users(app, 6);
    let cats = seed_terms(app, 5);
    let ctx = ctx_as(app, 1);
    rf_models::terms::add_term_meta(&ctx, cats[0], "color", json!("blue ]]> & <red>"), false).unwrap().unwrap();
    let pid = rf_models::posts::insert::wp_insert_post(
        &ctx,
        &json!({"post_title": "Exported & <b>bold</b>", "post_status": "publish", "post_content": "Body ]]> with CDATA end", "post_excerpt": "Ex", "post_category": [cats[2]], "tags_input": ["Tag 01"]}),
        true,
    )
    .unwrap()
    .unwrap();
    rf_models::meta::add_post_meta(&ctx, pid, "_edit_lock", json!("123:1"), false).unwrap();
    rf_models::meta::add_post_meta(&ctx, pid, "custom", json!("value"), false).unwrap();
    rf_core::options::update_option(&ctx, "sticky_posts", json!([pid]), None).unwrap();
    let cid = rf_models::comments::wp_insert_comment(
        &ctx,
        &json!({"comment_post_ID": pid, "comment_author": "Ann", "comment_author_email": "ann@example.org", "comment_author_url": "http://example.org/a b", "comment_content": "Nice", "comment_approved": "1"}),
    )
    .unwrap();
    rf_models::comments::add_comment_meta(&ctx, cid, "rating", json!("5"), false).unwrap();
    rf_models::comments::wp_insert_comment(&ctx, &json!({"comment_post_ID": pid, "comment_author": "Spam", "comment_content": "spam", "comment_approved": "spam"})).unwrap();
    rf_models::posts::insert::wp_insert_post(&ctx, &json!({"post_title": "Draft page", "post_type": "page", "post_status": "draft", "post_author": users[1]}), true)
        .unwrap()
        .unwrap();
}

#[test]
fn export_form_and_downloads() {
    let db = "rf_test_admin_export";
    let Some(app) = app(db) else { return };
    seed(&app);
    let cookies = login_cookies(&app, 1);
    compare(&app, db, &Req::get("wp-admin/export.php", "", &cookies), "export-form");
    let cat = sql_col(&app, "SELECT term_id FROM wp_terms WHERE name = 'Cat 02'")[0].clone();
    for q in [
        "download=true".to_string(),
        "download=true&content=all".into(),
        format!("download=true&content=posts&cat={cat}&post_author=0&post_start_date=0&post_end_date=0&post_status=0"),
        "download=true&content=posts&cat=0&post_author=1&post_start_date=2020-01&post_end_date=2030-12&post_status=publish".into(),
        "download=true&content=posts&cat=0&post_author=0&post_start_date=2031-01&post_end_date=0&post_status=0".into(),
        "download=true&content=pages&page_author=0&page_start_date=0&page_end_date=0&page_status=draft".into(),
        "download=true&content=attachment&attachment_start_date=0&attachment_end_date=0".into(),
        "download=true&content=wp_navigation".into(),
        "download=true&content=nope".into(),
    ] {
        compare(&app, db, &Req::get("wp-admin/export.php", &q, &cookies), &q);
    }
    let all = rust(&app, &Req::get("wp-admin/export.php", "download=true", &cookies));
    assert_eq!(all.content_type.as_deref(), Some("text/xml; charset=UTF-8"));
    for needle in ["<wp:meta_key><![CDATA[rating]]></wp:meta_key>", "<wp:is_sticky>1</wp:is_sticky>", "Body ]]]]><![CDATA[> with", "<wp:category_parent><![CDATA[cat-01]]></wp:category_parent>", "<generator>https://wordpress.org/?v="] {
        assert!(all.body.contains(needle), "{needle}");
    }
    assert!(!all.body.contains("_edit_lock") && !all.body.contains("CDATA[spam]"));
    // No `export` capability.
    let editor: u64 = sql_col(&app, "SELECT user_id FROM wp_usermeta WHERE meta_key = 'wp_capabilities' AND meta_value LIKE '%\"author\"%' LIMIT 1")[0].parse().unwrap();
    let cookies = login_cookies(&app, editor);
    compare(&app, db, &Req::get("wp-admin/export.php", "", &cookies), "export-author");
}
