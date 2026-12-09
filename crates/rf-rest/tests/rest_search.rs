//! Search controller vs PHP.
mod common;
use common::*;
use rf_core::json;

#[test]
fn search_matches_php() {
    let db = "rf_test_rest_search";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(&app, db, user, &Req::get("/wp/v2/search"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search").query(json!({"search": "hello"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search").query(json!({"search": "sample", "subtype": "page"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search").query(json!({"type": "term"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search").query(json!({"type": "term", "search": "uncat"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search").query(json!({"type": "post-format"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search").query(json!({"type": "nope"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search").query(json!({"page": 5})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/search")
                .query(json!({"per_page": 1, "_embed": "1"}))
                .embed(json!(true)),
            &[],
        );
    }
}
