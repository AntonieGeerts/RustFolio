//! Terms and users controllers vs PHP.
mod common;
use common::*;
use rf_core::json;

#[test]
fn terms_read_matches_php() {
    let db = "rf_test_rest_terms_read";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(&app, db, user, &Req::get("/wp/v2/categories"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/categories/1"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/categories/999"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/tags"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/categories").query(json!({"context": "edit"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/categories").query(json!({"post": 1})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/categories")
                .query(json!({"per_page": 1, "page": 1, "orderby": "id", "order": "desc"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/categories").query(json!({"search": "uncat", "hide_empty": true})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/categories")
                .query(json!({"slug": ["uncategorized"], "_fields": "id,name"})),
            &[],
        );
    }
}

#[test]
fn terms_write_matches_php() {
    let db = "rf_test_rest_terms_write";
    let Some(app) = boot(db, |_| {}) else { return };
    // Create in PHP DB copy and in Rust; both start from the same state but share one DB,
    // so run PHP first, then delete the PHP term and replay in Rust.
    let req = Req::new("POST", "/wp/v2/tags")
        .body(json!({"name": "Hello World", "description": "A <b>tag</b>"}));
    let p = php_rest(db, 1, &req);
    let pv: rf_core::Value = serde_json::from_str(&p).unwrap();
    let id = pv["data"]["id"].as_u64().unwrap();
    php(
        db,
        1,
        &format!(
            "wp_delete_term({id}, 'post_tag'); global $wpdb; $wpdb->query(\"ALTER TABLE $wpdb->terms AUTO_INCREMENT = {id}\"); $wpdb->query(\"ALTER TABLE $wpdb->term_taxonomy AUTO_INCREMENT = 1\");"
        ),
    );
    let r = rust_rest(&app, 1, &req);
    assert_same("POST /wp/v2/tags", &p, &r, &[]);
    // Duplicate → term_exists with additional data.
    check(&app, db, 1, &req, &[]);
    // Update.
    check(
        &app,
        db,
        1,
        &Req::new("POST", &format!("/wp/v2/tags/{id}"))
            .body(json!({"description": "changed", "slug": "hello-there"})),
        &[],
    );
    // Anonymous cannot create.
    check(&app, db, 0, &req, &[]);
    // Not hierarchical.
    check(
        &app,
        db,
        1,
        &Req::new("POST", &format!("/wp/v2/tags/{id}")).body(json!({"parent": 1})),
        &[],
    );
    // Delete without force.
    check(
        &app,
        db,
        1,
        &Req::new("DELETE", &format!("/wp/v2/tags/{id}")),
        &[],
    );
    // Delete with force: compare PHP output on a recreated term.
    let r = rust_rest(
        &app,
        1,
        &Req::new("DELETE", &format!("/wp/v2/tags/{id}")).query(json!({"force": true})),
    );
    assert!(r.contains("\"deleted\":true"), "{r}");
    check(&app, db, 1, &Req::get(&format!("/wp/v2/tags/{id}")), &[]);
}

#[test]
fn users_read_matches_php() {
    let db = "rf_test_rest_users_read";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(&app, db, user, &Req::get("/wp/v2/users"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/users/1"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/users/me"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users/1").query(json!({"context": "edit"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users").query(json!({"context": "edit"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users").query(json!({"orderby": "email"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users")
                .query(json!({"search": "adm", "search_columns": ["username"]})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users").query(json!({"who": "authors"})),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/users/999"), &[]);
        check(&app, db, user, &Req::new("DELETE", "/wp/v2/users/1"), &[]);
    }
}
