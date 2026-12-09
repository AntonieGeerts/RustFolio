//! Application passwords, batch requests, argument validation vs PHP.
mod common;
use common::*;
use rf_core::json;

#[test]
fn validation_errors_match_php() {
    let db = "rf_test_rest_validation";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        for q in [
            json!({"per_page": "abc"}),
            json!({"per_page": 0}),
            json!({"page": -1}),
            json!({"status": "nope"}),
            json!({"context": "nope"}),
            json!({"orderby": "nope", "order": "sideways"}),
            json!({"include": "1,2,x"}),
            json!({"categories": {"terms": [1], "operator": "XOR"}}),
            json!({"after": "yesterday"}),
            json!({"search_columns": ["nope"]}),
        ] {
            check(&app, db, user, &Req::get("/wp/v2/posts").query(q), &[]);
        }
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users").query(json!({"roles": "administrator"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/comments").query(json!({"status": "spam"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/wp/v2/posts").body(json!({"title": "x", "date": "garbage"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/wp/v2/posts").body(json!({"status": "nope"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/wp/v2/posts/1").body(json!({"categories": ["x"]})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/wp/v2/posts/1").body(json!({"author": 999})),
            &[],
        );
        check(&app, db, user, &Req::new("DELETE", "/wp/v2/posts/999"), &[]);
        check(&app, db, user, &Req::new("PUT", "/wp/v2/statuses"), &[]);
    }
}

#[test]
fn application_passwords_match_php() {
    let db = "rf_test_rest_apppw";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users/1/application-passwords"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users/me/application-passwords"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users/1/application-passwords/introspect"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users/1/application-passwords/00000000-0000-4000-8000-000000000000"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/users/99/application-passwords"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/wp/v2/users/1/application-passwords").body(json!({"name": ""})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new(
                "DELETE",
                "/wp/v2/users/1/application-passwords/00000000-0000-4000-8000-000000000000",
            ),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("OPTIONS", "/wp/v2/users/1/application-passwords"),
            &[],
        );
    }
}

/// Application passwords are only available on HTTPS or a `local` environment: create /
/// update / delete with the availability filter forced on, on two identical copies.
#[test]
fn application_passwords_write_match_php() {
    let (dp, dr) = ("rf_test_rest_apppw_wphp", "rf_test_rest_apppw_wrust");
    let Some(_a) = boot(dp, |_| {}) else { return };
    let Some(app) = boot(dr, |b| {
        b.hooks.add_filter(
            "wp_is_application_passwords_available",
            "__return_true",
            10,
            |_, _, _| json!(true),
        );
    }) else {
        return;
    };
    let pats: &[&str] = &[
        r#""uuid":"[0-9a-f-]{36}""#,
        r#""app_id":"[0-9a-f-]*""#,
        r#""password":"[A-Za-z0-9 ]+""#,
        r#""created":"[0-9T:-]+""#,
        r#"application-passwords\\/[0-9a-f-]{36}"#,
    ];
    let pre = "add_filter('wp_is_application_passwords_available', '__return_true');\n";
    let same = |user: u64, req: Req| {
        let p = php(dp, user, &format!("{pre}{}", php_rest_code(&req)));
        let r = rust_rest(&app, user, &req);
        assert_same(
            &format!("{} {} (user {user})", req.method, req.route),
            &p,
            &r,
            pats,
        );
        r
    };
    let created = same(
        1,
        Req::new("POST", "/wp/v2/users/1/application-passwords").body(json!({"name": "My App"})),
    );
    assert!(
        created.contains("\"status\":201") && created.contains("\"password\":"),
        "{created}"
    );
    same(
        1,
        Req::new("POST", "/wp/v2/users/1/application-passwords").body(json!({"name": "My App"})),
    );
    same(
        1,
        Req::new("POST", "/wp/v2/users/1/application-passwords")
            .body(json!({"name": "Other", "app_id": "not-a-uuid"})),
    );
    same(1, Req::get("/wp/v2/users/1/application-passwords"));
    same(0, Req::get("/wp/v2/users/1/application-passwords"));
    same(
        1,
        Req::get("/wp/v2/users/me/application-passwords/introspect"),
    );
    same(
        1,
        Req::new("DELETE", "/wp/v2/users/1/application-passwords"),
    );
    same(1, Req::get("/wp/v2/users/1/application-passwords"));
}

#[test]
fn batch_matches_php() {
    let db = "rf_test_rest_batch";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/batch/v1").body(json!({"requests": "x"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/batch/v1").body(json!({"requests": [{"path": "/wp/v2/types"}]})),
            &[],
        );
        check(&app, db, user, &Req::new("POST", "/batch/v1").body(json!({"requests": [{"path": "/wp/v2/nope"}, {"method": "DELETE", "path": "/wp/v2/posts/999"}]})), &[]);
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/batch/v1").body(json!({"validation": "require-all-validate", "requests": [
                {"method": "POST", "path": "/wp/v2/posts/1", "body": {"status": "nope"}},
                {"method": "POST", "path": "/wp/v2/posts/1?context=edit", "body": {"title": "x"}}
            ]})),
            &[],
        );
    }
}

