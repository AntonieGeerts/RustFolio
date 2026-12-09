//! Content layer tests (post types, statuses, posts, meta, revisions, attachments).
//!
//! Expected values were captured from the reference PHP WordPress 7.1.5
//! (`/var/www/wprust/reference/wp-php`) and are hard-coded, so PHP is not needed to run
//! these tests. They need the dev MySQL server; without it they are skipped.

use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{App, Ctx, Value, json};
use rf_models::attachments::{self, ImageSize};
use rf_models::meta;
use rf_models::post_types;
use rf_models::posts::{self, query::PostQuery};
use rf_models::revisions;
use rf_models::types::{Taxonomy, TaxonomyRegistry};
use std::sync::Arc;

fn db_available() -> bool {
    rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_ok()
}

macro_rules! require_db {
    () => {
        if !db_available() {
            eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
            return;
        }
    };
}

fn app(name: &str) -> Arc<App> {
    let mut b = test_builder(&format!("rf_test_models_content_{name}"));
    rf_models::register(&mut b);
    // The taxonomy module may not register core taxonomies yet; the posts layer only
    // needs `category` / `post_tag` / `post_format` object types for these tests.
    let reg = b.registry::<TaxonomyRegistry>();
    for (name, hier) in [("category", true), ("post_tag", false), ("post_format", false)] {
        reg.taxonomies.entry(name.to_string()).or_insert_with(|| Taxonomy {
            name: name.into(),
            hierarchical: hier,
            object_type: vec!["post".into()],
            ..Default::default()
        });
    }
    b.build()
}

fn offline_app() -> Arc<App> {
    let mut b = rf_core::AppBuilder::new(test_config("none"), None);
    rf_models::register(&mut b);
    b.build()
}

fn ctx_as_admin(app: &Arc<App>) -> Ctx {
    let ctx = Ctx::cli(app.clone());
    ctx.set_current_user_id(1);
    ctx
}

fn ok_id(r: rf_core::RfResult<Result<u64, rf_core::WpError>>) -> u64 {
    match r.expect("db") {
        Ok(id) => id,
        Err(e) => panic!("WP_Error {}: {}", e.get_error_code(), e.get_error_message()),
    }
}

fn row(ctx: &Ctx, id: u64) -> Value {
    let db = ctx.db();
    let mut r = db.get_row(&format!("SELECT * FROM {} WHERE ID = ?", db.posts()), (id,)).unwrap().unwrap().to_value();
    r.as_object_mut().unwrap().shift_remove("ID");
    r
}

// ---------------------------------------------------------------------------------------
// Registries
// ---------------------------------------------------------------------------------------

fn key_order(v: &Value) -> Vec<String> {
    v.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default()
}

#[test]
fn post_types_match_reference() {
    let app = offline_app();
    let ctx = Ctx::cli(app);
    let expected: Value = serde_json::from_str(include_str!("fixtures/post_types.json")).unwrap();
    let objs = post_types::get_post_types_objects(&ctx, &json!({}), "and");
    let names: Vec<String> = objs.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, key_order(&expected));
    for pt in objs {
        let got = pt.to_value();
        let exp = &expected[&pt.name];
        assert_eq!(key_order(&got), key_order(exp), "property order of {}", pt.name);
        for k in key_order(exp) {
            assert_eq!(got[&k], exp[&k], "{}.{k}", pt.name);
        }
    }
}

#[test]
fn post_statuses_match_reference() {
    let app = offline_app();
    let ctx = Ctx::cli(app);
    let expected: Value = serde_json::from_str(include_str!("fixtures/post_statuses.json")).unwrap();
    let objs = post_types::get_post_stati_objects(&ctx, &json!({}), "and");
    assert_eq!(objs.iter().map(|s| s.name.clone()).collect::<Vec<_>>(), key_order(&expected));
    for s in objs {
        let got = s.to_value();
        let exp = &expected[&s.name];
        for k in key_order(exp) {
            assert_eq!(got[&k], exp[&k], "{}.{k}", s.name);
        }
    }
    assert_eq!(
        post_types::get_post_stati(&ctx, &json!({"date_floating": true}), "and"),
        vec!["draft", "pending", "auto-draft"]
    );
    assert!(post_types::post_type_supports(&ctx, "post", "post-formats"));
    assert!(post_types::post_type_supports(&ctx, "page", "page-attributes"));
    assert!(!post_types::post_type_supports(&ctx, "page", "post-formats"));
    assert!(post_types::is_post_type_hierarchical(&ctx, "page"));
    assert_eq!(post_types::get_post_types(&ctx, &json!({"public": true}), "and"), vec!["post", "page", "attachment"]);
}

