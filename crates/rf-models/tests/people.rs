//! People/taxonomy layer tests (taxonomies, terms, comments, users, roles, capabilities).
//!
//! Expected values were captured from the reference PHP WordPress 7.1.5
//! (`/var/www/wprust/reference/wp-php`, run inside a rolled-back transaction) and stored
//! in `tests/fixtures/people_*.json`; `$wpdb` LIKE placeholders were normalised to `%`.
//! The tests need the dev MySQL server; without it they are skipped.

use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{App, Ctx, Value, json};
use rf_models::comments::{self, CommentQuery};
use rf_models::taxonomies;
use rf_models::terms::{self, query::TermQuery};
use rf_models::users::{self, query::UserQuery};
use std::sync::Arc;

fn db_available() -> bool {
    rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_ok()
}

macro_rules! require_db {
    () => {
        if !db_available() {
            eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
            return;
        }
    };
}

fn app(name: &str) -> Arc<App> {
    let mut b = test_builder(&format!("rf_test_models_people_{name}"));
    rf_models::register(&mut b);
    // The reference theme (Twenty Twenty-Five) declares post-formats support.
    b.registry::<rf_models::posts::insert::ContentBridges>().current_theme_supports =
        Some(|_ctx, f, _| f == "post-thumbnails" || f == "post-formats");
    b.build()
}

fn ctx_as(app: &Arc<App>, user_id: u64) -> Ctx {
    let ctx = Ctx::cli(app.clone());
    users::wp_set_current_user(&ctx, user_id);
    ctx
}

fn fixture(name: &str) -> Value {
    let s = match name {
        "caps" => include_str!("fixtures/people_caps_users.json"),
        "terms" => include_str!("fixtures/people_terms.json"),
        "comments" => include_str!("fixtures/people_comments.json"),
        _ => include_str!("fixtures/people_taxonomies.json"),
    };
    serde_json::from_str(s).unwrap()
}

fn report(mismatches: Vec<String>) {
    for m in &mismatches {
        eprintln!("MISMATCH: {m}");
    }
    assert!(mismatches.is_empty(), "{} mismatches", mismatches.len());
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(rf_core::php::to_php_string).collect()).unwrap_or_default()
}

#[test]
fn taxonomies_match_reference() {
    require_db!();
    let app = app("tax");
    let ctx = ctx_as(&app, 0);
    let exp = fixture("tax");
    taxonomies::register_taxonomy(
        &ctx,
        "genre",
        &json!(["post", "page"]),
        &json!({"hierarchical": true, "labels": {"name": "Genres"}, "show_in_rest": true, "rewrite": {"slug": "g"}}),
    )
    .unwrap();
    taxonomies::register_taxonomy(&ctx, "mood", &json!("post"), &json!({"public": false})).unwrap();
    let mut mm = Vec::new();
    let all = taxonomies::get_taxonomies_objects(&ctx, &json!({}), "and");
    let names: Vec<String> = all.iter().map(|t| t.name.clone()).collect();
    let exp_names: Vec<String> = exp["all"].as_object().unwrap().keys().cloned().collect();
    if names != exp_names {
        mm.push(format!("names {names:?} != {exp_names:?}"));
    }
    for t in &all {
        let got = taxonomies::taxonomy_to_value(t);
        let want = &exp["all"][&t.name];
        if let (Some(g), Some(w)) = (got.as_object(), want.as_object()) {
            for (k, wv) in w {
                if g.get(k) != Some(wv) {
                    mm.push(format!("{}.{k}: got {:?} want {wv}", t.name, g.get(k)));
                }
            }
            let gk: Vec<&String> = g.keys().collect();
            let wk: Vec<&String> = w.keys().collect();
            if gk != wk {
                mm.push(format!("{} key order {gk:?} != {wk:?}", t.name));
            }
        }
    }
    let check = |mm: &mut Vec<String>, label: &str, got: Vec<String>, want: &Value| {
        if got != strs(want) {
            mm.push(format!("{label}: {got:?} != {want}"));
        }
    };
    check(&mut mm, "public", taxonomies::get_taxonomies(&ctx, &json!({"public": true}), "and"), &exp["names_public"]);
    check(&mut mm, "post", taxonomies::get_object_taxonomies(&ctx, &["post"]), &exp["post_tax"]);
    check(&mut mm, "page", taxonomies::get_object_taxonomies(&ctx, &["page"]), &exp["page_tax"]);
    check(&mut mm, "attachment", taxonomies::get_object_taxonomies(&ctx, &["attachment"]), &exp["attachment_tax"]);
    check(
        &mut mm,
        "or",
        taxonomies::get_taxonomies(&ctx, &json!({"hierarchical": true, "show_ui": false}), "or"),
        &exp["or"],
    );
    report(mm);
}

