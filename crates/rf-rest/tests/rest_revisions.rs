//! Revisions and autosaves controllers vs PHP.
mod common;
use common::*;
use rf_core::Value;
use rf_core::json;

/// Fixture: two revisions of post 1, an autosave of post 1 by user 1, a draft page by user 1.
const SETUP: &str = r#"
wp_update_post(array('ID' => 1, 'post_content' => "<!-- wp:paragraph -->\n<p>Rev A</p>\n<!-- /wp:paragraph -->"));
wp_update_post(array('ID' => 1, 'post_title' => 'Hello again', 'post_excerpt' => 'Ex', 'post_content' => "<!-- wp:paragraph -->\n<p>Rev B</p>\n<!-- /wp:paragraph -->"));
_wp_put_post_revision(array('ID' => 1, 'post_title' => 'Auto title', 'post_content' => 'Auto content', 'post_excerpt' => ''), true);
wp_update_post(array('ID' => 3, 'post_content' => 'Draft v2'));
global $wpdb;
echo wp_json_encode($wpdb->get_col("SELECT ID FROM $wpdb->posts WHERE post_type = 'revision' ORDER BY ID"));
"#;

fn fixture(db: &str) -> Vec<u64> {
    let out = php(db, 1, SETUP);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(rf_core::php::absint)
        .collect()
}

const DATES: &[&str] = &[
    r#""(date|modified)(_gmt)?":"[0-9T:-]+""#,
    r#"preview_nonce=[0-9a-f]+"#,
];

#[test]
fn revisions_read_match_php() {
    let db = "rf_test_rest_revisions_read";
    let mut ids = vec![];
    let Some(app) = boot(db, |_| ids = fixture(db)) else {
        return;
    };
    assert!(ids.len() >= 3, "{ids:?}");
    let rev = ids[0];
    let autosave = *ids
        .iter()
        .find(|&&id| php(db, 0, &format!("echo get_post({id})->post_name;")).contains("autosave"))
        .unwrap();
    for user in [0, 1] {
        for q in [
            json!({}),
            json!({"context": "edit"}),
            json!({"per_page": 1}),
            json!({"per_page": 1, "page": 2}),
            json!({"page": 5}),
            json!({"per_page": 1, "offset": 10}),
            json!({"orderby": "relevance"}),
            json!({"orderby": "include"}),
            json!({"orderby": "id", "order": "asc"}),
            json!({"search": "Rev"}),
            json!({"include": [rev], "orderby": "include"}),
            json!({"exclude": [rev]}),
            json!({"_fields": "id,title,parent"}),
        ] {
            check(
                &app,
                db,
                user,
                &Req::get("/wp/v2/posts/1/revisions").query(q),
                &[],
            );
        }
        check(
            &app,
            db,
            user,
            &Req::new("HEAD", "/wp/v2/posts/1/revisions"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get(&format!("/wp/v2/posts/1/revisions/{rev}")),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get(&format!("/wp/v2/posts/1/revisions/{rev}")).query(json!({"context": "edit"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get(&format!("/wp/v2/pages/2/revisions/{rev}")),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get(&format!("/wp/v2/pages/3/revisions/{rev}")),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/posts/999/revisions"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/posts/2/revisions"), &[]);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/posts/1/revisions/99999"),
            &[],
        );
        check(&app, db, user, &Req::get("/wp/v2/pages/3/revisions"), &[]);
        check(
            &app,
            db,
            user,
            &Req::new("DELETE", &format!("/wp/v2/posts/1/revisions/{rev}")),
            &[],
        );
        // Autosaves.
        check(&app, db, user, &Req::get("/wp/v2/posts/1/autosaves"), DATES);
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/posts/1/autosaves").query(json!({"context": "edit"})),
            DATES,
        );
        check(
            &app,
            db,
            user,
            &Req::get(&format!("/wp/v2/posts/1/autosaves/{autosave}"))
                .query(json!({"context": "edit"})),
            DATES,
        );
        check(&app, db, user, &Req::get("/wp/v2/pages/2/autosaves/5"), &[]);
        check(&app, db, user, &Req::get("/wp/v2/posts/999/autosaves"), &[]);
        check(
            &app,
            db,
            user,
            &Req::new("HEAD", "/wp/v2/posts/1/autosaves"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("OPTIONS", "/wp/v2/posts/1/revisions"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("OPTIONS", "/wp/v2/posts/1/autosaves"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("OPTIONS", &format!("/wp/v2/posts/1/revisions/{rev}")),
            &[],
        );
    }
}

/// Writes run on two identical database copies: PHP on one, Rust on the other.
#[test]
fn revisions_write_match_php() {
    let (dp, dr) = (
        "rf_test_rest_revisions_wphp",
        "rf_test_rest_revisions_wrust",
    );
    let mut ids_p = vec![];
    let mut ids_r = vec![];
    let Some(_app_p) = boot(dp, |_| ids_p = fixture(dp)) else {
        return;
    };
    let Some(app) = boot(dr, |_| ids_r = fixture(dr)) else {
        return;
    };
    assert_eq!(ids_p, ids_r);
    let same = |user: u64, req: Req| {
        let p = php_rest(dp, user, &req);
        let r = rust_rest(&app, user, &req);
        // Without rf-rewrite's get_permalink bridge, rf-models' fallback gives revisions a
        // `?post_type=revision&p=` guid (PHP: `?p=`); see "Needed changes in other crates".
        let pats = [DATES[0], DATES[1], r#""guid":\{[^}]*\}"#];
        assert_same(
            &format!("{} {} (user {user})", req.method, req.route),
            &p,
            &r,
            &pats,
        );
    };
    // Anonymous: refused.
    same(
        0,
        Req::new("POST", "/wp/v2/posts/1/autosaves").body(json!({"title": "x"})),
    );
    // New autosave of page 2 (published, no autosave yet).
    same(
        1,
        Req::new("POST", "/wp/v2/pages/2/autosaves")
            .body(json!({"title": "Page auto", "content": "Page auto content"})),
    );
    // Existing autosave of post 1 by user 1: updated in place.
    same(
        1,
        Req::new("POST", "/wp/v2/posts/1/autosaves")
            .body(json!({"title": "Auto 2", "content": "Auto content 2", "excerpt": "E"})),
    );
    // Unchanged: the existing autosave is returned.
    same(
        1,
        Req::new("POST", "/wp/v2/posts/1/autosaves")
            .body(json!({"title": "Auto 2", "content": "Auto content 2", "excerpt": "E"})),
    );
    // Draft by the same author: the post itself is updated.
    same(
        1,
        Req::new("POST", "/wp/v2/pages/3/autosaves").body(json!({"content": "Draft autosaved"})),
    );
    same(
        1,
        Req::get("/wp/v2/pages/3").query(json!({"context": "edit"})),
    );
    same(
        1,
        Req::get("/wp/v2/pages/2/autosaves").query(json!({"context": "edit"})),
    );
    // Delete a revision.
    let rev = ids_p[0];
    same(
        1,
        Req::new("DELETE", &format!("/wp/v2/posts/1/revisions/{rev}"))
            .query(json!({"force": true})),
    );
    same(1, Req::get("/wp/v2/posts/1/revisions"));
}
