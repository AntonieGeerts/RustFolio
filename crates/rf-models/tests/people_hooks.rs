//! Action sequences of the people/taxonomy API compared with the reference WordPress.
//!
//! `tests/fixtures/people_hooks.php` records (through the `all` hook) every action of
//! the term/user/comment APIs fired by a series of calls; its output is
//! `tests/fixtures/people_hooks_expected.txt`. Here the same calls run with a recorder on
//! each of those action names. Needs the dev MySQL; skipped otherwise.

use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{Ctx, Value, json};
use rf_models::comments;
use rf_models::terms;
use rf_models::users;
use std::cell::RefCell;
use std::collections::BTreeSet;

thread_local! {
    static REC: RefCell<(bool, Vec<String>)> = const { RefCell::new((false, Vec::new())) };
}

const STATIC: &[&str] = &[
    "add_term_relationship", "add_user_role", "added_term_relationship", "clean_comment_cache", "clean_object_term_cache",
    "clean_taxonomy_cache", "clean_term_cache", "clean_user_cache", "comment_post", "create_term", "created_term",
    "delete_comment", "delete_term", "delete_term_relationships", "delete_term_taxonomy", "deleted_comment",
    "deleted_term_relationships", "deleted_term_taxonomy", "edit_comment", "edit_term", "edit_term_taxonomies",
    "edit_term_taxonomy", "edit_terms", "edited_term", "edited_term_taxonomies", "edited_term_taxonomy", "edited_terms",
    "pre_delete_term", "profile_update", "remove_user_role", "saved_term", "set_object_terms", "set_user_role",
    "spam_comment", "spammed_comment", "split_shared_term", "transition_comment_status", "trash_comment",
    "trashed_comment", "unspam_comment", "unspammed_comment", "untrash_comment", "untrashed_comment", "update_term_count",
    "user_register", "wp_insert_comment", "wp_set_comment_status", "wp_set_password", "wp_update_comment_count",
    "wp_update_user", "delete_user", "deleted_user", "wp_delete_user", "comment_duplicate_trigger",
    "wp_check_comment_disallowed_list", "pre_comment_on_post", "delete_postmeta", "deleted_postmeta",
];

fn hk(out: &mut Vec<String>, label: &str) {
    let hooks = REC.with(|r| std::mem::take(&mut r.borrow_mut().1));
    out.push(serde_json::to_string(&json!([label, hooks.join(",")])).unwrap());
}