#[test]
fn map_meta_cap_and_user_query_match_reference() {
    require_db!();
    let app = app("caps");
    let ctx = ctx_as(&app, 1);
    let exp = fixture("caps");
    let mut ids = std::collections::HashMap::new();
    ids.insert("admin".to_string(), 1u64);
    ids.insert("anon".to_string(), 0u64);
    for (key, login, role) in [("sub", "sub1", "subscriber"), ("author", "auth1", "author"), ("editor", "ed1", "editor")] {
        let id = users::wp_insert_user(
            &ctx,
            &json!({"user_login": login, "user_pass": "x", "user_email": format!("{login}@example.com"), "role": role}),
        )
        .unwrap()
        .unwrap();
        ids.insert(key.to_string(), id);
    }
    let mut mm = Vec::new();
    for case in exp["map_meta_cap"].as_array().unwrap() {
        let who = case[0].as_str().unwrap();
        let cap = case[1].as_str().unwrap();
        let args: Vec<Value> = case[2].as_array().unwrap().clone();
        let uid = ids[who];
        let caps = rf_models::capabilities::map_meta_cap(&ctx, cap, uid, &args);
        if caps != strs(&case[3]) {
            mm.push(format!("map_meta_cap({cap}, {who}, {args:?}) = {caps:?}, want {}", case[3]));
        }
        let can = rf_models::capabilities::user_can(&ctx, uid, cap, &args);
        if Value::Bool(can) != case[4] {
            mm.push(format!("user_can({who}, {cap}, {args:?}) = {can}, want {}", case[4]));
        }
    }
    // The reference ran the queries without a current user (affects `post_count`).
    let ctx = ctx_as(&app, 0);
    let login_of = |id: u64| -> String {
        users::get_userdata(&ctx, id).unwrap().map(|u| u.user_login).unwrap_or_default()
    };
    for case in exp["user_query"].as_array().unwrap() {
        let args = &case[0];
        let q = UserQuery::new(&ctx, args).unwrap();
        let want_req = case[1].as_str().unwrap_or("");
        if q.request != want_req && !(case[1].is_null() && q.request.is_empty()) {
            mm.push(format!("user query {args}: request\n got: {:?}\nwant: {:?}", q.request, want_req));
        }
        if args.as_object().is_some_and(|m| !m.is_empty())
            && args.get("include").is_none()
            && q.get_total() != case[2].as_u64().unwrap()
        {
            mm.push(format!("user query {args}: total {} want {}", q.get_total(), case[2]));
        }
        let got: Vec<String> = if args.get("fields").is_some() {
            q.get_results().ids().into_iter().map(login_of).collect()
        } else {
            q.get_results().users().into_iter().map(|u| u.user_login).collect()
        };
        let want: Vec<String> = if args.get("fields").is_some() {
            // PHP ran with different auto-increment ids: 1 is admin, then sub1/auth1/ed1.
            vec!["admin".into(), "auth1".into(), "ed1".into(), "sub1".into()]
        } else if args.get("include").is_some() {
            // PHP had no user 2 (auto-increment); here user 2 is sub1.
            vec!["admin".into(), "sub1".into()]
        } else {
            strs(&case[3])
        };
        if got != want {
            mm.push(format!("user query {args}: results {got:?} want {want:?}"));
        }
    }
    report(mm);
}

fn term_row(t: &rf_models::types::Term) -> Value {
    json!([t.name, t.count, t.parent])
}