#[test]
fn preload_api_request_matches_php() {
    let db = "rf_test_rest_preload";
    let Some(app) = boot(db, |_| {}) else { return };
    let paths = json!([
        "/wp/v2/types?context=view",
        "/wp/v2/types/post/?context=edit",
        ["/wp/v2/media", "OPTIONS"],
        ["/wp/v2/blocks", "OPTIONS"],
        ["/wp/v2/posts", "DELETE"],
        "/wp/v2/posts/1?context=edit&_embed=wp:term,author",
        "/wp/v2/users/me?context=edit&_fields=id,name,capabilities",
        "/wp/v2/settings",
        "/wp/v2/nothing",
        "",
        "/wp/v2/taxonomies?context=edit&per_page=-1"
    ]);
    let lit = rf_core::util::wp_json_encode(&paths)
        .replace('\\', "\\\\")
        .replace('\'', "\\'");
    for user in [0, 1] {
        let p = php(
            db,
            user,
            &format!(
                "echo wp_json_encode( array_reduce( json_decode( '{lit}', true ), 'rest_preload_api_request', array() ) );"
            ),
        );
        let ctx = ctx(&app, user);
        let mut memo = json!([]);
        for path in paths.as_array().unwrap() {
            memo = rf_rest::api::rest_preload_api_request(&ctx, memo, path).unwrap();
        }
        let r = rf_core::util::wp_json_encode(&memo);
        assert_same(&format!("preload (user {user})"), p.trim(), &r, &[]);
    }
}

/// Requests the block editor issues when opening a post (see `edit-form-blocks.php`
/// preloading and the `@wordpress/core-data` resolvers).
#[test]
fn editor_requests_match_php() {
    let db = "rf_test_rest_editor_reqs";
    let Some(app) = boot(db, |_| {}) else { return };
    let reqs = [
        Req::get("/wp/v2/posts/1").query(json!({"context": "edit", "_locale": "user"})),
        Req::get("/wp/v2/types").query(json!({"context": "view", "_locale": "user"})),
        Req::get("/wp/v2/types/post").query(json!({"context": "edit", "_locale": "user"})),
        Req::get("/wp/v2/users/me").query(json!({"context": "edit", "_locale": "user"})),
        Req::get("/wp/v2/taxonomies").query(json!({"context": "view", "_locale": "user"})),
        Req::get("/wp/v2/categories").query(json!({"context": "view", "per_page": 100, "orderby": "name", "order": "asc", "_fields": "id,name,parent", "_locale": "user"})),
        Req::get("/wp/v2/users").query(json!({"context": "view", "who": "authors", "per_page": 50, "_fields": "id,name", "_locale": "user"})),
        Req::get("/wp/v2/users").query(json!({"capabilities": ["edit_posts"], "per_page": -1})),
        Req::get("/wp/v2/posts/1/autosaves").query(json!({"context": "edit", "_locale": "user"})),
        Req::get("/wp/v2/posts/1/revisions").query(json!({"context": "edit", "per_page": 1, "_fields": "id,date,author"})),
        Req::new("OPTIONS", "/wp/v2/media"),
        Req::get("/wp/v2/statuses").query(json!({"context": "edit"})),
        Req::get("/wp/v2/blocks").query(json!({"per_page": -1, "context": "edit"})),
        Req::get("/wp/v2/pages").query(json!({"parent": 0, "orderby": "menu_order", "order": "asc", "per_page": 100, "_fields": "id,title,parent", "context": "view"})),
        Req::get("/wp/v2/search").query(json!({"search": "s", "per_page": 20, "type": "post", "subtype": "any"})),
        Req::get("/wp/v2/block-types/core/paragraph").query(json!({"context": "edit"})),
    ];
    for user in [1, 0] {
        for r in &reqs {
            check(&app, db, user, r, &[]);
        }
    }
}

