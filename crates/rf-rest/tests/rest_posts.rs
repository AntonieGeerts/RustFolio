//! Posts / pages controllers vs PHP.
mod common;
use common::*;
use rf_core::{Value, json};

/// Layout support classes come from rf-supports (wave 2), not installed in these tests.
const LAYOUT: &[&str] = &[r#"wp-block-quote( is-layout-flow wp-block-quote-is-layout-flow)?"#];

#[test]
fn single_post_matches_php() {
    let db = "rf_test_rest_posts_single";
    let Some(app) = boot(db, |_| {}) else { return };
    check(&app, db, 0, &Req::get("/wp/v2/posts/1"), &[]);
    check(&app, db, 1, &Req::get("/wp/v2/posts/1"), &[]);
    check(
        &app,
        db,
        1,
        &Req::get("/wp/v2/posts/1").query(json!({"context": "edit"})),
        &[],
    );
}

#[test]
fn posts_collections_match_php() {
    let db = "rf_test_rest_posts_coll";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        for q in [
            json!({}),
            json!({"per_page": 1}),
            json!({"per_page": 1, "page": 3}),
            json!({"search": "hello"}),
            json!({"orderby": "title", "order": "asc"}),
            json!({"status": "draft"}),
            json!({"status": ["publish", "draft"]}),
            json!({"categories": [1]}),
            json!({"tags": [999]}),
            json!({"author": [1]}),
            json!({"_fields": "id,title,link"}),
            json!({"slug": "hello-world"}),
            json!({"include": [1, 2], "orderby": "include"}),
            json!({"orderby": "relevance"}),
            json!({"after": "2000-01-01T00:00:00"}),
            json!({"before": "not-a-date"}),
            json!({"per_page": 500}),
            json!({"context": "edit"}),
            json!({"sticky": true}),
        ] {
            check(&app, db, user, &Req::get("/wp/v2/posts").query(q), LAYOUT);
        }
        check(&app, db, user, &Req::get("/wp/v2/pages"), LAYOUT);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/pages").query(json!({"status": "draft", "context": "edit"})),
            LAYOUT,
        );
        check(&app, db, user, &Req::get("/wp/v2/pages/2"), LAYOUT);
        check(&app, db, user, &Req::get("/wp/v2/pages/3"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/pages/1"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/posts/2"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/posts/1").embed(json!(true)),
            &[],
        );
        check(&app, db, user, &Req::new("HEAD", "/wp/v2/posts"), &[]);
        check(&app, db, user, &Req::new("OPTIONS", "/wp/v2/posts"), &[]);
        check(&app, db, user, &Req::new("OPTIONS", "/wp/v2/pages/2"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/media"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/blocks"), &[]);
    }
}

#[test]
fn index_and_namespaces_match_php() {
    let db = "rf_test_rest_index";
    let Some(app) = boot(db, |_| {}) else { return };
    // Wave-3 controllers (themes, plugins, widgets, templates...) are bridged, so only
    // compare the index's own fields and a namespace natively served.
    for user in [0, 1] {
        let p: Value = serde_json::from_str(&php_rest(db, user, &Req::get("/"))).unwrap();
        let r: Value = serde_json::from_str(&rust_rest(&app, user, &Req::get("/"))).unwrap();
        assert_eq!(p["status"], r["status"]);
        // Every route served natively must describe itself exactly like PHP's.
        let (pr, rr) = (
            p["data"]["routes"].as_object().unwrap(),
            r["data"]["routes"].as_object().unwrap(),
        );
        for (route, v) in rr {
            // nav_menu_item autosaves: the parent WP_REST_Menu_Items_Controller is a wave-3
            // bridge (`RestBridges::parent_controllers`), absent here.
            if route.starts_with("/wp/v2/menu-items") {
                continue;
            }
            let pv = pr
                .get(route)
                .unwrap_or_else(|| panic!("route {route} not in PHP"));
            assert_same(
                &format!("index route {route} (user {user})"),
                &rf_core::util::wp_json_encode(pv),
                &rf_core::util::wp_json_encode(v),
                &[],
            );
        }
        let missing: Vec<&String> = pr.keys().filter(|k| !rr.contains_key(*k)).collect();
        eprintln!("routes served by bridged (wave-3) controllers: {missing:?}");
        // The rest of the index, without the routes and the bridged namespaces.
        let strip = |v: &Value| {
            let mut d = v["data"].clone();
            d.as_object_mut().unwrap().shift_remove("routes");
            d["namespaces"] = json!(["oembed/1.0", "wp/v2"]);
            rf_core::util::wp_json_encode(&d)
        };
        assert_same("index", &strip(&p), &strip(&r), &[]);
    }
    check(&app, db, 0, &Req::get("/nope"), &[]);
    check(&app, db, 0, &Req::get("/wp/v2/nope"), &[]);
    check(&app, db, 0, &Req::new("PATCH", "/wp/v2/types"), &[]);
    check(&app, db, 0, &Req::get("/oembed/1.0"), &[]);
}

