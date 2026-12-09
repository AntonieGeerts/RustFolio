//! Comments controller vs PHP.
mod common;
use common::*;
use rf_core::json;

const DATES: &[&str] = &[r#""date(_gmt)?":"[0-9T:-]+""#];

#[test]
fn comments_read_matches_php() {
    let db = "rf_test_rest_comments_read";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(&app, db, user, &Req::get("/wp/v2/comments"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/comments/1"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/comments/1").query(json!({"context": "edit"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/comments")
                .query(json!({"post": [1], "orderby": "id", "order": "asc"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/comments").query(json!({"status": "hold"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/comments").query(json!({"post": [0]})),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/comments/42"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/comments").query(json!({"per_page": 1, "page": 2})),
            &[],
        );
    }
}

#[test]
fn comments_write_matches_php() {
    let db = "rf_test_rest_comments_write";
    let Some(app) = boot(db, |_| {}) else { return };
    // Anonymous create is refused by default.
    check(
        &app,
        db,
        0,
        &Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": "Hi"})),
        &[],
    );
    // Admin create: PHP first, then remove it and reset the auto increment, then Rust.
    let req = Req::new("POST", "/wp/v2/comments")
        .body(json!({"post": 1, "content": "Hello <b>there</b>", "parent": 1}));
    let p = php_rest(db, 1, &req);
    let pv: rf_core::Value = serde_json::from_str(&p).unwrap();
    let id = pv["data"]["id"].as_u64().unwrap();
    php(
        db,
        1,
        &format!(
            "wp_delete_comment({id}, true); global $wpdb; $wpdb->query(\"ALTER TABLE $wpdb->comments AUTO_INCREMENT = {id}\");"
        ),
    );
    let r = rust_rest(&app, 1, &req);
    assert_same("POST /wp/v2/comments", &p, &r, DATES);
    // Empty content.
    check(
        &app,
        db,
        1,
        &Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": ""})),
        &[],
    );
    // Invalid post.
    check(
        &app,
        db,
        1,
        &Req::new("POST", "/wp/v2/comments").body(json!({"post": 999, "content": "x"})),
        &[],
    );
    // Update content + status.
    check(
        &app,
        db,
        1,
        &Req::new("POST", &format!("/wp/v2/comments/{id}"))
            .body(json!({"content": "Changed", "status": "hold"})),
        DATES,
    );
    check(
        &app,
        db,
        1,
        &Req::new("POST", &format!("/wp/v2/comments/{id}")).body(json!({"status": "approved"})),
        DATES,
    );
    // Change type is refused.
    check(
        &app,
        db,
        1,
        &Req::new("POST", &format!("/wp/v2/comments/{id}")).body(json!({"type": "pingback"})),
        &[],
    );
    // Anonymous cannot edit.
    check(
        &app,
        db,
        0,
        &Req::new("POST", &format!("/wp/v2/comments/{id}")).body(json!({"content": "x"})),
        &[],
    );
    // Parent comment now has children link.
    check(&app, db, 1, &Req::get("/wp/v2/comments/1"), &[]);
    // Trash (Rust), then compare the trashed comment read and the "already trashed" error.
    let r = rust_rest(
        &app,
        1,
        &Req::new("DELETE", &format!("/wp/v2/comments/{id}")),
    );
    assert!(r.contains("\"status\":\"trash\""), "{r}");
    check(
        &app,
        db,
        1,
        &Req::new("DELETE", &format!("/wp/v2/comments/{id}")),
        &[],
    );
    check(
        &app,
        db,
        1,
        &Req::get(&format!("/wp/v2/comments/{id}")).query(json!({"context": "edit"})),
        DATES,
    );
}