#[test]
fn people_hooks_match_reference() {
    if rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_err() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let expected: Vec<&str> = include_str!("fixtures/people_hooks_expected.txt").lines().collect();
    // Every action name the reference fired, plus the static list.
    let mut names: BTreeSet<String> = STATIC.iter().map(|s| s.to_string()).collect();
    for l in &expected {
        let v: Value = serde_json::from_str(l).unwrap();
        for n in v[1].as_str().unwrap().split(',').filter(|s| !s.is_empty()) {
            names.insert(n.to_string());
        }
    }
    for t in ["category", "post_tag"] {
        for p in ["create", "created", "edit", "edited", "delete", "saved"] {
            names.insert(format!("{p}_{t}"));
        }
    }
    for m in ["user", "term", "comment"] {
        for p in ["add", "added", "update", "updated", "delete", "deleted"] {
            names.insert(format!("{p}_{m}_meta"));
        }
    }
    let mut b = test_builder("rf_test_models_people_hooks");
    rf_models::register(&mut b);
    for n in &names {
        let tag = n.clone();
        b.hooks.add_action(n, "test_recorder", i32::MIN, move |_ctx, _args| {
            REC.with(|r| {
                let mut r = r.borrow_mut();
                if r.0 {
                    r.1.push(tag.clone());
                }
            });
        });
    }
    let app = b.build();
    let ctx = Ctx::cli(app);
    users::wp_set_current_user(&ctx, 1);
    let ctx = &ctx;
    let mut out = Vec::new();
    REC.with(|r| r.borrow_mut().0 = true);

    let (cat, _) = terms::wp_insert_term(ctx, "HookCat", "category", &json!({})).unwrap().unwrap();
    hk(&mut out, "insert_cat");
    let (tag, _) = terms::wp_insert_term(ctx, "HookTag", "post_tag", &json!({"description": "d"})).unwrap().unwrap();
    hk(&mut out, "insert_tag");
    terms::wp_update_term(ctx, cat, "category", &json!({"name": "HookCat2"})).unwrap().unwrap();
    hk(&mut out, "update_cat");
    terms::add_term_meta(ctx, cat, "k", json!("v"), false).unwrap().unwrap();
    terms::update_term_meta(ctx, cat, "k", json!("v2"), &json!("")).unwrap().unwrap();
    terms::delete_term_meta(ctx, cat, "k", &json!("")).unwrap();
    hk(&mut out, "term_meta");
    terms::wp_set_object_terms(ctx, 1, &[json!(tag)], "post_tag", false).unwrap().unwrap();
    hk(&mut out, "set_terms");
    terms::wp_set_object_terms(ctx, 1, &[json!(tag)], "post_tag", true).unwrap().unwrap();
    hk(&mut out, "set_terms_again");
    terms::wp_remove_object_terms(ctx, 1, &[json!(tag)], "post_tag").unwrap().unwrap();
    hk(&mut out, "remove_terms");
    terms::wp_set_object_terms(ctx, 1, &[json!(tag)], "post_tag", false).unwrap().unwrap();
    hk(&mut out, "set_terms2");
    terms::wp_delete_term(ctx, cat, "category", &json!({})).unwrap().unwrap();
    hk(&mut out, "delete_cat");
    terms::wp_delete_term(ctx, tag, "post_tag", &json!({})).unwrap().unwrap();
    hk(&mut out, "delete_tag");
    let uid = users::wp_insert_user(
        ctx,
        &json!({"user_login": "hooky", "user_pass": "x", "user_email": "hooky@example.com", "role": "author"}),
    )
    .unwrap()
    .unwrap();
    hk(&mut out, "insert_user");
    users::wp_update_user(ctx, &json!({"ID": uid, "display_name": "Hooky"})).unwrap().unwrap();
    hk(&mut out, "update_user");
    let mut u = users::get_userdata(ctx, uid).unwrap().unwrap();
    users::user_add_role(ctx, &mut u, "editor").unwrap();
    hk(&mut out, "add_role");
    users::user_remove_role(ctx, &mut u, "author").unwrap();
    hk(&mut out, "remove_role");
    users::user_set_role(ctx, &mut u, "subscriber").unwrap();
    hk(&mut out, "set_role");
    users::user_add_cap(ctx, &mut u, "xcap", true).unwrap();
    hk(&mut out, "add_cap");
    users::update_user_meta(ctx, uid, "foo", json!("bar")).unwrap();
    users::update_user_meta(ctx, uid, "foo", json!("baz")).unwrap();
    users::delete_user_meta(ctx, uid, "foo", None).unwrap();
    hk(&mut out, "user_meta");
    let cid = comments::wp_insert_comment(
        ctx,
        &json!({"comment_post_ID": 1, "comment_author": "H", "comment_content": "hook", "comment_approved": 0,
            "comment_date": "2024-01-01 00:00:00", "comment_date_gmt": "2024-01-01 00:00:00"}),
    )
    .unwrap();
    hk(&mut out, "insert_comment");
    comments::wp_set_comment_status(ctx, cid, "approve", false).unwrap().unwrap();
    hk(&mut out, "approve");
    comments::wp_set_comment_status(ctx, cid, "hold", false).unwrap().unwrap();
    hk(&mut out, "hold");
    comments::wp_update_comment(ctx, &json!({"comment_ID": cid, "comment_content": "hook2"}), false).unwrap().unwrap();
    hk(&mut out, "update_comment");
    comments::wp_trash_comment(ctx, cid).unwrap();
    hk(&mut out, "trash");
    comments::wp_untrash_comment(ctx, cid).unwrap();
    hk(&mut out, "untrash");
    comments::wp_spam_comment(ctx, cid).unwrap();
    hk(&mut out, "spam");
    comments::wp_unspam_comment(ctx, cid).unwrap();
    hk(&mut out, "unspam");
    comments::add_comment_meta(ctx, cid, "a", json!("b"), false).unwrap();
    hk(&mut out, "comment_meta");
    comments::wp_delete_comment(ctx, cid, true).unwrap();
    hk(&mut out, "delete_comment");
    let new = json!({"comment_post_ID": 1, "comment_author": "N", "comment_author_email": "n@example.com", "comment_author_url": "",
        "comment_content": "new hook", "comment_type": "", "comment_parent": 0, "user_id": 0, "comment_author_IP": "127.0.0.1",
        "comment_agent": "UA", "comment_date": "2024-02-01 10:00:00", "comment_date_gmt": "2024-02-01 10:00:00"});
    let nid = comments::wp_new_comment(ctx, &new, false).unwrap().unwrap();
    hk(&mut out, "new_comment");
    let mut dup = new.clone();
    let m = dup.as_object_mut().unwrap();
    m.shift_remove("comment_date");
    m.shift_remove("comment_date_gmt");
    let _ = comments::wp_new_comment(ctx, &dup, true).unwrap();
    hk(&mut out, "dup_comment");
    comments::wp_delete_comment(ctx, nid, false).unwrap();
    hk(&mut out, "delete_comment_soft");
    users::wp_delete_user(ctx, uid, Some(1)).unwrap();
    hk(&mut out, "delete_user");
    REC.with(|r| r.borrow_mut().0 = false);

    let mut bad = 0;
    for (i, want) in expected.iter().enumerate() {
        let got = out.get(i).map(String::as_str).unwrap_or("<missing>");
        if serde_json::from_str::<Value>(got).ok() != serde_json::from_str::<Value>(want).ok() {
            bad += 1;
            eprintln!("line {}:\n  got:      {got}\n  expected: {want}", i + 1);
        }
    }
    assert_eq!(out.len(), expected.len(), "line count");
    assert_eq!(bad, 0, "hook sequences differ from the reference");
}
