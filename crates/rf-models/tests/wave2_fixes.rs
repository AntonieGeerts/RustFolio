//! Fixes requested by the wave-2 crates, compared live with PHP WordPress.
//!
//! `setup()` builds the same scenario (users, terms, posts with fixed ids, comments, a
//! link) in two fresh copies of `wp_ref`; `tests/fixtures/wave2_fixes.php` runs on one copy
//! (`RF_WP_DB=<db> WP_USER=1 wp-php -`) and the Rust port performs the same calls on the
//! other. Skipped when the dev MySQL or the PHP oracle is unavailable.

use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{App, Ctx, Map, Value, json};
use rf_models::attachments::{self, ImageSize};
use rf_models::comments::{self, template as ct};
use rf_models::posts::{self, ContentBridges};
use rf_models::types::Post;
use rf_models::{bookmarks, meta, post_types, roles, terms, users};
use std::process::Command;
use std::sync::Arc;

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

fn db_available() -> bool {
    rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_ok()
}

fn app(db: &str) -> Arc<App> {
    let mut b = test_builder(db);
    rf_models::register(&mut b);
    post_types::register_post_type(&mut b, "chapter", json!({"public": true, "hierarchical": true})).unwrap();
    attachments::add_image_size(&mut b, "wide", 900, 600, json!(false));
    b.registry::<ContentBridges>().content_width = Some(Arc::new(|_ctx: &Ctx| 500));
    b.build()
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// The shared scenario (same ids in both databases).
fn setup(ctx: &Ctx) {
    let db = ctx.db();
    let u2 = users::wp_insert_user(
        ctx,
        &json!({"user_login": "editor2", "user_pass": "x", "user_email": "editor2@example.com", "role": "editor", "display_name": "Ed Two"}),
    )
    .unwrap()
    .unwrap();
    assert_eq!(u2, 2);
    let (news, _) = terms::wp_insert_term_unslashed(ctx, "News", "category", &json!({})).unwrap().unwrap();
    let (local, _) = terms::wp_insert_term_unslashed(ctx, "Local", "category", &json!({"parent": news})).unwrap().unwrap();
    let (featured, _) = terms::wp_insert_term_unslashed(ctx, "Featured", "post_tag", &json!({})).unwrap().unwrap();
    assert_eq!((news, local, featured), (2, 3, 4));
    let ins = |id: u64, arr: Value| {
        let mut a = arr.as_object().cloned().unwrap();
        a.insert("import_id".into(), json!(id));
        a.entry("post_author").or_insert(json!(1));
        a.entry("post_status").or_insert(json!("publish"));
        let got = posts::insert::wp_insert_post(ctx, &Value::Object(a), true).unwrap().unwrap();
        assert_eq!(got, id);
    };
    ins(10, json!({"post_title": "Second post", "post_content": "Apple trees and pears.", "post_date": "2024-01-10 10:00:00", "post_category": [2, 3], "tags_input": ["featured"]}));
    ins(11, json!({"post_title": "Apple pie", "post_content": "A pie with apple and cinnamon.", "post_date": "2024-01-11 10:00:00", "post_category": [3], "tags_input": ["featured"]}));
    ins(12, json!({"post_title": "Third", "post_content": "Hello there, apple.", "post_date": "2024-01-12 10:00:00", "post_category": [1]}));
    ins(13, json!({"post_title": "", "post_content": "Untitled body", "post_date": "2024-01-13 10:00:00"}));
    ins(15, json!({"post_title": "Hello again", "post_content": "Nothing about the fruit.", "post_date": "2024-01-15 10:00:00", "post_category": [2]}));
    ins(14, json!({"post_title": "Photo", "post_type": "attachment", "post_status": "inherit", "post_parent": 10, "post_mime_type": "image/jpeg", "post_date": "2024-01-10 11:00:00"}));
    ins(17, json!({"post_title": "Doc", "post_type": "attachment", "post_status": "inherit", "post_mime_type": "application/pdf", "post_date": "2024-01-10 11:00:00"}));
    ins(20, json!({"post_title": "Front", "post_type": "page", "post_date": "2024-01-01 10:00:00"}));
    ins(21, json!({"post_title": "One", "post_type": "page", "post_date": "2024-01-01 10:00:00"}));
    ins(22, json!({"post_title": "One 1", "post_name": "one-1", "post_type": "page", "post_parent": 21, "post_date": "2024-01-01 10:00:00"}));
    ins(24, json!({"post_title": "Second post", "post_type": "revision", "post_status": "inherit", "post_parent": 10, "post_name": "10-revision-v1"}));
    ins(25, json!({"post_title": "My pattern", "post_type": "wp_block"}));
    ins(26, json!({"post_title": "One", "post_type": "chapter"}));
    ins(27, json!({"post_title": "One 1", "post_name": "one-1", "post_type": "chapter", "post_parent": 26}));
    ins(28, json!({"post_title": "Menu item", "post_type": "nav_menu_item"}));
    ins(23, json!({"post_title": "Secret", "post_type": "chapter", "post_status": "private", "post_author": 2}));
    posts::formats::set_post_format(ctx, 11, "aside").unwrap().unwrap();
    let set_opt = |k: &str, v: &str| db.query(&format!("UPDATE {} SET option_value = ? WHERE option_name = ?", db.options()), (v, k)).unwrap();
    set_opt("show_on_front", "page");
    set_opt("page_on_front", "20");
    meta::update_post_meta(ctx, 20, "_wp_page_template", json!("page-wide.php"), &Value::Null).unwrap();
    meta::update_post_meta(ctx, 10, "_edit_lock", json!(format!("{}:2", now())), &Value::Null).unwrap();
    meta::update_post_meta(ctx, 14, "_wp_attached_file", json!("2024/01/photo-scaled.jpg"), &Value::Null).unwrap();
    meta::update_post_meta(
        ctx,
        14,
        "_wp_attachment_metadata",
        json!({"width": 2560, "height": 1707, "file": "2024/01/photo-scaled.jpg", "sizes": {}, "original_image": "photo.jpg"}),
        &Value::Null,
    )
    .unwrap();
    meta::update_post_meta(ctx, 17, "_wp_attached_file", json!("2024/01/doc.pdf"), &Value::Null).unwrap();
    let c = db.comments();
    let cols = "comment_ID, comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_karma, comment_approved, comment_agent, comment_type, comment_parent, user_id";
    for (id, author, email, url, content, ty, parent, uid) in [
        (5, "admin", "admin@example.com", "", "First comment by the admin.", "comment", 0, 1),
        (6, "Some Site", "", "http://example.com/x", "[&#8230;] this post was mentioned [&#8230;]", "pingback", 0, 0),
        (7, "Jane", "jane@example.com", "http://jane.example/", "<p>A <b>long</b> reply with quite a few words in it, so that the excerpt has to cut it somewhere after twenty words or so, right?</p>", "comment", 5, 0),
    ] {
        db.query(
            &format!("INSERT INTO {c} ({cols}) VALUES (?, 10, ?, ?, ?, '127.0.0.1', '2024-01-10 12:00:00', '2024-01-10 12:00:00', ?, 0, '1', '', ?, ?, ?)"),
            (id, author, email, url, content, ty, parent, uid),
        )
        .unwrap();
    }
    db.query(
        &format!(
            "INSERT INTO {} (link_id, link_url, link_name, link_image, link_target, link_description, link_visible, link_owner, link_rating, link_updated, link_rel, link_notes, link_rss) VALUES (1, 'https://www.rust-lang.org/', 'Rust & <b>Links</b>', '', '_blank', 'The \"Rust\" site', 'Y', 1, 0, '2024-01-01 00:00:00', 'me', '', '')",
            db.links()
        ),
        (),
    )
    .unwrap();
}

fn request(app: &Arc<App>) -> Ctx {
    let ctx = Ctx::cli(app.clone());
    users::wp_set_current_user(&ctx, 1);
    ctx
}

fn php(db: &str) -> Option<Value> {
    let code = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/wave2_fixes.php")).ok()?;
    let code = code.trim_start_matches("<?php");
    let out = Command::new(WP_PHP).env("RF_WP_DB", db).env("WP_USER", "1").arg(code).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    match serde_json::from_str(s.trim()) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("wp-php output not JSON ({e}): {s}\n{}", String::from_utf8_lossy(&out.stderr));
            None
        }
    }
}