/// Collection parameters of users / comments / terms, as anonymous and admin.
#[test]
fn collection_params_match_php() {
    let db = "rf_test_rest_coll_params";
    let Some(app) = boot(db, |_| {}) else { return };
    let reqs = [
        Req::get("/wp/v2/users").query(json!({"who": "authors"})),
        Req::get("/wp/v2/users").query(json!({"orderby": "email"})),
        Req::get("/wp/v2/users").query(json!({"orderby": "include", "include": [1]})),
        Req::get("/wp/v2/users").query(json!({"slug": ["admin", "x"], "search": "adm", "search_columns": ["user_login"]})),
        Req::get("/wp/v2/users").query(json!({"exclude": [1], "per_page": 5, "offset": 1})),
        Req::get("/wp/v2/users").query(json!({"context": "edit"})),
        Req::get("/wp/v2/users/1").query(json!({"_embed": 1})),
        Req::get("/wp/v2/comments").query(json!({"author": [1]})),
        Req::get("/wp/v2/comments").query(json!({"author_exclude": [1], "orderby": "date_gmt", "order": "asc"})),
        Req::get("/wp/v2/comments").query(json!({"type": "pingback"})),
        Req::get("/wp/v2/comments").query(json!({"post": [3]})),
        Req::get("/wp/v2/comments").query(json!({"password": "x", "post": [1]})),
        Req::get("/wp/v2/comments").query(json!({"parent": [0], "parent_exclude": [5], "search": "commenter"})),
        Req::get("/wp/v2/comments").query(json!({"before": "2000-01-01T00:00:00", "after": "1999-01-01T00:00:00"})),
        Req::get("/wp/v2/comments").query(json!({"orderby": "post", "offset": 0, "include": [1, 2]})),
        Req::get("/wp/v2/comments/1").query(json!({"password": "nope", "context": "embed"})),
        Req::get("/wp/v2/tags").query(json!({"hide_empty": true, "orderby": "count", "order": "desc"})),
        Req::get("/wp/v2/categories").query(json!({"slug": ["uncategorized"], "_embed": "1"})),
        Req::get("/wp/v2/categories").query(json!({"include": [1, 999], "orderby": "include"})),
        Req::get("/wp/v2/categories").query(json!({"orderby": "term_group", "per_page": 101})),
        Req::get("/wp/v2/categories").query(json!({"post": 999})),
        Req::get("/wp/v2/categories/1").query(json!({"context": "edit"})),
        Req::get("/wp/v2/tags/1"),
        Req::get("/wp/v2/posts").query(json!({"author": [1], "author_exclude": [2], "menu_order": 1})),
        Req::get("/wp/v2/posts").query(json!({"modified_after": "2000-01-01T00:00:00", "before": "2100-01-01T00:00:00", "orderby": "modified"})),
        Req::get("/wp/v2/posts").query(json!({"slug": "hello-world,nope", "orderby": "slug"})),
        Req::get("/wp/v2/posts").query(json!({"search": "hello", "search_semantics": "exact", "orderby": "relevance"})),
        Req::get("/wp/v2/posts").query(json!({"orderby": "relevance"})),
        Req::get("/wp/v2/posts").query(json!({"orderby": "include", "include": [1], "exclude": [2]})),
        Req::get("/wp/v2/posts").query(json!({"categories_exclude": [1]})),
        Req::get("/wp/v2/posts").query(json!({"ignore_sticky": false, "per_page": 100, "offset": 0})),
        Req::get("/wp/v2/pages").query(json!({"parent_exclude": [0], "menu_order": 0, "orderby": "menu_order"})),
        Req::get("/wp/v2/pages").query(json!({"status": ["draft", "publish"], "_fields": "id,status,title"})),
        Req::get("/wp/v2/pages/3"),
        Req::get("/wp/v2/pages/3").query(json!({"context": "edit"})),
        Req::get("/wp/v2/posts").query(json!({"search": "hello world", "orderby": "relevance"})),
        Req::get("/wp/v2/posts").query(json!({"search": "\"hello world\" -nope", "_fields": "id"})),
        Req::get("/wp/v2/posts").query(json!({"search": "-hello"})),
        Req::get("/wp/v2/posts").query(json!({"search": "the a of", "_fields": "id"})),
        Req::get("/wp/v2/posts").query(json!({"search": "welcome", "search_columns": ["post_content", "post_excerpt"], "_fields": "id"})),
        Req::get("/wp/v2/pages").query(json!({"search": "sample page example", "orderby": "relevance", "_fields": "id"})),
        Req::get("/wp/v2/posts").query(json!({"page": 3})),
        Req::get("/wp/v2/posts").query(json!({"per_page": -1})),
        Req::get("/wp/v2/posts").query(json!({"offset": 5})),
        Req::get("/wp/v2/users").query(json!({"page": 9})),
        Req::get("/wp/v2/comments").query(json!({"page": 9})),
        Req::get("/wp/v2/categories").query(json!({"page": 9})),
        Req::get("/wp/v2/search").query(json!({"search": "hello world", "subtype": ["post", "page"], "_fields": "id,title"})),
        Req::get("/wp/v2/search").query(json!({"include": [1, 2], "exclude": [2]})),
    ];
    let mut failures = Vec::new();
    for user in [0, 1] {
        for r in &reqs {
            let p = php_rest(db, user, r);
            let rs = rust_rest(&app, user, r);
            if p != rs {
                failures.push(format!("{} {} {} (user {user}):\n{}", r.method, r.route, r.query, diff(&p, &rs)));
            }
        }
    }
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.join("\n\n"));
}