#[test]
fn terms_match_reference() {
    require_db!();
    let app = app("terms");
    let ctx = ctx_as(&app, 1);
    let exp = fixture("terms");
    let mut mm = Vec::new();
    let (a, _) = terms::wp_insert_term(&ctx, "Alpha", "category", &json!({})).unwrap().unwrap();
    let (b, _) = terms::wp_insert_term(&ctx, "Beta Child", "category", &json!({"parent": a, "description": "Desc <b>x</b>"}))
        .unwrap()
        .unwrap();
    terms::wp_insert_term(&ctx, "Tag One", "post_tag", &json!({})).unwrap().unwrap();
    let dup = terms::wp_insert_term(&ctx, "Alpha", "category", &json!({})).unwrap().unwrap_err();
    if dup.get_error_code() != "term_exists" || dup.get_error_message() != exp["dup"][1].as_str().unwrap() {
        mm.push(format!("dup: {dup:?}"));
    }
    let e = terms::wp_insert_term(&ctx, "", "category", &json!({})).unwrap().unwrap_err();
    if e.get_error_message() != exp["empty"][1].as_str().unwrap() {
        mm.push(format!("empty: {e:?}"));
    }
    let e = terms::wp_insert_term(&ctx, "X", "nope", &json!({})).unwrap().unwrap_err();
    if e.get_error_message() != exp["badtax"][1].as_str().unwrap() {
        mm.push(format!("badtax: {e:?}"));
    }
    let set = terms::wp_set_object_terms(&ctx, 1, &[json!("Tag One"), json!("New Tag")], "post_tag", false).unwrap().unwrap();
    if set.len() != 2 {
        mm.push(format!("set: {set:?}"));
    }
    terms::wp_set_post_categories(&ctx, 1, &[json!(b)], true).unwrap().unwrap();
    let tags: Vec<String> =
        terms::wp_get_post_tags(&ctx, 1, &json!({})).unwrap().unwrap().terms().iter().map(|t| t.name.clone()).collect();
    if tags != strs(&exp["post_tags"]) {
        mm.push(format!("post_tags {tags:?}"));
    }
    let cats = terms::wp_get_post_categories(&ctx, 1, &json!({"fields": "names"})).unwrap().unwrap().to_value();
    if strs(&cats) != strs(&exp["post_cats"]) {
        mm.push(format!("post_cats {cats}"));
    }
    let the: Vec<String> =
        terms::get_the_terms(&ctx, 1, "category").unwrap().unwrap().unwrap_or_default().iter().map(|t| t.name.clone()).collect();
    if the != strs(&exp["the_terms"]) {
        mm.push(format!("the_terms {the:?}"));
    }
    let ch = terms::get_term_children(&ctx, a, "category").unwrap().unwrap();
    if ch.len() as u64 != exp["children"].as_u64().unwrap() {
        mm.push(format!("children {ch:?}"));
    }
    for case in exp["term_query"].as_array().unwrap() {
        let mut args = case[0].clone();
        if args.get("child_of").is_some() {
            args["child_of"] = json!(a);
        }
        let mut q = TermQuery::new();
        let r = q.query(&ctx, &args).unwrap();
        if q.request != case[1].as_str().unwrap() {
            mm.push(format!("term query {args}: request\n got: {:?}\nwant: {:?}", q.request, case[1]));
        }
        let got = match args.get("fields").and_then(Value::as_str) {
            Some("names") => r.to_value(),
            Some("id=>name") => json!(r.to_value().as_object().map(|m| m.values().cloned().collect::<Vec<_>>()).unwrap_or_default()),
            Some("count") => r.to_value(),
            _ => Value::Array(r.terms().iter().map(term_row).collect()),
        };
        // Parent ids differ between runs (auto-increment); compare names/counts and parent != 0.
        let norm = |v: &Value| -> Value {
            match v {
                Value::Array(a) => Value::Array(
                    a.iter()
                        .map(|x| match x {
                            Value::Array(r) if r.len() == 3 => json!([r[0], r[1], r[2].as_u64().unwrap_or(0) != 0]),
                            o => o.clone(),
                        })
                        .collect(),
                ),
                o => o.clone(),
            }
        };
        if norm(&got) != norm(&case[2]) {
            mm.push(format!("term query {args}: results {got} want {}", case[2]));
        }
    }
    terms::wp_update_term(&ctx, b, "category", &json!({"name": "Beta Renamed", "slug": ""})).unwrap().unwrap();
    let slug = terms::get_term(&ctx, b, "").unwrap().unwrap().slug;
    if slug != exp["upd_slug"].as_str().unwrap() {
        mm.push(format!("upd_slug {slug}"));
    }
    let c = terms::get_term(&ctx, 1, "").unwrap().unwrap().count;
    if c as i64 != exp["cat_count_after"].as_i64().unwrap() {
        mm.push(format!("cat_count_after {c}"));
    }
    if terms::get_term_by(&ctx, "slug", &json!("beta-child"), "category").unwrap().is_some() {
        mm.push("term_by_slug should be none".into());
    }
    if terms::term_exists(&ctx, &json!("Alpha"), "category", None).unwrap().map(|t| t.term_id) != Some(a) {
        mm.push("term_exists".into());
    }
    if !terms::wp_delete_term(&ctx, a, "category", &json!({})).unwrap().unwrap() {
        mm.push("delete".into());
    }
    let p = terms::get_term(&ctx, b, "").unwrap().unwrap().parent;
    if p != 0 {
        mm.push(format!("child parent after delete {p}"));
    }
    let n = terms::wp_count_terms(&ctx, &json!({"taxonomy": "category", "hide_empty": false})).unwrap().unwrap();
    if n != exp["count_terms"].as_u64().unwrap() {
        mm.push(format!("count_terms {n}"));
    }
    report(mm);
}