fn opt<T: serde::Serialize>(v: Option<T>) -> Value {
    v.map(|v| json!(v)).unwrap_or(json!(false))
}

fn ids(ps: Vec<Post>) -> Value {
    json!(ps.iter().map(|p| p.id).collect::<Vec<_>>())
}

/// The Rust side of `wave2_fixes.php`.
fn rust(ctx: &Ctx) -> Map<String, Value> {
    let mut o = Map::new();
    for id in [10, 13, 14, 17, 20, 21, 22, 24, 25, 26, 27, 28, 29] {
        o.insert(format!("permalink_{id}"), opt(posts::insert::get_permalink_by_id(ctx, id).unwrap()));
    }
    for (i, s) in ["Intro\n<!--more-->\n\nRest", "Intro<!--more Read on-->Body", "A<!--noteaser--> <!--more-->B", "Just text  \n\n  ", "  one\ntwo  <!--more-->\n  three  \n"]
        .iter()
        .enumerate()
    {
        let (a, b, c) = posts::get_extended(s);
        o.insert(format!("extended_{i}"), json!([a, b, c]));
    }
    let slug = |s: &str, st: &str, ty: &str| posts::insert::wp_unique_post_slug(ctx, s, 30, st, ty, 0).unwrap();
    o.insert("slug_empty".into(), json!(slug("", "publish", "post")));
    o.insert("slug_zero".into(), json!(slug("0", "publish", "post")));
    o.insert("slug_dup".into(), json!(slug("second-post", "publish", "post")));
    o.insert("slug_page_dup".into(), json!(slug("front", "publish", "page")));
    o.insert("slug_empty_title_post".into(), json!(posts::get_post(ctx, 13).unwrap().unwrap().post_name));
    let queries = json!({
        "tax_children": {"tax_query": [{"taxonomy": "category", "field": "slug", "terms": "news"}]},
        "tax_no_children": {"tax_query": [{"taxonomy": "category", "field": "slug", "terms": "news", "include_children": false}]},
        "tax_or": {"tax_query": {"relation": "OR", "0": {"taxonomy": "category", "terms": [3]}, "1": {"taxonomy": "post_tag", "field": "slug", "terms": "featured"}}},
        "tax_and": {"tax_query": {"relation": "AND", "0": {"taxonomy": "category", "field": "name", "terms": "Local"}, "1": {"taxonomy": "post_tag", "field": "slug", "terms": "featured", "operator": "NOT IN"}}},
        "tax_not_exists": {"tax_query": [{"taxonomy": "post_tag", "operator": "NOT EXISTS"}]},
        "tax_exists": {"tax_query": [{"taxonomy": "post_tag", "operator": "EXISTS"}]},
        "tax_op_and": {"tax_query": [{"taxonomy": "category", "terms": [2, 3], "operator": "AND", "include_children": false}]},
        "tax_nested": {"tax_query": {"relation": "OR", "0": {"taxonomy": "category", "terms": [1]}, "1": {"relation": "AND", "0": {"taxonomy": "category", "terms": [2], "include_children": false}, "1": {"taxonomy": "post_tag", "terms": ["featured"], "field": "slug"}}}},
        "tag": {"tag": "featured"},
        "tag_id": {"tag_id": 4},
        "category": {"category": 2},
        "search": {"s": "hello"},
        "search_phrase": {"s": "\"second post\""},
        "search_exclude": {"s": "post -second"},
        "search_exact": {"s": "Third", "exact": true},
        "search_sentence": {"s": "apple pie", "sentence": true},
        "search_title_only": {"s": "apple", "search_columns": ["post_title"]},
        "search_relevance": {"s": "apple pie"},
        "search_stopwords": {"s": "the apple"},
        "search_and_tax": {"s": "apple", "tax_query": [{"taxonomy": "post_tag", "field": "slug", "terms": "featured"}]},
    });
    for (k, q) in queries.as_object().unwrap() {
        let mut q = q.as_object().cloned().unwrap();
        q.insert("fields".into(), json!("ids"));
        q.insert("posts_per_page".into(), json!(-1));
        o.insert(format!("q_{k}"), ids(posts::query::get_posts(ctx, &Value::Object(q)).unwrap()));
    }
    for id in [1u64, 2] {
        o.insert(format!("user_{id}"), users::get_userdata(ctx, id).unwrap().unwrap().to_value_ctx(ctx));
    }
    o.insert("user_0".into(), rf_models::types::User::default().to_value_ctx(ctx));
    o.insert("member_1".into(), json!(users::is_user_member_of_blog(ctx, 1, 0).unwrap()));
    o.insert("member_99".into(), json!(users::is_user_member_of_blog(ctx, 99, 0).unwrap()));
    rf_core::hooks::add_filter(ctx, "gettext", "t1", 10, |_c, v, _a| json!(format!("[{}]", rf_core::php::to_php_string(&v))));
    rf_core::hooks::add_filter(ctx, "gettext_with_context", "t2", 10, |_c, v, a| {
        json!(format!("[{}|{}]", rf_core::php::to_php_string(&v), rf_core::php::to_php_string(&a[1])))
    });
    o.insert("statuses".into(), json!(post_types::get_post_statuses_i18n(ctx)));
    o.insert("page_statuses".into(), json!(post_types::get_page_statuses_i18n(ctx)));
    o.insert("formats".into(), json!(posts::formats::get_post_format_strings_i18n(ctx)));
    o.insert("format_aside".into(), json!(posts::formats::get_post_format_string_i18n(ctx, "aside")));
    o.insert("format_bogus".into(), json!(posts::formats::get_post_format_string_i18n(ctx, "bogus")));
    o.insert("role_editor".into(), json!(roles::translate_user_role_i18n(ctx, "Editor", "")));
    o.insert("role_ctx".into(), json!(roles::translate_user_role_i18n(ctx, "Shop manager|User role", "")));
    let ft = terms::get_term_by(ctx, "slug", &json!("post-format-aside"), "post_format").unwrap();
    o.insert("format_term".into(), opt(ft.map(|t| t.name)));
    rf_core::hooks::remove_filter(ctx, "gettext", "t1", None);
    rf_core::hooks::remove_filter(ctx, "gettext_with_context", "t2", None);
    let rd = |a: i64, b: i64, c: i64, d: i64, crop: Value| opt(attachments::image_resize_dimensions(ctx, a, b, c, d, &crop));
    o.insert(
        "resize".into(),
        json!([
            rd(1200, 800, 300, 300, json!(true)),
            rd(1200, 800, 300, 0, json!(false)),
            rd(100, 100, 300, 300, json!(true)),
            rd(1200, 800, 300, 300, json!(["left", "top"])),
            rd(800, 1200, 400, 300, json!(["right", "bottom"])),
            rd(1200, 800, 1200, 800, json!(false)),
            rd(1200, 800, 0, 400, json!(false)),
        ]),
    );
    let cs = |size: &str, c: &str| {
        let (w, h) = attachments::image_constrain_size_for_editor(ctx, 2000, 1000, &ImageSize::Named(size.into()), Some(c));
        json!([w, h])
    };
    o.insert(
        "constrain".into(),
        json!([
            cs("large", "display"),
            cs("medium_large", "display"),
            cs("wide", "edit"),
            cs("wide", "display"),
            cs("medium", "edit"),
            cs("large", "edit")
        ]),
    );
    o.insert("original_path_14".into(), opt(attachments::wp_get_original_image_path(ctx, 14, false).unwrap()));
    o.insert("original_path_17".into(), opt(attachments::wp_get_original_image_path(ctx, 17, false).unwrap()));
    for cid in [1u64, 5, 6, 7] {
        let c = comments::get_comment(ctx, cid).unwrap().unwrap();
        o.insert(
            format!("comment_{cid}"),
            json!({
                "author": ct::get_comment_author(ctx, &c),
                "author_url": ct::get_comment_author_url(ctx, &c),
                "author_link": ct::get_comment_author_link(ctx, &c),
                "excerpt": ct::get_comment_excerpt(ctx, &c).unwrap(),
                "class": ct::get_comment_class(ctx, &json!("extra"), &c, Some(c.comment_post_id)),
                "type": ct::get_comment_type(ctx, &c),
                "link": ct::get_comment_link(ctx, &c, &json!({})).unwrap(),
            }),
        );
    }
    let c7 = comments::get_comment(ctx, 7).unwrap().unwrap();
    o.insert("comment_class_str".into(), opt(ct::comment_class(ctx, &json!("a  b"), &c7, Some(10), false)));
    o.insert("comment_link_page".into(), json!(ct::get_comment_link(ctx, &c7, &json!({"page": 2})).unwrap()));
    let t = terms::get_term_full(ctx, 2, "category", "display").unwrap().unwrap().unwrap();
    o.insert("term_display_filter".into(), json!(t.filter));
    let t2 = terms::get_term_from_object(ctx, t, "raw").unwrap().unwrap().unwrap();
    o.insert("term_from_object".into(), json!([t2.filter, t2.name, t2.slug]));
    for (i, name) in ["O'Reilly", "back\\slash", "quote\"d"].iter().enumerate() {
        let (tid, _) = terms::wp_insert_term_unslashed(ctx, name, "post_tag", &json!({})).unwrap().unwrap();
        let term = terms::get_term(ctx, tid, "post_tag").unwrap().unwrap();
        o.insert(format!("term_insert_{i}"), json!([term.name, term.slug]));
        terms::wp_update_term_unslashed(ctx, tid, "post_tag", &json!({"name": format!("{name} 2"), "description": "d\\e'f"}))
            .unwrap()
            .unwrap();
        let term = terms::get_term(ctx, tid, "post_tag").unwrap().unwrap();
        o.insert(format!("term_update_{i}"), json!([term.name, term.slug, term.description]));
        terms::wp_delete_term(ctx, tid, "post_tag", &json!({})).unwrap().unwrap();
    }
    o.insert("bookmark".into(), opt(bookmarks::get_bookmark(ctx, 1, "raw").unwrap()));
    rf_core::hooks::add_filter(ctx, "link_name", "ln", 10, |_c, v, a| {
        json!(format!("{}|{}|{}", rf_core::php::to_php_string(&v), a[0], rf_core::php::to_php_string(&a[1])))
    });
    o.insert("bookmark_display_name".into(), opt(bookmarks::get_bookmark_field(ctx, "link_name", 1, "display").unwrap()));
    o.insert("bookmark_missing".into(), match bookmarks::get_bookmark(ctx, 99, "raw").unwrap() {
        Some(v) => v,
        None => Value::Null,
    });
    for id in [10u64, 20, 11] {
        o.insert(format!("post_lock_{id}"), opt(posts::extras::wp_check_post_lock(ctx, id).unwrap()));
    }
    for id in [20u64, 10, 999] {
        o.insert(format!("template_{id}"), opt(posts::extras::get_page_template_slug(ctx, id).unwrap()));
    }
    rf_core::hooks::add_filter(ctx, "default_title", "dt", 10, |_c, _v, _a| json!("Default T"));
    rf_core::hooks::add_filter(ctx, "default_content", "dc", 10, |_c, _v, a| {
        json!(format!(
            "C:{}:{}",
            rf_core::php::to_php_string(&a[0]["post_type"]),
            rf_core::php::to_php_string(&a[0]["post_status"])
        ))
    });
    let d = posts::extras::get_default_post_to_edit(ctx, "post", false).unwrap().unwrap();
    let pv = d.to_value();
    let mut dp = Map::new();
    for f in [
        "ID", "post_title", "post_content", "post_excerpt", "post_name", "post_status", "post_type", "comment_status", "ping_status",
        "post_pingback", "post_category", "page_template", "post_parent", "menu_order", "post_password", "filter",
    ] {
        let v = pv.get(f).cloned().unwrap_or(Value::Null);
        dp.insert(f.into(), v);
    }
    o.insert("default_post".into(), Value::Object(dp));
    let d = posts::extras::get_default_post_to_edit(ctx, "page", false).unwrap().unwrap();
    o.insert("default_page".into(), json!([d.post.comment_status, d.post.ping_status, d.post.post_content]));
    let has_lazy = || rf_core::hooks::has_filter_id(ctx, "get_term_metadata", "lazyload_meta_callback").is_some();
    o.insert("lazy_has".into(), json!(has_lazy()));
    let p10 = posts::get_post(ctx, 10).unwrap().unwrap();
    posts::extras::wp_queue_posts_for_term_meta_lazyload(ctx, std::slice::from_ref(&p10));
    o.insert("lazy_has_cold".into(), json!(has_lazy()));
    terms::update_object_term_cache(ctx, &[10], "post").unwrap();
    posts::extras::wp_queue_posts_for_term_meta_lazyload(ctx, std::slice::from_ref(&p10));
    o.insert("lazy_has_after".into(), json!(has_lazy()));
    meta::wp_metadata_lazyloader_reset_queue(ctx, "term");
    o.insert("lazy_has_reset".into(), json!(has_lazy()));
    rf_core::hooks::add_action(ctx, "xmlrpc_publish_post", "fired", 10, |c, a| {
        c.st::<Fired>().borrow_mut().0.push(a[0].clone());
    });
    posts::insert::_publish_post_hook(ctx, 11).unwrap();
    o.insert("publish_hook_plain".into(), json!(ctx.st::<Fired>().borrow().0.clone()));
    ctx.define("XMLRPC_REQUEST", json!(true));
    posts::insert::_publish_post_hook(ctx, 12).unwrap();
    o.insert("publish_hook_xmlrpc".into(), json!(ctx.st::<Fired>().borrow().0.clone()));
    o.insert(
        "publish_hook_meta".into(),
        json!([
            meta::get_post_meta(ctx, 12, "_encloseme", true).unwrap(),
            meta::get_post_meta(ctx, 12, "_pingme", true).unwrap(),
            rf_core::cron::wp_next_scheduled(ctx, "do_pings", &json!([])).unwrap().is_some()
        ]),
    );
    o.insert("permalink_23".into(), opt(posts::insert::get_permalink_by_id(ctx, 23).unwrap()));
    let p23 = posts::get_post(ctx, 23).unwrap().unwrap();
    users::wp_set_current_user(ctx, 0);
    o.insert("permalink_23_anon".into(), opt(posts::insert::get_permalink_by_id(ctx, 23).unwrap()));
    o.insert("force_plain_23_anon".into(), json!(posts::insert::wp_force_plain_post_permalink_opt(ctx, &p23, None).unwrap()));
    users::wp_set_current_user(ctx, 1);
    o.insert("force_plain_23".into(), json!(posts::insert::wp_force_plain_post_permalink_opt(ctx, &p23, None).unwrap()));
    o.insert("labels_post".into(), post_types::get_post_type_object(ctx, "post").unwrap().labels_value());
    o.insert("labels_chapter".into(), post_types::get_post_type_object(ctx, "chapter").unwrap().labels_value());
    o.insert("rewrite_chapter".into(), post_types::get_post_type_object(ctx, "chapter").unwrap().rewrite_for(ctx));
    o.insert("rewrite_page".into(), post_types::get_post_type_object(ctx, "page").unwrap().rewrite_for(ctx));
    let rev = rf_models::revisions::_wp_put_post_revision_array(
        ctx,
        &json!({"ID": 10, "post_title": "T2", "post_content": "C2", "post_excerpt": "", "post_author": 2}),
        false,
    )
    .unwrap()
    .unwrap();
    let r = posts::get_post(ctx, rev).unwrap().unwrap();
    o.insert(
        "put_revision".into(),
        json!([r.post_title, r.post_content, r.post_name, r.post_type, r.post_status, r.post_parent, r.post_author.to_string(), r.guid]),
    );
    let code = |v: Value| match rf_models::revisions::_wp_put_post_revision_array(ctx, &v, false).unwrap() {
        Err(e) => json!(e.get_error_code()),
        Ok(id) => json!(id),
    };
    o.insert("put_revision_bad".into(), code(json!({"post_title": "x"})));
    o.insert("put_revision_rev".into(), code(json!({"ID": 24, "post_type": "revision"})));
    o
}