#[test]
fn settings_match_php() {
    let db = "rf_test_rest_settings";
    let Some(app) = boot(db, |_| {}) else { return };
    check(&app, db, 0, &Req::get("/wp/v2/settings"), &[]);
    check(&app, db, 1, &Req::get("/wp/v2/settings"), &[]);
    check(&app, db, 1, &Req::new("OPTIONS", "/wp/v2/settings"), &[]);
    check(
        &app,
        db,
        1,
        &Req::new("POST", "/wp/v2/settings").body(json!({"posts_per_page": "abc"})),
        &[],
    );
    check(
        &app,
        db,
        1,
        &Req::new("POST", "/wp/v2/settings").body(json!({"default_ping_status": "maybe"})),
        &[],
    );
    // `use_smilies: false` is not compared: rf-core's options cache keeps the serialized ""
    // where PHP keeps `false` for the rest of the request (see "Needed changes").
    check(
        &app,
        db,
        1,
        &Req::new("POST", "/wp/v2/settings")
            .body(json!({"title": "New <b>Title</b>", "posts_per_page": 7, "use_smilies": true})),
        &[],
    );
    check(&app, db, 1, &Req::get("/wp/v2/settings"), &[]);
    check(
        &app,
        db,
        1,
        &Req::new("POST", "/wp/v2/settings").body(json!({"email": "not-an-email"})),
        &[],
    );
}

/// Writes on two identical copies: PHP on one, Rust on the other.
#[test]
fn posts_write_match_php() {
    let (dp, dr) = ("rf_test_rest_posts_wphp", "rf_test_rest_posts_wrust");
    let Some(_a) = boot(dp, |_| {}) else { return };
    let Some(app) = boot(dr, |_| {}) else { return };
    let pats: &[&str] = &[
        r#""(date|modified)(_gmt)?":"[0-9T:-]+""#,
        // rf-models' get_permalink fallback (no rf-rewrite bridge) for builtin non-post types.
        r#""guid":\{[^}]*\}"#,
        LAYOUT[0],
    ];
    let same = |user: u64, req: Req| {
        let p = php_rest(dp, user, &req);
        let r = rust_rest(&app, user, &req);
        assert_same(
            &format!("{} {} (user {user})", req.method, req.route),
            &p,
            &r,
            pats,
        );
        r
    };
    same(
        0,
        Req::new("POST", "/wp/v2/posts").body(json!({"title": "Anon"})),
    );
    let created = same(
        1,
        Req::new("POST", "/wp/v2/posts").body(json!({
            "title": "New <em>post</em>", "content": "<!-- wp:paragraph -->\n<p>Body</p>\n<!-- /wp:paragraph -->",
            "excerpt": "Short", "status": "publish", "categories": [1], "tags": [], "sticky": true,
            "slug": "new-post", "comment_status": "closed", "format": "aside", "meta": {"footnotes": ""}
        })),
    );
    assert!(created.contains("\"status\":201"), "{created}");
    let v: rf_core::Value = serde_json::from_str(&created).unwrap();
    let id = v["data"]["id"].as_u64().unwrap();
    same(
        1,
        Req::new("POST", &format!("/wp/v2/posts/{id}"))
            .body(json!({"title": "Edited", "status": "draft", "password": "pw"})),
    );
    same(
        1,
        Req::get(&format!("/wp/v2/posts/{id}")).query(json!({"context": "edit"})),
    );
    same(0, Req::get(&format!("/wp/v2/posts/{id}")));
    same(1, Req::get(&format!("/wp/v2/posts/{id}/revisions")));
    same(
        1,
        Req::new("POST", "/wp/v2/pages")
            .body(json!({"title": "Child", "parent": 2, "menu_order": 3, "status": "private"})),
    );
    same(
        1,
        Req::new("POST", "/wp/v2/posts")
            .body(json!({"title": "Dup", "slug": "new-post", "status": "publish"})),
    );
    same(
        1,
        Req::new("POST", "/wp/v2/posts")
            .body(json!({"title": "Future", "status": "future", "date": "2099-01-01T10:00:00"})),
    );
    same(1, Req::new("DELETE", &format!("/wp/v2/posts/{id}")));
    same(1, Req::new("DELETE", &format!("/wp/v2/posts/{id}")));
    same(
        1,
        Req::new("DELETE", &format!("/wp/v2/posts/{id}")).query(json!({"force": true})),
    );
    same(
        1,
        Req::get("/wp/v2/posts").query(json!({"status": "any", "context": "edit"})),
    );
}