#[test]
fn comments_match_reference() {
    require_db!();
    let app = app("comments");
    let ctx = ctx_as(&app, 1);
    let exp = fixture("comments");
    let mut mm = Vec::new();
    let c1 = comments::get_comment_array(&ctx, 1).unwrap().unwrap();
    for (k, v) in exp["get_comment"].as_object().unwrap() {
        if k.starts_with("comment_date") {
            continue;
        }
        if c1.get(k) != Some(v) {
            mm.push(format!("get_comment.{k}: {:?} want {v}", c1.get(k)));
        }
    }
    let cnt = comments::wp_count_comments(&ctx, 0).unwrap();
    if cnt != exp["count0"] {
        mm.push(format!("count0 {cnt}"));
    }
    let cnt = json!(comments::get_comment_count(&ctx, 1).unwrap());
    if cnt != exp["count1"] {
        mm.push(format!("count1 {cnt}"));
    }
    let id2 = comments::wp_insert_comment(
        &ctx,
        &json!({"comment_post_ID": 1, "comment_author": "Bob", "comment_author_email": "bob@example.com",
            "comment_content": "Hello there", "comment_approved": 0, "comment_date": "2024-01-02 03:04:05",
            "comment_date_gmt": "2024-01-02 03:04:05"}),
    )
    .unwrap();
    let id3 = comments::wp_insert_comment(
        &ctx,
        &json!({"comment_post_ID": 1, "comment_author": "Ann", "comment_content": "Reply", "comment_parent": 1,
            "comment_date": "2024-01-03 03:04:05", "comment_date_gmt": "2024-01-03 03:04:05", "comment_meta": {"k": "v"}}),
    )
    .unwrap();
    assert_eq!((id2, id3), (2, 3), "comment ids");
    let post_count = |ctx: &Ctx| rf_models::posts::get_post(ctx, 1).unwrap().unwrap().comment_count;
    let mut chk = |label: &str, got: Value| {
        if got != exp[label] {
            mm.push(format!("{label}: got {got} want {}", exp[label]));
        }
    };
    chk("meta", comments::get_comment_meta(&ctx, id3, "k", true).unwrap());
    chk("post_count_after_insert", json!(post_count(&ctx)));
    chk("status2", json!(comments::wp_get_comment_status(&ctx, id2).unwrap()));
    chk("set_status", json!(comments::wp_set_comment_status(&ctx, id2, "approve", false).unwrap().unwrap()));
    chk("post_count_after_approve", json!(post_count(&ctx)));
    chk("trash", json!(comments::wp_trash_comment(&ctx, id2).unwrap()));
    chk("trash_meta", comments::get_comment_meta(&ctx, id2, "_wp_trash_meta_status", true).unwrap());
    chk("count_after_trash", comments::wp_count_comments(&ctx, 1).unwrap());
    chk("untrash", json!(comments::wp_untrash_comment(&ctx, id2).unwrap()));
    chk("status_after_untrash", json!(comments::wp_get_comment_status(&ctx, id2).unwrap()));
    chk("spam", json!(comments::wp_spam_comment(&ctx, id2).unwrap()));
    chk("unspam", json!(comments::wp_unspam_comment(&ctx, id2).unwrap()));
    chk(
        "upd",
        json!(
            comments::wp_update_comment(&ctx, &json!({"comment_ID": id2, "comment_content": "Edited", "comment_approved": "hold"}), false)
                .unwrap()
                .unwrap()
        ),
    );
    let c2 = comments::get_comment(&ctx, id2).unwrap().unwrap();
    chk("after_upd", json!([c2.comment_content, c2.comment_approved]));
    chk("page_of", json!(comments::get_page_of_comment(&ctx, id3, &json!({"per_page": 1})).unwrap()));
    for case in exp["comment_query"].as_array().unwrap() {
        let args = &case[0];
        let mut q = CommentQuery::new();
        let r = q.query(&ctx, args).unwrap();
        if q.request != case[1].as_str().unwrap() {
            mm.push(format!("comment query {args}: request\n got: {:?}\nwant: {:?}", q.request, case[1]));
        }
        let got = match &r {
            comments::CommentsResult::Count(n) => json!(n),
            comments::CommentsResult::Ids(i) => json!(i.iter().map(|_| "id").collect::<Vec<_>>()),
            comments::CommentsResult::Threaded(t) => {
                json!(t.iter().map(|c| json!([c.comment.comment_author, c.children.len()])).collect::<Vec<_>>())
            }
            other => json!(
                other
                    .comments()
                    .iter()
                    .map(|c| {
                        let n = comments::comment_get_children(&ctx, c, &json!({})).unwrap().count();
                        json!([c.comment_author, n])
                    })
                    .collect::<Vec<_>>()
            ),
        };
        if got != case[2] {
            mm.push(format!("comment query {args}: results {got} want {}", case[2]));
        }
        if json!([q.found_comments, q.max_num_pages]) != json!([case[3], case[4]]) {
            mm.push(format!("comment query {args}: found {} pages {}", q.found_comments, q.max_num_pages));
        }
    }
    let mut chk = |label: &str, got: Value| {
        if got != exp[label] {
            mm.push(format!("{label}: got {got} want {}", exp[label]));
        }
    };
    chk("del", json!(comments::wp_delete_comment(&ctx, id3, true).unwrap()));
    chk("final_count", json!(post_count(&ctx)));
    chk("max_lengths", json!(comments::wp_get_comment_fields_max_lengths(&ctx)));
    chk(
        "is_email",
        json!(["a@b.co", "bad", "x@-a.com", "x..y@a.com"]
            .iter()
            .map(|e| comments::is_email(&ctx, e).map(Value::String).unwrap_or(Value::Bool(false)))
            .collect::<Vec<_>>()),
    );
    let c1 = comments::get_comment(&ctx, 1).unwrap().unwrap();
    let dupe = comments::wp_allow_comment(
        &ctx,
        &json!({"comment_post_ID": 1, "comment_parent": 0, "comment_author": "A WordPress Commenter",
            "comment_author_email": "wapuu@wordpress.example", "comment_content": c1.comment_content,
            "comment_author_IP": "", "comment_date_gmt": "2024-01-01 00:00:00", "comment_author_url": "",
            "comment_agent": "", "comment_type": "comment"}),
        true,
    )
    .unwrap()
    .unwrap_err();
    chk("allow_dupe", json!([dupe.get_error_code(), dupe.get_error_message(), dupe.get_error_data(None)]));
    report(mm);
}