#[derive(Default)]
struct Fired(Vec<Value>);

/// Normalize values that legitimately differ between the installs (absolute upload paths,
/// lock timestamps, PHP int-vs-string ids in JSON).
fn normalize(k: &str, v: &Value) -> Value {
    match (k, v) {
        ("original_path_14", Value::String(s)) => json!(s.split("wp-content/uploads/").last().unwrap_or(s)),
        // Hashes and registration times differ between the two setups; `json_decode( .., true )`
        // turns PHP's empty `data` object into `[]`.
        ("user_1" | "user_2" | "user_0", Value::Object(m)) => {
            let mut m = m.clone();
            match m.get_mut("data") {
                Some(Value::Object(d)) => {
                    d.remove("user_pass");
                    d.remove("user_registered");
                    if d.is_empty() {
                        m.insert("data".into(), json!([]));
                    }
                }
                Some(Value::Array(a)) if a.is_empty() => {}
                _ => {}
            }
            Value::Object(m)
        }
        (_, Value::Number(n)) if k.starts_with("post_lock") || k.starts_with("q_") => json!(n.as_u64()),
        // PHP's `post_parent` is an int, the guid is built from the new id either way.
        ("put_revision", Value::Array(a)) => json!(a.iter().map(rf_core::php::to_php_string).collect::<Vec<_>>()),
        ("publish_hook_plain" | "publish_hook_xmlrpc", Value::Array(a)) => {
            json!(a.iter().map(rf_core::php::value_intval).collect::<Vec<_>>())
        }
        _ => v.clone(),
    }
}

