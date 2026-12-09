//! Types, statuses, taxonomies controllers vs PHP.
mod common;
use common::*;
use rf_core::json;

#[test]
fn types_statuses_taxonomies_match_php() {
    let db = "rf_test_rest_types";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(&app, db, user, &Req::get("/wp/v2/types"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/types/post"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/types/page").query(json!({"context": "edit"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/types").query(json!({"context": "edit"})),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/types/nope"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/statuses"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/statuses").query(json!({"context": "edit"})),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/statuses/publish"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/statuses/draft"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/statuses/nope"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/taxonomies"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/taxonomies").query(json!({"type": "post"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/taxonomies").query(json!({"context": "edit"})),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/taxonomies/category"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/taxonomies/post_tag").query(json!({"context": "edit"})),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/taxonomies/nav_menu"), &[]);
    }
}