#[test]
fn new_comment_flow() {
    require_db!();
    let app = app("newcomment");
    let ctx = ctx_as(&app, 0);
    // Anonymous commenter on post 1 (comments open): moderation defaults hold it for review
    // unless previously approved (option comment_previously_approved = 1).
    let r = comments::wp_handle_comment_submission(
        &ctx,
        &json!({"comment_post_ID": "1", "author": "Zed", "email": "zed@example.com", "url": "", "comment": "First!"}),
    )
    .unwrap()
    .unwrap();
    assert_eq!(r.comment_author, "Zed");
    assert_eq!(r.comment_approved, "0");
    assert_eq!(r.comment_type, "comment");
    // Duplicate submission → comment_duplicate (wp_error = true inside submission).
    let e = comments::wp_handle_comment_submission(
        &ctx,
        &json!({"comment_post_ID": "1", "author": "Zed", "email": "zed@example.com", "comment": "First!"}),
    )
    .unwrap()
    .unwrap_err();
    assert_eq!(e.get_error_code(), "comment_duplicate");
    // Missing fields.
    let e = comments::wp_handle_comment_submission(&ctx, &json!({"comment_post_ID": "1", "comment": "x"})).unwrap().unwrap_err();
    assert_eq!(e.get_error_code(), "require_name_email");
    // Draft page 3 → comment_on_draft (anonymous cannot read it).
    let e = comments::wp_handle_comment_submission(
        &ctx,
        &json!({"comment_post_ID": "3", "author": "Zed", "email": "zed@example.com", "comment": "x"}),
    )
    .unwrap()
    .unwrap_err();
    assert!(["comment_closed", "comment_on_draft"].contains(&e.get_error_code()), "{e:?}");
    // Logged-in admin comment is approved and counted.
    let ctx = ctx_as(&app, 1);
    let r = comments::wp_handle_comment_submission(&ctx, &json!({"comment_post_ID": "1", "comment": "Admin says hi"}))
        .unwrap()
        .unwrap();
    assert_eq!(r.comment_approved, "1");
    assert_eq!(r.user_id, 1);
    assert_eq!(rf_models::posts::get_post(&ctx, 1).unwrap().unwrap().comment_count, 2);
    assert!(comments::comments_open(&ctx, 1).unwrap());
    assert!(!comments::comments_open(&ctx, 2).unwrap());
}