#[test]
fn wave2_fixes_match_php() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    if !std::path::Path::new(WP_PHP).exists() {
        eprintln!("skipping: PHP oracle not available");
        return;
    }
    let (db_php, db_rs) = ("rf_test_models_wave2_php", "rf_test_models_wave2_rs");
    setup(&request(&app(db_php)));
    let app_rs = app(db_rs);
    setup(&request(&app_rs));
    // The Rust side runs in a new request (nothing cached from the setup).
    let ctx = request(&app_rs);
    let Some(expected) = php(db_php) else {
        eprintln!("skipping: wp-php failed");
        return;
    };
    let got = rust(&ctx);
    let exp = expected.as_object().unwrap();
    let mut diffs = Vec::new();
    for (k, e) in exp {
        let g = got.get(k).cloned().unwrap_or(json!("<missing>"));
        let (gn, en) = (normalize(k, &g), normalize(k, e));
        if gn != en {
            diffs.push(format!("{k}:\n  php:  {en}\n  rust: {gn}"));
        }
    }
    for k in got.keys() {
        if !exp.contains_key(k) {
            diffs.push(format!("{k}: only in rust"));
        }
    }
    assert!(diffs.is_empty(), "{} differences:\n{}", diffs.len(), diffs.join("\n"));
}

/// The [`ContentBridges`] closure slots: `get_posts`, `global_post`, `permalink` (also used
/// by `get_comment_link()` and the initial guid) — no PHP needed.
#[test]
fn content_bridge_slots() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let mut b = test_builder("rf_test_models_wave2_slots");
    rf_models::register(&mut b);
    {
        let br = b.registry::<ContentBridges>();
        br.get_posts = Some(Arc::new(|ctx: &Ctx, args: &Value| {
            // A stand-in WP_Query: record the raw args, then use the direct SQL path.
            ctx.st::<Fired>().borrow_mut().0.push(args.clone());
            posts::query::get_posts_direct(ctx, args)
        }));
        br.global_post = Some(Arc::new(|ctx: &Ctx| posts::get_post(ctx, 1).ok().flatten()));
        br.permalink = Some(Arc::new(|_ctx: &Ctx, p: &Post| format!("https://example.org/{}/", p.post_name)));
    }
    let app = b.build();
    let ctx = request(&app);
    let ctx = &ctx;
    // get_posts() goes through the slot with the caller's (unparsed) args.
    let got = posts::query::get_posts(ctx, &json!({"post_type": "page", "post_status": "any"})).unwrap();
    assert!(got.iter().any(|p| p.id == 2));
    assert_eq!(ctx.st::<Fired>().borrow().0, vec![json!({"post_type": "page", "post_status": "any"})]);
    // `0` means the global post where PHP's get_post() would use it.
    assert!(posts::get_post(ctx, 0).unwrap().is_none(), "get_post(ctx, 0) keeps WP_Post::get_instance semantics");
    assert_eq!(posts::get_post_or_global(ctx, 0).unwrap().map(|p| p.id), Some(1));
    meta::add_post_meta(ctx, 1, "color", json!("blue"), false).unwrap();
    assert_eq!(meta::get_post_custom_values(ctx, "color", 0).unwrap(), Some(vec!["blue".to_string()]));
    assert!(meta::get_post_custom_keys(ctx, 0).unwrap().unwrap().contains(&"color".to_string()));
    assert_eq!(posts::extras::get_page_template_slug(ctx, 0).unwrap(), Some(String::new()));
    assert_eq!(posts::insert::get_permalink_by_id(ctx, 0).unwrap().as_deref(), Some("https://example.org/hello-world/"));
    // The permalink provider also feeds get_comment_link() and new posts' guids.
    let c = comments::get_comment(ctx, 1).unwrap().unwrap();
    assert_eq!(ct::get_comment_link(ctx, &c, &json!({})).unwrap(), "https://example.org/hello-world/#comment-1");
    let id = posts::insert::wp_insert_post(ctx, &json!({"post_title": "Guid test", "post_status": "publish", "post_author": 1}), true)
        .unwrap()
        .unwrap();
    assert_eq!(posts::get_post(ctx, id).unwrap().unwrap().guid, "https://example.org/guid-test/");
    // update_menu_item_cache() primes the target post of a nav_menu_item.
    let item = posts::insert::wp_insert_post(ctx, &json!({"post_title": "Item", "post_type": "nav_menu_item", "post_status": "publish"}), true)
        .unwrap()
        .unwrap();
    meta::update_post_meta(ctx, item, "_menu_item_type", json!("post_type"), &Value::Null).unwrap();
    meta::update_post_meta(ctx, item, "_menu_item_object_id", json!("2"), &Value::Null).unwrap();
    let ctx2 = request(&app);
    let item = posts::get_post(&ctx2, item).unwrap().unwrap();
    posts::extras::update_menu_item_cache(&ctx2, &[item]).unwrap();
    let before = ctx2.db().num_queries();
    assert_eq!(posts::get_post(&ctx2, 2).unwrap().unwrap().post_name, "sample-page");
    assert_eq!(ctx2.db().num_queries(), before, "page 2 was primed by update_menu_item_cache");
}
