//! `map_meta_cap()` / `user_can()` with a custom post type (`book`, mapped meta caps;
//! `memo`, unmapped) and custom taxonomies (`genre` with custom caps and a default term,
//! `topic` with the defaults), compared with the reference WordPress
//! (`tests/fixtures/people_custom_caps.php` → `people_custom_caps_expected.txt`).

use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{Ctx, Value, json};
use rf_models::{capabilities, post_types, posts, taxonomies, terms, users};
use std::collections::HashMap;

#[test]
fn custom_type_caps_match_reference() {
    if rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_err() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let mut b = test_builder("rf_test_models_people_custom_caps");
    rf_models::register(&mut b);
    post_types::register_post_type(
        &mut b,
        "book",
        json!({"public": true, "capability_type": ["book", "books"], "map_meta_cap": true, "supports": ["title", "author"]}),
    )
    .unwrap();
    post_types::register_post_type(&mut b, "memo", json!({"public": false, "capability_type": "memo", "map_meta_cap": false})).unwrap();
    let app = b.build();
    let ctx = Ctx::cli(app);
    users::wp_set_current_user(&ctx, 1);
    let ctx = &ctx;
    taxonomies::register_taxonomy(
        ctx,
        "genre",
        &json!("book"),
        &json!({"hierarchical": true, "capabilities": {"manage_terms": "manage_genres", "edit_terms": "edit_genres",
            "delete_terms": "delete_genres", "assign_terms": "assign_genres"}, "default_term": {"name": "Fiction", "slug": "fiction"}}),
    )
    .unwrap();
    taxonomies::register_taxonomy(ctx, "topic", &json!("memo"), &json!({})).unwrap();
    let mut out: Vec<Value> = Vec::new();
    let ed = users::wp_insert_user(ctx, &json!({"user_login": "bookie", "user_pass": "x", "role": "author"})).unwrap().unwrap();
    let mut u = users::get_userdata(ctx, ed).unwrap().unwrap();
    for c in ["edit_books", "edit_published_books", "publish_books", "read_private_books", "manage_genres", "assign_genres", "edit_memo", "read"] {
        users::user_add_cap(ctx, &mut u, c, true).unwrap();
    }
    let other = users::wp_insert_user(ctx, &json!({"user_login": "other", "user_pass": "x", "role": "editor"})).unwrap().unwrap();
    let ins = |ty: &str, title: &str, st: &str, author: u64| {
        posts::insert::wp_insert_post(ctx, &json!({"post_type": ty, "post_title": title, "post_status": st, "post_author": author}), true)
            .unwrap()
            .unwrap()
    };
    let b1 = ins("book", "B1", "publish", ed);
    let b2 = ins("book", "B2", "private", other);
    let b3 = ins("book", "B3", "draft", other);
    let m1 = ins("memo", "M1", "publish", ed);
    let fic = rf_core::options::get_option_i64(ctx, "default_term_genre") as u64;
    let (g, _) = terms::wp_insert_term(ctx, "Sci", "genre", &json!({})).unwrap().unwrap();
    let (t, _) = terms::wp_insert_term(ctx, "T", "topic", &json!({})).unwrap().unwrap();
    let ft = terms::get_term(ctx, fic, "").unwrap().unwrap();
    out.push(json!(["default_term", ft.name, ft.slug]));
    let tax_cap = |n: &str| json!(taxonomies::get_taxonomy(ctx, n).unwrap().cap);
    out.push(json!(["tax", tax_cap("genre"), tax_cap("topic")]));
    let pt_cap = |n: &str| json!(post_types::get_post_type_object(ctx, n).unwrap().cap);
    out.push(json!(["pt_cap", pt_cap("book"), pt_cap("memo")]));
    let labels: HashMap<u64, &str> = [(b1, "b1"), (b2, "b2"), (b3, "b3"), (m1, "m1"), (g, "g"), (fic, "fic"), (t, "t")].into_iter().collect();
    for (who, uid) in [("bookie", ed), ("other", other), ("admin", 1)] {
        let cases: Vec<(&str, Vec<Value>)> = vec![
            ("edit_post", vec![json!(b1)]),
            ("edit_post", vec![json!(b2)]),
            ("edit_post", vec![json!(b3)]),
            ("delete_post", vec![json!(b1)]),
            ("delete_post", vec![json!(b2)]),
            ("read_post", vec![json!(b2)]),
            ("read_post", vec![json!(b3)]),
            ("publish_post", vec![json!(b3)]),
            ("edit_book", vec![json!(b1)]),
            ("delete_book", vec![json!(b3)]),
            ("read_book", vec![json!(b2)]),
            ("edit_post", vec![json!(m1)]),
            ("read_post", vec![json!(m1)]),
            ("delete_post", vec![json!(m1)]),
            ("edit_memo", vec![json!(m1)]),
            ("edit_term", vec![json!(g)]),
            ("delete_term", vec![json!(fic)]),
            ("delete_term", vec![json!(g)]),
            ("assign_term", vec![json!(g)]),
            ("edit_term", vec![json!(t)]),
            ("edit_books", vec![]),
            ("edit_post_meta", vec![json!(b1), json!("foo")]),
            ("edit_block_binding", vec![json!({"post": {"ID": b1}})]),
        ];
        for (cap, args) in cases {
            let label: Vec<Value> = args
                .iter()
                .map(|a| match a {
                    Value::Object(_) => json!("obj"),
                    Value::Number(n) => labels.get(&n.as_u64().unwrap()).map(|l| json!(l)).unwrap_or(a.clone()),
                    other => other.clone(),
                })
                .collect();
            let mm = capabilities::map_meta_cap(ctx, cap, uid, &args);
            let can = capabilities::user_can(ctx, uid, cap, &args);
            out.push(json!([who, cap, label, mm, can]));
        }
    }
    let expected: Vec<&str> = include_str!("fixtures/people_custom_caps_expected.txt").lines().collect();
    let mut bad = 0;
    for (i, want) in expected.iter().enumerate() {
        let got = out.get(i).cloned().unwrap_or(Value::Null);
        let w: Value = serde_json::from_str(want).unwrap();
        if got != w {
            bad += 1;
            eprintln!("line {}:\n  got:      {got}\n  expected: {w}", i + 1);
        }
    }
    assert_eq!(out.len(), expected.len(), "line count");
    assert_eq!(bad, 0, "custom capability mapping differs from the reference");
}
