//! Cache priming that WordPress relies on (roadmap quick win 8): `get_post_format()` and
//! `has_post_format()` read the post's terms through `get_the_terms()` / `has_term()`, i.e.
//! from the object-term cache primed by `WP_Query` (no SQL per call), and honour the
//! `get_the_terms` filter like WordPress.

use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{Ctx, json};
use rf_models::{posts, terms, users};

#[test]
fn post_format_reads_the_object_term_cache() {
    if rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_err() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let mut b = test_builder("rf_test_models_perf_priming");
    rf_models::register(&mut b);
    let app = b.build();
    let ctx = Ctx::cli(app.clone());
    users::wp_set_current_user(&ctx, 1);
    let ins = |title: &str| {
        posts::insert::wp_insert_post(&ctx, &json!({"post_title": title, "post_status": "publish", "post_author": 1}), true)
            .unwrap()
            .unwrap()
    };
    let aside = ins("Aside post");
    let plain = ins("Standard post");
    assert!(posts::formats::set_post_format(&ctx, aside, "aside").unwrap().unwrap());

    // A fresh request: nothing cached yet, the first call loads the terms, later ones are free.
    let ctx = Ctx::cli(app.clone());
    assert_eq!(posts::formats::get_post_format(&ctx, aside).unwrap().as_deref(), Some("aside"));
    let before = ctx.db().num_queries();
    assert_eq!(posts::formats::get_post_format(&ctx, aside).unwrap().as_deref(), Some("aside"));
    assert!(posts::formats::has_post_format(&ctx, &["aside"], aside).unwrap());
    assert!(posts::formats::has_post_format(&ctx, &[], aside).unwrap());
    assert!(!posts::formats::has_post_format(&ctx, &["video"], aside).unwrap());
    assert_eq!(ctx.db().num_queries(), before, "post format served from the object-term cache");

    // Primed the way WP_Query does (update_object_term_cache): zero queries for both posts.
    let ctx = Ctx::cli(app.clone());
    posts::_prime_post_caches(&ctx, &[aside, plain], false).unwrap();
    terms::update_object_term_cache(&ctx, &[aside, plain], "post").unwrap();
    let before = ctx.db().num_queries();
    assert_eq!(posts::formats::get_post_format(&ctx, aside).unwrap().as_deref(), Some("aside"));
    assert_eq!(posts::formats::get_post_format(&ctx, plain).unwrap(), None);
    assert!(!posts::formats::has_post_format(&ctx, &[], plain).unwrap());
    assert_eq!(ctx.db().num_queries(), before, "primed by update_object_term_cache");

    // Pages do not support post formats.
    assert_eq!(posts::formats::get_post_format(&ctx, 2).unwrap(), None);
    // Unknown posts.
    assert_eq!(posts::formats::get_post_format(&ctx, 999_999).unwrap(), None);
    assert!(!posts::formats::has_post_format(&ctx, &[], 999_999).unwrap());

    // The get_the_terms filter is applied (WordPress: get_post_format() → get_the_terms()).
    rf_core::hooks::add_filter(&ctx, "get_the_terms", "t", 10, |_, _v, _| json!([]));
    assert_eq!(posts::formats::get_post_format(&ctx, aside).unwrap(), None);
}