// ---------------------------------------------------------------------------------------
// wp_insert_post
// ---------------------------------------------------------------------------------------

fn expected_row(over: Value) -> Value {
    let mut base = json!({
        "post_author":"1","post_date":"2024-05-06 07:08:09","post_date_gmt":"2024-05-06 07:08:09","post_content":"",
        "post_title":"","post_excerpt":"","post_status":"publish","comment_status":"open","ping_status":"open",
        "post_password":"","post_name":"","to_ping":"","pinged":"","post_modified":"2024-05-06 07:08:09",
        "post_modified_gmt":"2024-05-06 07:08:09","post_content_filtered":"","post_parent":"0","guid":"",
        "menu_order":"0","post_type":"post","post_mime_type":"","comment_count":"0"
    });
    for (k, v) in over.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

#[test]
fn wp_insert_post_matches_reference() {
    require_db!();
    let app = app("insert");
    let ctx = ctx_as_admin(&app);
    let ins = |v: Value| ok_id(posts::wp_insert_post(&ctx, &v, true));
    let a = ins(json!({"post_title":"Hello Rust World","post_content":"Body <b>x</b>","post_status":"publish","post_date":"2024-05-06 07:08:09","post_excerpt":"Ex"}));
    let b = ins(json!({"post_title":"Hello Rust World","post_status":"publish","post_date":"2024-05-06 07:08:09"}));
    let c = ins(json!({"post_title":"Draft one","post_status":"draft","post_date":"2024-05-06 07:08:09"}));
    let d = ins(json!({"post_title":"Future","post_status":"publish","post_date":"2099-01-01 00:00:00"}));
    let e = ins(json!({"post_title":"Child Page","post_type":"page","post_status":"publish","post_parent":2,"post_date":"2024-05-06 07:08:09","menu_order":3}));
    let f = ins(json!({"post_title":"Ünïcödé & Spaces  Here!","post_status":"publish","post_date":"2024-05-06 07:08:09"}));
    let g = posts::wp_insert_post(&ctx, &json!({"post_title":"","post_content":"","post_excerpt":""}), true).unwrap();
    let h = posts::wp_insert_post(&ctx, &json!({"post_title":"Bad","post_date":"2024-02-30 00:00:00"}), true).unwrap();
    let i = ins(json!({"post_title":"Private","post_status":"private","post_password":"pw","post_date":"2024-05-06 07:08:09"}));
    let j = ins(json!({"post_title":"Feed","post_name":"feed","post_status":"publish","post_date":"2024-05-06 07:08:09"}));
    let k = ins(json!({"post_title":"Page 2","post_name":"2","post_type":"page","post_status":"publish","post_date":"2024-05-06 07:08:09"}));
    let guid = |q: &str, id: u64| json!(format!("http://127.0.0.1:8081/?{q}={id}"));

    assert_eq!(row(&ctx, a), expected_row(json!({"post_content":"Body <b>x</b>","post_title":"Hello Rust World","post_excerpt":"Ex","post_name":"hello-rust-world","guid":guid("p",a)})));
    assert_eq!(row(&ctx, b), expected_row(json!({"post_title":"Hello Rust World","post_name":"hello-rust-world-2","guid":guid("p",b)})));
    assert_eq!(row(&ctx, c), expected_row(json!({"post_title":"Draft one","post_status":"draft","post_date_gmt":"0000-00-00 00:00:00","post_modified_gmt":"0000-00-00 00:00:00","guid":guid("p",c)})));
    assert_eq!(row(&ctx, d), expected_row(json!({"post_title":"Future","post_status":"future","post_name":"future","post_date":"2099-01-01 00:00:00","post_date_gmt":"2099-01-01 00:00:00","post_modified":"2099-01-01 00:00:00","post_modified_gmt":"2099-01-01 00:00:00","guid":guid("p",d)})));
    assert_eq!(row(&ctx, e), expected_row(json!({"post_title":"Child Page","post_type":"page","post_name":"child-page","post_parent":"2","menu_order":"3","comment_status":"closed","ping_status":"closed","guid":guid("page_id",e)})));
    assert_eq!(row(&ctx, f), expected_row(json!({"post_title":"Ünïcödé & Spaces  Here!","post_name":"unicode-spaces-here","guid":guid("p",f)})));
    assert_eq!(row(&ctx, i), expected_row(json!({"post_title":"Private","post_status":"private","post_name":"private","guid":guid("p",i)})));
    assert_eq!(row(&ctx, j), expected_row(json!({"post_title":"Feed","post_name":"feed-2","guid":guid("p",j)})));
    assert_eq!(row(&ctx, k), expected_row(json!({"post_title":"Page 2","post_type":"page","post_name":"2-2","comment_status":"closed","ping_status":"closed","guid":guid("page_id",k)})));
    assert_eq!(g.unwrap_err().get_error_code(), "empty_content");
    assert_eq!(h.unwrap_err().get_error_code(), "invalid_date");

    // Default category on posts, none on pages; term count updated for published posts.
    for id in [a, b, c, d, f, i, j] {
        assert_eq!(posts::terms_bridge::get_object_term_ids(&ctx, id, "category").unwrap(), vec![1], "post {id}");
    }
    assert!(posts::terms_bridge::get_object_term_ids(&ctx, e, "category").unwrap().is_empty());
    let db = ctx.db();
    let count = db.get_var(&format!("SELECT count FROM {} WHERE term_taxonomy_id = 1", db.term_taxonomy()), ()).unwrap();
    assert_eq!(count.as_deref(), Some("5"));
    // The future post is scheduled.
    assert_eq!(posts::cron::wp_next_scheduled(&ctx, "publish_future_post", &json!([d])), Some(4070908800));
}

#[test]
fn update_trash_untrash_delete() {
    require_db!();
    let app = app("lifecycle");
    let ctx = ctx_as_admin(&app);
    let id = ok_id(posts::wp_insert_post(&ctx, &json!({"post_title":"Lifecycle","post_status":"publish","post_date":"2024-05-06 07:08:09"}), true));
    // Update: title + slug change keeps the old slug; a revision is created.
    ok_id(posts::wp_update_post(&ctx, &json!({"ID": id, "post_title": "Lifecycle 2", "post_name": "lifecycle-two"}), true));
    let p = posts::get_post(&ctx, id).unwrap().unwrap();
    assert_eq!(p.post_title, "Lifecycle 2");
    assert_eq!(p.post_name, "lifecycle-two");
    assert_eq!(meta::get_post_meta(&ctx, id, "_wp_old_slug", false).unwrap(), json!(["lifecycle"]));
    let revs = revisions::wp_get_post_revisions(&ctx, id, &json!({})).unwrap();
    assert_eq!(revs.len(), 1);
    let rev = revs.values().next().unwrap();
    assert_eq!(rev.post_name, format!("{id}-revision-v1"));
    assert_eq!(rev.post_title, "Lifecycle 2");
    assert_eq!(rev.post_status, "inherit");
    assert_eq!(revisions::wp_is_post_revision(&ctx, rev.id).unwrap(), Some(id));
    // No change → no new revision.
    ok_id(posts::wp_update_post(&ctx, &json!({"ID": id, "post_title": "Lifecycle 2"}), true));
    assert_eq!(revisions::wp_get_post_revisions(&ctx, id, &json!({})).unwrap().len(), 1);

    // Trash: status meta + __trashed slug.
    let t = posts::wp_trash_post(&ctx, id).unwrap();
    assert!(t.is_some());
    let p = posts::get_post(&ctx, id).unwrap().unwrap();
    assert_eq!(p.post_status, "trash");
    assert_eq!(p.post_name, "lifecycle-two__trashed");
    assert_eq!(meta::get_post_meta(&ctx, id, "_wp_trash_meta_status", true).unwrap(), json!("publish"));
    assert_eq!(meta::get_post_meta(&ctx, id, "_wp_desired_post_slug", true).unwrap(), json!("lifecycle-two"));
    assert!(posts::wp_trash_post(&ctx, id).unwrap().is_none());

    // Untrash → draft with the desired slug restored.
    posts::wp_untrash_post(&ctx, id).unwrap().unwrap();
    let p = posts::get_post(&ctx, id).unwrap().unwrap();
    assert_eq!(p.post_status, "draft");
    assert_eq!(p.post_name, "lifecycle-two");
    assert_eq!(meta::get_post_meta(&ctx, id, "_wp_trash_meta_status", true).unwrap(), json!(""));

    // Delete (non-forced on a draft post trashes first, then force deletes everything).
    posts::wp_delete_post(&ctx, id, true).unwrap().unwrap();
    assert!(posts::get_post(&ctx, id).unwrap().is_none());
    assert!(revisions::wp_get_post_revision(&ctx, rev.id).unwrap().is_none());
    let db = ctx.db();
    let left = db.get_var(&format!("SELECT COUNT(*) FROM {} WHERE post_id = ?", db.postmeta()), (id,)).unwrap();
    assert_eq!(left.as_deref(), Some("0"));
}

#[test]
fn publish_and_hierarchy() {
    require_db!();
    let app = app("publish");
    let ctx = ctx_as_admin(&app);
    let id = ok_id(posts::wp_insert_post(&ctx, &json!({"post_title":"Was draft","post_date":"2024-05-06 07:08:09"}), true));
    assert_eq!(posts::get_post_status(&ctx, id).unwrap().as_deref(), Some("draft"));
    posts::wp_publish_post(&ctx, id).unwrap();
    let p = posts::get_post(&ctx, id).unwrap().unwrap();
    assert_eq!(p.post_status, "publish");
    // Pages: ancestors, uri, path lookup, loop prevention.
    let parent = ok_id(posts::wp_insert_post(&ctx, &json!({"post_title":"Parent","post_type":"page","post_status":"publish"}), true));
    let child = ok_id(posts::wp_insert_post(&ctx, &json!({"post_title":"Kid","post_type":"page","post_status":"publish","post_parent":parent}), true));
    assert_eq!(posts::get_post_ancestors(&ctx, child).unwrap(), vec![parent]);
    assert_eq!(posts::get_page_uri(&ctx, child).unwrap().as_deref(), Some("parent/kid"));
    assert_eq!(posts::get_page_by_path(&ctx, "parent/kid", &["page"]).unwrap().map(|p| p.id), Some(child));
    assert_eq!(posts::get_page_by_path(&ctx, "sample-page", &["page"]).unwrap().map(|p| p.id), Some(2));
    // Making the parent a child of its own child is rejected (parent reset to 0).
    ok_id(posts::wp_update_post(&ctx, &json!({"ID": parent, "post_parent": child}), true));
    assert_eq!(posts::get_post(&ctx, parent).unwrap().unwrap().post_parent, 0);
    assert_eq!(posts::get_post(&ctx, child).unwrap().unwrap().post_parent, parent);
    // get_pages (hierarchical, by title) and children.
    let pages = posts::get_pages(&ctx, &json!({})).unwrap().unwrap();
    let titles: Vec<String> = pages.iter().map(|p| p.post_title.clone()).collect();
    assert_eq!(titles, vec!["Parent", "Kid", "Sample Page"]);
    let kids = posts::get_children(&ctx, &json!({"post_parent": parent, "post_type": "page"})).unwrap();
    assert_eq!(kids.keys().copied().collect::<Vec<_>>(), vec![child]);
}

// ---------------------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------------------

#[test]
fn get_posts_sql_matches_reference() {
    require_db!();
    let app = app("query");
    let ctx = Ctx::cli(app);
    let cases: Vec<(Value, &str)> = vec![
        (json!({}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_date DESC LIMIT 0, 5"),
        (json!({"post_type":"page","orderby":"menu_order title","order":"ASC","numberposts":-1}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'page' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.menu_order ASC, wp_posts.post_title ASC"),
        (json!({"post_type":"any","post_status":"any","numberposts":3,"offset":2}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type IN ('post', 'page', 'attachment') AND ((wp_posts.post_status <> 'trash' AND wp_posts.post_status <> 'auto-draft')) ORDER BY wp_posts.post_date DESC LIMIT 2, 3"),
        (json!({"include":[2,1],"orderby":"post__in","post_type":["page","post"]}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.ID IN (1,2) AND wp_posts.post_type IN ('page', 'post') AND ((wp_posts.post_status = 'publish')) ORDER BY FIELD(wp_posts.ID,2,1) LIMIT 0, 2"),
        (json!({"meta_key":"_wp_page_template","orderby":"meta_value","post_type":"page"}), "SELECT wp_posts.ID FROM wp_posts INNER JOIN wp_postmeta ON ( wp_posts.ID = wp_postmeta.post_id ) WHERE 1=1 AND ( wp_postmeta.meta_key = '_wp_page_template' ) AND wp_posts.post_type = 'page' AND ((wp_posts.post_status = 'publish')) GROUP BY wp_posts.ID ORDER BY wp_postmeta.meta_value DESC LIMIT 0, 5"),
        (json!({"post_parent":2,"post_type":"page","post_status":["publish","draft"]}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_parent = 2 AND wp_posts.post_type = 'page' AND ((wp_posts.post_status = 'publish' OR wp_posts.post_status = 'draft')) ORDER BY wp_posts.post_date DESC LIMIT 0, 5"),
        (json!({"author":1,"name":"hello-world"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_name = 'hello-world' AND wp_posts.post_author IN (1) AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_date DESC"),
        (json!({"post_mime_type":"image","post_type":"attachment"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND (wp_posts.post_mime_type LIKE 'image/%') AND wp_posts.post_type = 'attachment' AND ((wp_posts.post_status = 'inherit')) ORDER BY wp_posts.post_date DESC LIMIT 0, 5"),
        (json!({"category":1}), "SELECT wp_posts.ID FROM wp_posts LEFT JOIN wp_term_relationships ON (wp_posts.ID = wp_term_relationships.object_id) WHERE 1=1 AND ( wp_term_relationships.term_taxonomy_id IN (1) ) AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) GROUP BY wp_posts.ID ORDER BY wp_posts.post_date DESC LIMIT 0, 5"),
        (json!({"exclude":[1,3],"orderby":"title","order":"ASC"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.ID NOT IN (1,3) AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_title ASC LIMIT 0, 5"),
        // WP_Query orderby / where-clause precedence edge cases (captured from wp-php).
        (json!({"orderby":"rand"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY RAND() LIMIT 0, 5"),
        (json!({"orderby":{"bogus":"ASC"}}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) LIMIT 0, 5"),
        (json!({"orderby":{"title":"asc","rand":"ASC","menu_order":"x"}}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_title ASC, RAND() ASC, wp_posts.menu_order DESC LIMIT 0, 5"),
        (json!({"orderby":"title,date"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_date DESC LIMIT 0, 5"),
        (json!({"orderby":"title bogus date","order":"asc"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_title ASC, wp_posts.post_date ASC LIMIT 0, 5"),
        (json!({"orderby":"RAND(5)"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY RAND(5) DESC LIMIT 0, 5"),
        (json!({"orderby":[]}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) LIMIT 0, 5"),
        (json!({"orderby":"post_parent__in","post_parent__in":[3,1]}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_parent IN (1,3) AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY FIELD( wp_posts.post_parent,3, 1 ) LIMIT 0, 5"),
        (json!({"orderby":"post_name__in","post_name__in":["b","a","b"],"include":[3,2,3],"exclude":[4]}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_name IN ('a','b') AND wp_posts.ID IN (2,3) AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY FIELD( wp_posts.post_name,'b','a','b' ) LIMIT 0, 2"),
        (json!({"post_parent__in":[3,1],"post_parent__not_in":[5],"author":"2,-3","meta_key":"k","meta_value":"v","category":"1","post_mime_type":"image/png","orderby":"meta_value_num"}), "SELECT wp_posts.ID FROM wp_posts LEFT JOIN wp_term_relationships ON (wp_posts.ID = wp_term_relationships.object_id) INNER JOIN wp_postmeta ON ( wp_posts.ID = wp_postmeta.post_id ) WHERE 1=1 AND wp_posts.post_parent IN (1,3) AND ( wp_term_relationships.term_taxonomy_id IN (1) ) AND wp_posts.post_author NOT IN (3) AND (wp_posts.post_mime_type = 'image/png') AND ( ( wp_postmeta.meta_key = 'k' AND wp_postmeta.meta_value = 'v' ) ) AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) GROUP BY wp_posts.ID ORDER BY wp_postmeta.meta_value+0 DESC LIMIT 0, 5"),
        (json!({"category":"-1","author__in":[2,1],"author__not_in":[5],"orderby":"k","meta_key":"k"}), "SELECT wp_posts.ID FROM wp_posts INNER JOIN wp_postmeta ON ( wp_posts.ID = wp_postmeta.post_id ) WHERE 1=1 AND ( wp_posts.ID NOT IN ( SELECT object_id FROM wp_term_relationships WHERE term_taxonomy_id IN (1) ) ) AND wp_posts.post_author NOT IN (5) AND ( wp_postmeta.meta_key = 'k' ) AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) GROUP BY wp_posts.ID ORDER BY wp_postmeta.meta_value DESC LIMIT 0, 5"),
        (json!({"p":5,"post_type":"page"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.ID = 5 AND wp_posts.post_type = 'page' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_date DESC"),
        (json!({"orderby":"none"}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) LIMIT 0, 5"),
        (json!({"orderby":"modified ID","order":"ASC","numberposts":-1,"offset":3}), "SELECT wp_posts.ID FROM wp_posts WHERE 1=1 AND wp_posts.post_type = 'post' AND ((wp_posts.post_status = 'publish')) ORDER BY wp_posts.post_modified ASC, wp_posts.ID ASC"),
    ];
    for (args, expected) in cases {
        let mut q = PostQuery::new(posts::get_posts_args(&args));
        let sql = q.build_sql(&ctx, "wp_posts.ID");
        assert_eq!(sql, expected, "args {args}");
    }
    let hello = posts::get_posts(&ctx, &json!({})).unwrap();
    assert_eq!(hello.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1]);
}

#[test]
fn counts_and_mime_types() {
    require_db!();
    let app = app("counts");
    let ctx = Ctx::cli(app);
    let all0 = |over: Value| {
        let mut v = json!({"publish":0,"future":0,"draft":0,"pending":0,"private":0,"trash":0,"auto-draft":0,"inherit":0,"request-pending":0,"request-confirmed":0,"request-failed":0,"request-completed":0});
        for (k, x) in over.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    assert_eq!(posts::wp_count_posts(&ctx, "post", "").unwrap(), all0(json!({"publish":"1"})));
    assert_eq!(posts::wp_count_posts(&ctx, "page", "").unwrap(), all0(json!({"publish":"1","draft":"1"})));
    assert_eq!(posts::wp_count_attachments(&ctx, &[]).unwrap(), json!({"trash":"0"}));
    assert_eq!(
        posts::wp_post_mime_type_where(&["image/jpeg, video".to_string()], ""),
        " AND (post_mime_type = 'image/jpeg' OR post_mime_type LIKE 'video/%') "
    );
    assert_eq!(
        posts::wp_post_mime_type_where(&["image/*".to_string(), "application/pdf".to_string()], "p"),
        " AND (p.post_mime_type LIKE 'image/%' OR p.post_mime_type = 'application/pdf') "
    );
    let m = posts::wp_match_mime_types(&["image"], &["image/jpeg", "image/png", "video/mp4"]);
    assert_eq!(serde_json::to_value(&m).unwrap(), json!({"image":["image/jpeg","image/png"]}));
    let expected_groups = [
        "image",
        "audio",
        "video",
        "application/msword,application/vnd.openxmlformats-officedocument.wordprocessingml.document,application/vnd.ms-word.document.macroEnabled.12,application/vnd.ms-word.template.macroEnabled.12,application/vnd.oasis.opendocument.text,application/vnd.apple.pages,application/pdf,application/vnd.ms-xpsdocument,application/oxps,application/rtf,application/wordperfect,application/octet-stream",
        "application/vnd.apple.numbers,application/vnd.oasis.opendocument.spreadsheet,application/vnd.ms-excel,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet,application/vnd.ms-excel.sheet.macroEnabled.12,application/vnd.ms-excel.sheet.binary.macroEnabled.12",
        "application/x-gzip,application/rar,application/x-tar,application/zip,application/x-7z-compressed",
    ];
    assert_eq!(key_order(&posts::get_post_mime_types(&ctx)), expected_groups);
    let (ext, ty) = posts::wp_check_filetype(&ctx, "photo.JPG", None);
    assert_eq!((ext.as_deref(), ty.as_deref()), (Some("JPG"), Some("image/jpeg")));
    assert_eq!(posts::wp_ext2type(&ctx, "MP3").as_deref(), Some("audio"));
    let last = posts::get_lastpostdate(&ctx, "gmt", "any").unwrap().unwrap();
    let hello_gmt = posts::get_post(&ctx, 1).unwrap().unwrap().post_date_gmt;
    assert_eq!(last, hello_gmt);
    assert_eq!(posts::get_lastpostdate(&ctx, "server", "page").unwrap().unwrap().len(), "2026-12-08 03:59:47.000000".len());
}

// ---------------------------------------------------------------------------------------
// Meta
// ---------------------------------------------------------------------------------------

#[test]
fn post_meta_roundtrip() {
    require_db!();
    let app = app("meta");
    let ctx = Ctx::cli(app);
    assert!(meta::add_post_meta(&ctx, 1, "color", json!("red"), false).unwrap().is_some());
    assert!(meta::add_post_meta(&ctx, 1, "color", json!("blue"), false).unwrap().is_some());
    assert!(meta::add_post_meta(&ctx, 1, "solo", json!("x"), true).unwrap().is_some());
    assert!(meta::add_post_meta(&ctx, 1, "solo", json!("y"), true).unwrap().is_none());
    assert_eq!(meta::get_post_meta(&ctx, 1, "color", false).unwrap(), json!(["red", "blue"]));
    assert_eq!(meta::get_post_meta(&ctx, 1, "color", true).unwrap(), json!("red"));
    assert!(meta::update_post_meta(&ctx, 1, "color", json!("green"), &json!("blue")).unwrap());
    assert_eq!(meta::get_post_meta(&ctx, 1, "color", false).unwrap(), json!(["red", "green"]));
    meta::update_post_meta(&ctx, 1, "arr", json!({"a": 1, "b": [1, 2]}), &json!("")).unwrap();
    let db = ctx.db();
    let raw = db
        .get_var(&format!("SELECT meta_value FROM {} WHERE post_id = 1 AND meta_key = 'arr'", db.postmeta()), ())
        .unwrap();
    assert_eq!(raw.as_deref(), Some("a:2:{s:1:\"a\";i:1;s:1:\"b\";a:2:{i:0;i:1;i:1;i:2;}}"));
    // Fresh request reads from the database.
    let ctx2 = Ctx::cli(ctx.app.clone());
    assert_eq!(meta::get_post_meta(&ctx2, 1, "arr", true).unwrap(), json!({"a": 1, "b": [1, 2]}));
    assert!(meta::delete_post_meta(&ctx2, 1, "color", &json!("red")).unwrap());
    assert_eq!(meta::get_post_meta(&ctx2, 1, "color", false).unwrap(), json!(["green"]));
    assert!(meta::metadata_exists(&ctx2, "post", 1, "solo").unwrap());
    assert!(meta::is_protected_meta(&ctx2, "_edit_lock", "post"));
    assert_eq!(meta::get_post_custom_keys(&ctx2, 1).unwrap().unwrap(), vec!["color", "solo", "arr"]);
}

// ---------------------------------------------------------------------------------------
// Formats, sticky, passwords, attachments
// ---------------------------------------------------------------------------------------

#[test]
fn formats_sticky_password() {
    require_db!();
    let app = app("misc");
    let ctx = ctx_as_admin(&app);
    assert_eq!(posts::get_post_format(&ctx, 1).unwrap(), None);
    posts::set_post_format(&ctx, 1, "gallery").unwrap().unwrap();
    assert_eq!(posts::get_post_format(&ctx, 1).unwrap().as_deref(), Some("gallery"));
    assert!(posts::has_post_format(&ctx, &["gallery"], 1).unwrap());
    posts::set_post_format(&ctx, 1, "standard").unwrap().unwrap();
    assert_eq!(posts::get_post_format(&ctx, 1).unwrap(), None);

    assert!(!posts::is_sticky(&ctx, 1));
    posts::stick_post(&ctx, 1).unwrap();
    assert!(posts::is_sticky(&ctx, 1));
    assert_eq!(rf_core::options::get_option(&ctx, "sticky_posts"), json!([1]));
    posts::unstick_post(&ctx, 1).unwrap();
    assert!(!posts::is_sticky(&ctx, 1));

    // phpass portable hash produced by PHP: (new PasswordHash(8, true))->HashPassword('secret').
    let hash = posts::phpass_crypt_private(b"secret", "$P$BabcdefghXXXXXXXXXXXXXXXXXXXXXX");
    assert!(posts::phpass_check_password("secret", &hash));
    assert!(!posts::phpass_check_password("Secret", &hash));
    assert!(posts::phpass_check_password("secret", "$P$B9XKjUdDyPdRLz0l9BCF5jmLoIGJIj."));
    assert!(!posts::post_password_required(&ctx, 1).unwrap());
    let id = ok_id(posts::wp_insert_post(&ctx, &json!({"post_title":"Locked","post_status":"publish","post_password":"secret"}), true));
    assert!(posts::post_password_required(&ctx, id).unwrap());
}

#[test]
fn attachments_and_thumbnails() {
    require_db!();
    let app = app("attach");
    let ctx = ctx_as_admin(&app);
    let up = attachments::wp_upload_dir(&ctx, Some("2024-03-05 00:00:00"), false);
    assert_eq!(up.url, "http://127.0.0.1:8081/wp-content/uploads/2024/03");
    assert_eq!(up.baseurl, "http://127.0.0.1:8081/wp-content/uploads");
    assert_eq!(up.subdir, "/2024/03");
    assert!(up.path.ends_with("/wp-content/uploads/2024/03"));
    let file = format!("{}/2024/03/pic.jpg", up.basedir);
    let att = ok_id(attachments::wp_insert_attachment(
        &ctx,
        &json!({"post_title":"Pic","post_mime_type":"image/jpeg","guid":"http://127.0.0.1:8081/wp-content/uploads/2024/03/pic.jpg"}),
        Some(&file),
        1,
        true,
    ));
    let p = posts::get_post(&ctx, att).unwrap().unwrap();
    assert_eq!((p.post_type.as_str(), p.post_status.as_str(), p.post_parent), ("attachment", "inherit", 1));
    assert_eq!(p.post_name, "pic");
    assert_eq!(meta::get_post_meta(&ctx, att, "_wp_attached_file", true).unwrap(), json!("2024/03/pic.jpg"));
    assert_eq!(attachments::get_attached_file(&ctx, att, false).unwrap(), Some(file.clone()));
    assert_eq!(
        attachments::wp_get_attachment_url(&ctx, att).unwrap().as_deref(),
        Some("http://127.0.0.1:8081/wp-content/uploads/2024/03/pic.jpg")
    );
    assert!(attachments::wp_attachment_is_image(&ctx, att).unwrap());
    assert!(!attachments::wp_attachment_is(&ctx, "video", att).unwrap());
    attachments::wp_update_attachment_metadata(
        &ctx,
        att,
        json!({"width":1200,"height":800,"file":"2024/03/pic.jpg","sizes":{
            "thumbnail":{"file":"pic-150x150.jpg","width":150,"height":150,"mime-type":"image/jpeg"},
            "medium":{"file":"pic-300x200.jpg","width":300,"height":200,"mime-type":"image/jpeg"}}}),
    )
    .unwrap();
    let src = attachments::wp_get_attachment_image_src(&ctx, att, &ImageSize::Named("medium".into())).unwrap().unwrap();
    assert_eq!(src, ("http://127.0.0.1:8081/wp-content/uploads/2024/03/pic-300x200.jpg".to_string(), 300, 200, true));
    let full = attachments::wp_get_attachment_image_src(&ctx, att, &ImageSize::Named("full".into())).unwrap().unwrap();
    assert_eq!(full, ("http://127.0.0.1:8081/wp-content/uploads/2024/03/pic.jpg".to_string(), 1200, 800, false));
    let large = attachments::wp_get_attachment_image_src(&ctx, att, &ImageSize::Named("large".into())).unwrap().unwrap();
    assert_eq!((large.1, large.2, large.3), (1024, 683, false));
    assert_eq!(attachments::wp_constrain_dimensions(&ctx, 1200, 800, 300, 300), (300, 200));
    assert_eq!(attachments::wp_constrain_dimensions(&ctx, 1000, 500, 768, 0), (768, 384));
    assert_eq!(
        serde_json::to_value(attachments::wp_get_registered_image_subsizes(&ctx)).unwrap(),
        json!({"thumbnail":{"width":150,"height":150,"crop":true},"medium":{"width":300,"height":300,"crop":false},"medium_large":{"width":768,"height":0,"crop":false},"large":{"width":1024,"height":1024,"crop":false},"1536x1536":{"width":1536,"height":1536,"crop":false},"2048x2048":{"width":2048,"height":2048,"crop":false}})
    );
    // Thumbnails.
    assert!(attachments::set_post_thumbnail(&ctx, 1, att).unwrap());
    assert_eq!(attachments::get_post_thumbnail_id(&ctx, 1).unwrap(), Some(att as i64));
    assert!(attachments::has_post_thumbnail(&ctx, 1).unwrap());
    // Deleting the attachment removes the thumbnail reference.
    attachments::wp_delete_attachment(&ctx, att, true).unwrap().unwrap();
    assert!(posts::get_post(&ctx, att).unwrap().is_none());
    assert!(!attachments::has_post_thumbnail(&ctx, 1).unwrap());
}
