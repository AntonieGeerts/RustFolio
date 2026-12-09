//! Post-format term names (`_post_format_get_term`, `_post_format_get_terms`,
//! `_post_format_wp_get_object_terms`), compared with the reference WordPress
//! (`tests/fixtures/people_post_formats.php` → `people_post_formats_expected.txt`).

use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{Ctx, Value, json};
use rf_models::terms::query::TermsResult;
use rf_models::types::Term;
use rf_models::{posts, terms, users};

fn names(r: &TermsResult) -> Value {
    match r {
        TermsResult::Terms(ts) => json!(ts.iter().map(|t| json!([t.taxonomy, t.slug, t.name])).collect::<Vec<_>>()),
        TermsResult::IdMap(m) => json!(m.values().cloned().collect::<Vec<_>>()),
        other => other.to_value(),
    }
}

fn list(ts: &[Term]) -> Value {
    names(&TermsResult::Terms(ts.to_vec()))
}

#[test]
fn post_format_names_match_reference() {
    if rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_err() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let mut b = test_builder("rf_test_models_people_post_formats");
    rf_models::register(&mut b);
    let app = b.build();
    let ctx = Ctx::cli(app);
    users::wp_set_current_user(&ctx, 1);
    let ctx = &ctx;
    let ins = |title: &str| {
        posts::insert::wp_insert_post(ctx, &json!({"post_title": title, "post_status": "publish", "post_author": 1}), true)
            .unwrap()
            .unwrap()
    };
    let p1 = ins("P1");
    let p2 = ins("P2");
    posts::formats::set_post_format(ctx, p1, "aside").unwrap().unwrap();
    posts::formats::set_post_format(ctx, p2, "gallery").unwrap().unwrap();
    let (cat, _) = terms::wp_insert_term(ctx, "post-format-video", "category", &json!({})).unwrap().unwrap();
    let gt = |args: Value| names(&terms::get_terms(ctx, &args).unwrap().unwrap());
    let mut out: Vec<Value> = Vec::new();
    out.push(json!(["format", posts::formats::get_post_format(ctx, p1).unwrap(), posts::formats::get_post_format(ctx, p2).unwrap()]));
    out.push(json!(["all", gt(json!({"taxonomy": "post_format", "hide_empty": false}))]));
    out.push(json!(["names", gt(json!({"taxonomy": "post_format", "hide_empty": false, "fields": "names"}))]));
    out.push(json!(["mixed_names", gt(json!({"taxonomy": ["category", "post_format"], "hide_empty": false, "fields": "names", "orderby": "name"}))]));
    out.push(json!(["mixed_all", gt(json!({"taxonomy": ["category", "post_format"], "hide_empty": false, "orderby": "name"}))]));
    out.push(json!(["slugs", gt(json!({"taxonomy": "post_format", "hide_empty": false, "fields": "slugs"}))]));
    out.push(json!(["id_name", gt(json!({"taxonomy": "post_format", "hide_empty": false, "fields": "id=>name"}))]));
    out.push(json!(["cat_only", gt(json!({"taxonomy": "category", "hide_empty": false, "fields": "names", "orderby": "name"}))]));
    let ot = |args: Value| names(&terms::wp_get_object_terms(ctx, &[p1, p2], &["post_format"], &args).unwrap().unwrap());
    out.push(json!(["obj_terms", ot(json!({}))]));
    out.push(json!(["obj_names", ot(json!({"fields": "names"}))]));
    out.push(json!(["the_terms", list(&terms::get_the_terms(ctx, p1, "post_format").unwrap().unwrap().unwrap())]));
    let t = terms::get_term_by(ctx, "slug", &json!("post-format-aside"), "post_format").unwrap().unwrap();
    out.push(json!(["get_term_by", t.name]));
    out.push(json!([
        "get_term",
        terms::get_term(ctx, t.term_id, "").unwrap().unwrap().name,
        terms::get_term(ctx, t.term_id, "post_format").unwrap().unwrap().name
    ]));
    out.push(json!(["cat_term", terms::get_term(ctx, cat, "").unwrap().unwrap().name]));
    let got: Vec<String> = out.iter().map(|v| serde_json::to_string(v).unwrap()).collect();
    let expected: Vec<&str> = include_str!("fixtures/people_post_formats_expected.txt").lines().collect();
    for (i, (g, e)) in got.iter().zip(&expected).enumerate() {
        assert_eq!(g, e, "line {}", i + 1);
    }
    assert_eq!(got.len(), expected.len());
}
