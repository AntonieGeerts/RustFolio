//! Write paths vs PHP on two identical database copies (one per side): users, hierarchical
//! terms, attachments metadata updates, registered meta, synced patterns, sticky/format,
//! password-protected content, and the resulting database rows.

mod common;

use common::*;
use rf_core::{Value, json};

const DATES: &str = r#""(date|modified|registered_date|date_gmt|modified_gmt)(_gmt)?":"[0-9T:+-]+""#;

struct Pair {
    dp: &'static str,
    /// Extra PHP run before each PHP request (filters matching the Rust app's setup).
    php_prefix: String,
    app: std::sync::Arc<rf_core::App>,
    pats: Vec<&'static str>,
    failures: std::cell::RefCell<Vec<String>>,
}

impl Pair {
    fn new(dp: &'static str, dr: &'static str, setup_php: &str) -> Option<Pair> {
        Self::with(dp, dr, setup_php, |_| {}, "")
    }
    fn with(
        dp: &'static str,
        dr: &'static str,
        setup_php: &str,
        setup: impl Fn(&mut rf_core::AppBuilder),
        php_prefix: &str,
    ) -> Option<Pair> {
        let _a = boot(dp, |b| {
            register_meta(b);
            setup(b)
        })?;
        let app = boot(dr, |b| {
            register_meta(b);
            setup(b)
        })?;
        if !setup_php.is_empty() {
            php(dp, 1, setup_php);
            php(dr, 1, setup_php);
        }
        Some(Pair {
            dp,
            php_prefix: php_prefix.to_string(),
            app,
            pats: vec![
                DATES,
                r#""guid":\{[^}]*\}"#,
                // Built-in non-post types' permalinks need rf-rewrite's get_permalink bridge.
                r#""link":"http:\\/\\/127.0.0.1:8081\\/\?(p=\d+|wp_block=[a-z0-9-]+)""#,
            ],
            failures: Default::default(),
        })
    }
    /// Run on both sides; record a failure on difference. Returns the Rust output.
    fn same(&self, user: u64, req: Req) -> String {
        let p = php(
            self.dp,
            user,
            &format!("{PHP_META}\n{}\n{}", self.php_prefix, php_rest_code(&req)),
        );
        let r = rust_rest(&self.app, user, &req);
        let (a, b) = (normalize(&p, &self.pats), normalize(&r, &self.pats));
        if a != b {
            self.failures.borrow_mut().push(format!(
                "{} {} (user {user}): {}\n--- php ---\n{}\n--- rust ---\n{}",
                req.method,
                req.route,
                diff(&a, &b),
                a.chars().take(2500).collect::<String>(),
                b.chars().take(2500).collect::<String>()
            ));
        }
        r
    }
    fn sql(&self, db: &str, sql: &str) -> Vec<String> {
        let d = rf_core::Db::connect(&rf_core::testing::test_config(db)).unwrap();
        d.get_col(sql, ()).unwrap()
    }
    fn same_rows(&self, dr: &str, sql: &str) {
        let (p, r) = (self.sql(self.dp, sql), self.sql(dr, sql));
        if p != r {
            self.failures
                .borrow_mut()
                .push(format!("rows differ for {sql}\n php: {p:?}\nrust: {r:?}"));
        }
    }
    fn finish(&self) {
        let f = self.failures.borrow();
        assert!(f.is_empty(), "{} differences:\n{}", f.len(), f.join("\n=====\n"));
    }
}

/// Meta registered with show_in_rest on both sides (rf-models' register_meta / PHP snippet).
fn register_meta(b: &mut rf_core::AppBuilder) {
    use rf_models::meta::{RegisterMetaArgs, register_meta, register_post_meta};
    register_post_meta(
        b,
        "post",
        "rf_str",
        RegisterMetaArgs {
            r#type: "string".into(),
            single: true,
            show_in_rest: Value::Bool(true),
            default: Some(json!("dflt")),
            ..Default::default()
        },
    );
    register_post_meta(
        b,
        "post",
        "rf_list",
        RegisterMetaArgs {
            r#type: "integer".into(),
            single: false,
            show_in_rest: Value::Bool(true),
            ..Default::default()
        },
    );
    register_post_meta(
        b,
        "post",
        "rf_obj",
        RegisterMetaArgs {
            r#type: "object".into(),
            single: true,
            show_in_rest: json!({"schema": {"type": "object", "properties": {"a": {"type": "integer"}, "b": {"type": "string"}}}}),
            ..Default::default()
        },
    );
    register_meta(
        b,
        "term",
        "rf_color",
        RegisterMetaArgs {
            object_subtype: "category".into(),
            r#type: "string".into(),
            single: true,
            show_in_rest: json!({"schema": {"format": "hex-color"}}),
            ..Default::default()
        },
    );
}

/// `prepend_attachment` (the_content, post-template.php + media) belongs to rf-query/rf-media;
/// the PHP side runs without it.
const PHP_META: &str = r#"
remove_filter( 'the_content', 'prepend_attachment' );
register_post_meta( 'post', 'rf_str', array( 'type' => 'string', 'single' => true, 'show_in_rest' => true, 'default' => 'dflt' ) );
register_post_meta( 'post', 'rf_list', array( 'type' => 'integer', 'single' => false, 'show_in_rest' => true ) );
register_post_meta( 'post', 'rf_obj', array( 'type' => 'object', 'single' => true, 'show_in_rest' => array( 'schema' => array( 'type' => 'object', 'properties' => array( 'a' => array( 'type' => 'integer' ), 'b' => array( 'type' => 'string' ) ) ) ) ) );
register_term_meta( 'category', 'rf_color', array( 'type' => 'string', 'single' => true, 'show_in_rest' => array( 'schema' => array( 'format' => 'hex-color' ) ) ) );
"#;

/// The PHP side registers the same meta before each request.
fn php_rest_meta(db: &str, user: u64, req: &Req) -> String {
    php(db, user, &format!("{PHP_META}\n{}", php_rest_code(req)))
}

impl Pair {
    fn same_meta(&self, user: u64, req: Req) -> String {
        let p = php_rest_meta(self.dp, user, &req);
        let r = rust_rest(&self.app, user, &req);
        let (a, b) = (normalize(&p, &self.pats), normalize(&r, &self.pats));
        if a != b {
            self.failures.borrow_mut().push(format!(
                "{} {} (user {user}): {}\n--- php ---\n{}\n--- rust ---\n{}",
                req.method,
                req.route,
                diff(&a, &b),
                a.chars().take(2500).collect::<String>(),
                b.chars().take(2500).collect::<String>()
            ));
        }
        r
    }
}

fn id_of(out: &str) -> u64 {
    let v: Value = serde_json::from_str(out).unwrap();
    v["data"]["id"].as_u64().unwrap_or(0)
}

#[test]
fn users_write_match_php() {
    let (dp, dr) = ("rf_test_rest_wr_users_php", "rf_test_rest_wr_users_rust");
    let Some(t) = Pair::new(dp, dr, "") else { return };
    t.same(0, Req::new("POST", "/wp/v2/users").body(json!({"username": "x", "email": "x@example.org", "password": "p"})));
    t.same(1, Req::new("POST", "/wp/v2/users").body(json!({"username": "x"})));
    t.same(1, Req::new("POST", "/wp/v2/users").body(json!({"username": "bad name!", "email": "x@example.org", "password": "p"})));
    t.same(1, Req::new("POST", "/wp/v2/users").body(json!({"username": "admin", "email": "y@example.org", "password": "p"})));
    t.same(1, Req::new("POST", "/wp/v2/users").body(json!({"username": "z", "email": "admin@example.org", "password": "p"})));
    t.same(1, Req::new("POST", "/wp/v2/users").body(json!({"username": "z", "email": "z@example.org", "password": "p", "roles": ["nope"]})));
    let created = t.same(
        1,
        Req::new("POST", "/wp/v2/users").body(json!({
            "username": "editor1", "email": "ed@example.org", "password": "secret",
            "name": "Ed Itor", "first_name": "Ed", "last_name": "Itor", "nickname": "eddy",
            "description": "Bio <b>bold</b>", "url": "http://ed.example.org", "locale": "en_US",
            "roles": ["editor"], "slug": "ed-itor"
        })),
    );
    let id = id_of(&created);
    assert!(id > 1, "{created}");
    t.same(1, Req::get(&format!("/wp/v2/users/{id}")).query(json!({"context": "edit"})));
    t.same(0, Req::get(&format!("/wp/v2/users/{id}")));
    t.same(1, Req::new("POST", &format!("/wp/v2/users/{id}")).body(json!({"email": "bad"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/users/{id}")).body(json!({"username": "renamed"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/users/{id}")).body(json!({"slug": "admin"})));
    t.same(
        1,
        Req::new("POST", &format!("/wp/v2/users/{id}"))
            .body(json!({"roles": ["author"], "first_name": "E2", "url": "", "description": ""})),
    );
    t.same(id, Req::get("/wp/v2/users/me").query(json!({"context": "edit"})));
    t.same(id, Req::new("POST", "/wp/v2/users/me").body(json!({"roles": ["administrator"]})));
    t.same(id, Req::new("POST", "/wp/v2/users/1").body(json!({"name": "hack"})));
    t.same(id, Req::new("DELETE", "/wp/v2/users/1").query(json!({"force": true, "reassign": 1})));
    t.same(1, Req::get("/wp/v2/users").query(json!({"context": "edit", "roles": "author,editor"})));
    t.same(1, Req::get("/wp/v2/users").query(json!({"who": "authors", "orderby": "registered_date", "order": "desc"})));
    t.same(1, Req::get("/wp/v2/users").query(json!({"capabilities": "edit_posts", "search": "ed"})));
    t.same(0, Req::get("/wp/v2/users").query(json!({"has_published_posts": true})));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/users/{id}")));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/users/{id}")).query(json!({"force": true})));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/users/{id}")).query(json!({"force": true, "reassign": 999})));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/users/{id}")).query(json!({"force": true, "reassign": 1})));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/users/{id}")).query(json!({"force": true, "reassign": false})));
    t.same_rows(dr, "SELECT CONCAT(ID,'|',user_login,'|',user_nicename,'|',user_email,'|',user_url,'|',display_name) FROM wp_users ORDER BY ID");
    t.same_rows(dr, "SELECT CONCAT(user_id,'|',meta_key,'|',meta_value) FROM wp_usermeta WHERE meta_key NOT IN ('session_tokens') ORDER BY user_id, meta_key");
    t.finish();
}

#[test]
fn terms_and_meta_write_match_php() {
    let (dp, dr) = ("rf_test_rest_wr_terms_php", "rf_test_rest_wr_terms_rust");
    let Some(t) = Pair::new(dp, dr, "") else { return };
    let parent = t.same_meta(
        1,
        Req::new("POST", "/wp/v2/categories")
            .body(json!({"name": "Parent & Co", "description": "<b>d</b>", "meta": {"rf_color": "#abc"}})),
    );
    let pid = id_of(&parent);
    t.same_meta(1, Req::new("POST", "/wp/v2/categories").body(json!({"name": "Parent & Co"})));
    t.same_meta(1, Req::new("POST", "/wp/v2/categories").body(json!({"name": "Child", "parent": pid, "slug": "kid"})));
    t.same_meta(1, Req::new("POST", "/wp/v2/categories").body(json!({"name": "Orphan", "parent": 999})));
    t.same_meta(1, Req::new("POST", "/wp/v2/categories").body(json!({"name": "Bad", "meta": {"rf_color": "red"}})));
    t.same_meta(1, Req::new("POST", "/wp/v2/tags").body(json!({"name": "T", "parent": 1})));
    t.same_meta(1, Req::get("/wp/v2/categories").query(json!({"context": "edit", "orderby": "name", "hide_empty": false})));
    t.same_meta(1, Req::get("/wp/v2/categories").query(json!({"parent": pid})));
    t.same_meta(0, Req::get("/wp/v2/categories").query(json!({"exclude": [1], "orderby": "slug", "order": "desc"})));
    t.same_meta(1, Req::new("POST", &format!("/wp/v2/categories/{pid}")).body(json!({"parent": pid})));
    t.same_meta(1, Req::new("POST", &format!("/wp/v2/categories/{pid}")).body(json!({"meta": {"rf_color": null}, "name": "Renamed"})));
    t.same_meta(1, Req::new("DELETE", &format!("/wp/v2/categories/{pid}")));
    t.same_meta(1, Req::new("DELETE", "/wp/v2/categories/1").query(json!({"force": true})));

    // Post meta: string with default, multi integer list, object.
    let post = t.same_meta(
        1,
        Req::new("POST", "/wp/v2/posts").body(json!({
            "title": "Meta", "status": "publish",
            "meta": {"rf_str": "hello", "rf_list": [3, "4", 5], "rf_obj": {"a": "7", "b": "x"}}
        })),
    );
    let id = id_of(&post);
    t.same_meta(1, Req::get(&format!("/wp/v2/posts/{id}")).query(json!({"_fields": "meta"})));
    t.same_meta(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"meta": {"rf_list": [5], "rf_str": null}})));
    t.same_meta(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"meta": {"rf_list": ["x"]}})));
    t.same_meta(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"meta": {"rf_obj": {"a": "x"}}})));
    t.same_meta(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"meta": {"rf_obj": null, "unknown": 1}})));
    t.same_meta(0, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"meta": {"rf_str": "anon"}})));
    t.same_meta(1, Req::get(&format!("/wp/v2/posts/{id}")).query(json!({"_fields": "meta,id"})));
    t.same_rows(dr, "SELECT CONCAT(term_id,'|',name,'|',slug) FROM wp_terms ORDER BY term_id");
    t.same_rows(dr, "SELECT CONCAT(term_taxonomy_id,'|',term_id,'|',taxonomy,'|',description,'|',parent,'|',count) FROM wp_term_taxonomy ORDER BY term_taxonomy_id");
    t.same_rows(dr, "SELECT CONCAT(meta_key,'|',meta_value) FROM wp_termmeta ORDER BY meta_id");
    t.same_rows(dr, "SELECT CONCAT(post_id,'|',meta_key,'|',meta_value) FROM wp_postmeta WHERE meta_key LIKE 'rf_%' ORDER BY meta_id");
    t.finish();
}

const ATTACHMENT: &str = r#"
$id = wp_insert_attachment( array( 'post_title' => 'Pic', 'post_mime_type' => 'image/jpeg', 'post_status' => 'inherit', 'post_content' => 'Desc', 'post_excerpt' => 'Cap', 'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2024/01/pic.jpg' ), '2024/01/pic.jpg', 1 );
update_post_meta( $id, '_wp_attachment_metadata', array( 'width' => 800, 'height' => 600, 'file' => '2024/01/pic.jpg', 'filesize' => 1234, 'sizes' => array( 'thumbnail' => array( 'file' => 'pic-150x150.jpg', 'width' => 150, 'height' => 150, 'mime-type' => 'image/jpeg', 'filesize' => 99 ) ), 'image_meta' => array( 'aperture' => '0', 'credit' => '', 'camera' => '', 'caption' => '', 'created_timestamp' => '0', 'copyright' => '', 'focal_length' => '0', 'iso' => '0', 'shutter_speed' => '0', 'title' => '', 'orientation' => '0', 'keywords' => array() ) ) );
update_post_meta( $id, '_wp_attachment_image_alt', 'Alt' );
echo $id;
"#;

#[test]
fn posts_attachments_blocks_write_match_php() {
    let (dp, dr) = ("rf_test_rest_wr_posts_php", "rf_test_rest_wr_posts_rust");
    let Some(t) = Pair::new(dp, dr, ATTACHMENT) else { return };
    let att = t.sql(dp, "SELECT MAX(ID) FROM wp_posts WHERE post_type = 'attachment'")[0].clone();
    t.same(0, Req::get(&format!("/wp/v2/media/{att}")));
    t.same(1, Req::get(&format!("/wp/v2/media/{att}")).query(json!({"context": "edit"})));
    t.same(1, Req::get("/wp/v2/media").query(json!({"media_type": "image", "mime_type": "image/jpeg"})));
    t.same(1, Req::get("/wp/v2/media").query(json!({"media_type": "video"})));
    t.same(
        1,
        Req::new("POST", &format!("/wp/v2/media/{att}"))
            .body(json!({"alt_text": "New alt", "caption": "C2", "description": "D2", "title": "T2", "post": 1})),
    );
    t.same(1, Req::new("POST", &format!("/wp/v2/media/{att}")).body(json!({"post": 999})));
    t.same(1, Req::new("POST", "/wp/v2/media").body(json!({"title": "no file"})));
    t.same(0, Req::new("POST", "/wp/v2/media").body(json!({"title": "no file"})));
    // upload_from_data() request checks.
    let up = |h: &[(&str, &str)]| {
        let mut r = Req::new("POST", "/wp/v2/media").raw("GIF89a-bytes");
        for (k, v) in h {
            r = r.header(k, v);
        }
        r
    };
    t.same(1, up(&[]));
    t.same(1, up(&[("content-type", "image/gif")]));
    t.same(1, up(&[("content-type", "image/gif"), ("content-disposition", "inline")]));
    t.same(1, up(&[("content-type", "image/gif"), ("content-disposition", "attachment; filename=\"a.gif\""), ("content-md5", "0123")]));
    t.same(1, Req::new("POST", "/wp/v2/media").body(json!({"post": att.parse::<u64>().unwrap()})));
    // create_item_from_url() checks.
    t.same(1, Req::new("POST", "/wp/v2/media").body(json!({"url": "http://example.org/"})));
    t.same(1, Req::new("POST", "/wp/v2/media").body(json!({"url": "http://example.org/x.php"})));
    t.same(0, Req::new("POST", "/wp/v2/media").body(json!({"url": "http://example.org/x.png"})));
    t.same(1, Req::get("/wp/v2/media").query(json!({"parent": 1})));

    // Featured media, sticky, format, terms.
    let post = t.same(
        1,
        Req::new("POST", "/wp/v2/posts").body(json!({
            "title": "Feat", "status": "publish", "featured_media": att.parse::<u64>().unwrap(),
            "sticky": true, "format": "gallery", "tags": [], "categories": [1]
        })),
    );
    let id = id_of(&post);
    t.same(0, Req::get(&format!("/wp/v2/posts/{id}")).embed(json!(true)));
    t.same(0, Req::get("/wp/v2/posts").query(json!({"sticky": true})));
    t.same(0, Req::get("/wp/v2/posts").query(json!({"sticky": false, "format": "standard"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"sticky": false, "format": "nope"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"featured_media": 999})));
    t.same(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"featured_media": 0, "format": "standard", "template": "nope"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/posts/{id}")).body(json!({"author": 1, "ping_status": "closed", "categories": []})));

    // Password protected content.
    let pw = t.same(
        1,
        Req::new("POST", "/wp/v2/posts").body(json!({
            "title": "Secret", "status": "publish", "password": "letmein",
            "content": "<p>Hidden</p>", "excerpt": "Hidden excerpt"
        })),
    );
    let pid = id_of(&pw);
    t.same(0, Req::get(&format!("/wp/v2/posts/{pid}")));
    t.same(0, Req::get(&format!("/wp/v2/posts/{pid}")).query(json!({"password": "wrong"})));
    t.same(0, Req::get(&format!("/wp/v2/posts/{pid}")).query(json!({"password": "letmein"})));
    t.same(0, Req::get("/wp/v2/posts").query(json!({"password": "x"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/posts/{pid}")).body(json!({"sticky": true})));

    // Synced patterns (wp_block).
    let blk = t.same(
        1,
        Req::new("POST", "/wp/v2/blocks").body(json!({
            "title": "Pattern", "status": "publish",
            "content": "<!-- wp:paragraph -->\n<p>P</p>\n<!-- /wp:paragraph -->",
            "wp_pattern_sync_status": "unsynced", "wp_pattern_category": []
        })),
    );
    let bid = id_of(&blk);
    t.same(1, Req::get(&format!("/wp/v2/blocks/{bid}")).query(json!({"context": "edit"})));
    t.same(0, Req::get(&format!("/wp/v2/blocks/{bid}")));
    t.same(1, Req::new("POST", &format!("/wp/v2/blocks/{bid}")).body(json!({"wp_pattern_sync_status": "", "excerpt": "x"})));
    t.same(1, Req::get("/wp/v2/blocks"));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/blocks/{bid}")).query(json!({"force": true})));

    // generated_slug / permalink_template (get_sample_permalink()).
    let d = t.same(1, Req::new("POST", "/wp/v2/posts").body(json!({"title": "Hello world!"})));
    t.same(1, Req::get(&format!("/wp/v2/posts/{}", id_of(&d))).query(json!({"context": "edit", "_fields": "slug,generated_slug,permalink_template,link"})));
    let d = t.same(1, Req::new("POST", "/wp/v2/pages").body(json!({"title": "", "status": "pending"})));
    t.same(1, Req::get(&format!("/wp/v2/pages/{}", id_of(&d))).query(json!({"context": "edit", "_fields": "slug,generated_slug,permalink_template"})));
    t.same(1, Req::new("POST", "/wp/v2/posts/1").body(json!({"title": "Sample Page", "slug": "custom"})));
    t.same(1, Req::get("/wp/v2/posts").query(json!({"context": "edit", "status": "publish,draft", "orderby": "id"})));
    t.same_rows(dr, "SELECT CONCAT(ID,'|',post_type,'|',post_status,'|',post_title,'|',post_name,'|',post_parent,'|',post_password,'|',post_excerpt,'|',post_content) FROM wp_posts ORDER BY ID");
    t.same_rows(dr, "SELECT CONCAT(post_id,'|',meta_key,'|',meta_value) FROM wp_postmeta WHERE meta_key NOT IN ('_edit_lock','_edit_last') ORDER BY post_id, meta_key, meta_value");
    t.same_rows(dr, "SELECT option_value FROM wp_options WHERE option_name = 'sticky_posts'");
    t.same_rows(dr, "SELECT CONCAT(object_id,'|',term_taxonomy_id) FROM wp_term_relationships ORDER BY object_id, term_taxonomy_id");
    t.finish();
}

#[test]
fn anonymous_comments_match_php() {
    let (dp, dr) = ("rf_test_rest_wr_anon_php", "rf_test_rest_wr_anon_rust");
    let Some(t) = Pair::with(
        dp,
        dr,
        "",
        |b| {
            b.hooks.add_filter(
                "rest_allow_anonymous_comments",
                "__return_true",
                10,
                |_, _, _| Value::Bool(true),
            );
        },
        "add_filter( 'rest_allow_anonymous_comments', '__return_true' ); $_SERVER['REMOTE_ADDR'] = '127.0.0.1'; $_SERVER['HTTP_USER_AGENT'] = '';",
    ) else {
        return;
    };
    let mut pats = t.pats.clone();
    pats.push(r#""author_avatar_urls":\{[^}]*\}"#);
    let t = Pair { pats, ..t };
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": "Anon"})));
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": "Anon", "author_name": "A"})));
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": "Anon", "author_name": "A", "author_email": "bad"})));
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": "Anon", "author_name": "A", "author_email": "a@example.org", "author_ip": "10.0.0.1"})));
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": "Anon", "author_name": "A", "author_email": "a@example.org", "author": 1})));
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 1, "content": "Anon", "author_name": "A", "author_email": "a@example.org", "status": "approved"})));
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 2, "content": "x", "author_name": "A", "author_email": "a@example.org", "type": "pingback"})));
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({"post": 3, "content": "draft", "author_name": "A", "author_email": "a@example.org"})));
    let c = t.same(
        0,
        Req::new("POST", "/wp/v2/comments").body(json!({
            "post": 1, "content": "Nice <script>x</script><b>post</b>", "author_name": "Ann <i>O</i>",
            "author_email": "ann@example.org", "author_url": "http://ann.example.org", "parent": 1
        })),
    );
    let id = id_of(&c);
    assert!(id > 1, "{c}");
    // Duplicate and flood.
    t.same(0, Req::new("POST", "/wp/v2/comments").body(json!({
        "post": 1, "content": "Nice <script>x</script><b>post</b>", "author_name": "Ann <i>O</i>",
        "author_email": "ann@example.org", "author_url": "http://ann.example.org", "parent": 1
    })));
    t.same(1, Req::get(&format!("/wp/v2/comments/{id}")).query(json!({"context": "edit"})));
    t.same(0, Req::get(&format!("/wp/v2/comments/{id}")));
    t.same(0, Req::get("/wp/v2/comments").query(json!({"author_email": "ann@example.org"})));
    t.same(1, Req::get("/wp/v2/comments").query(json!({"author_email": "ann@example.org", "status": "all"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/comments/{id}")).body(json!({"status": "spam"})));
    t.same(1, Req::get("/wp/v2/comments").query(json!({"status": "spam", "context": "edit"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/comments/{id}")).body(json!({"status": "trash"})));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/comments/{id}")).query(json!({"force": true})));
    t.same_rows(dr, "SELECT CONCAT(comment_ID,'|',comment_post_ID,'|',comment_author,'|',comment_author_email,'|',comment_author_url,'|',comment_author_IP,'|',comment_content,'|',comment_approved,'|',comment_type,'|',comment_parent,'|',user_id) FROM wp_comments ORDER BY comment_ID");
    t.same_rows(dr, "SELECT CONCAT(comment_id,'|',meta_key,'|',meta_value) FROM wp_commentmeta WHERE meta_key NOT LIKE '%time%' ORDER BY meta_id");
    t.same_rows(dr, "SELECT CONCAT(ID,'|',comment_count) FROM wp_posts ORDER BY ID");
    t.finish();
}

const CPT_PHP: &str = r#"
register_post_type( 'book', array( 'label' => 'Books', 'public' => true, 'show_in_rest' => true, 'rest_base' => 'books', 'has_archive' => true, 'supports' => array( 'title', 'editor', 'author', 'thumbnail', 'excerpt', 'custom-fields', 'revisions', 'page-attributes', 'comments', 'post-formats' ), 'taxonomies' => array( 'post_tag' ) ) );
register_post_type( 'chapter', array( 'labels' => array( 'name' => 'Chapters', 'singular_name' => 'Chapter' ), 'public' => false, 'show_ui' => true, 'hierarchical' => true, 'show_in_rest' => true, 'rest_namespace' => 'myplugin/v1', 'supports' => array( 'title', 'page-attributes' ) ) );
register_taxonomy( 'genre', array( 'book' ), array( 'label' => 'Genres', 'hierarchical' => true, 'show_in_rest' => true, 'rest_base' => 'genres', 'show_admin_column' => true ) );
register_taxonomy( 'mood', array( 'book', 'post' ), array( 'labels' => array( 'name' => 'Moods', 'singular_name' => 'Mood' ), 'show_in_rest' => true, 'rest_namespace' => 'myplugin/v1' ) );
register_rest_field( 'book', 'isbn', array(
    'get_callback' => function ( $obj ) { return 'isbn-' . $obj['id']; },
    'update_callback' => function ( $value, $post ) { if ( 'bad' === $value ) { return new WP_Error( 'isbn_bad', 'Bad ISBN', array( 'status' => 422 ) ); } update_post_meta( $post->ID, '_isbn', $value ); return true; },
    'schema' => array( 'type' => 'string', 'description' => 'ISBN', 'context' => array( 'view', 'edit' ), 'minLength' => 2 ),
) );
"#;

fn register_cpt(b: &mut rf_core::AppBuilder) {
    rf_models::post_types::register_post_type(
        b,
        "book",
        json!({"label": "Books", "public": true, "show_in_rest": true, "rest_base": "books", "has_archive": true,
               "supports": ["title", "editor", "author", "thumbnail", "excerpt", "custom-fields", "revisions", "page-attributes", "comments", "post-formats"],
               "taxonomies": ["post_tag"]}),
    )
    .unwrap();
    rf_models::post_types::register_post_type(
        b,
        "chapter",
        json!({"labels": {"name": "Chapters", "singular_name": "Chapter"}, "public": false, "show_ui": true, "hierarchical": true,
               "show_in_rest": true, "rest_namespace": "myplugin/v1", "supports": ["title", "page-attributes"]}),
    )
    .unwrap();
    rf_models::taxonomies::register_taxonomy_boot(
        b,
        "genre",
        json!(["book"]),
        json!({"label": "Genres", "hierarchical": true, "show_in_rest": true, "rest_base": "genres", "show_admin_column": true}),
    )
    .unwrap();
    rf_models::taxonomies::register_taxonomy_boot(
        b,
        "mood",
        json!(["book", "post"]),
        json!({"labels": {"name": "Moods", "singular_name": "Mood"}, "show_in_rest": true, "rest_namespace": "myplugin/v1"}),
    )
    .unwrap();
    rf_rest::fields::register_rest_field_boot(
        b,
        &["book"],
        "isbn",
        rf_rest::fields::RestFieldArgsBoot {
            get_callback: Some(std::sync::Arc::new(|_, obj, _, _, _| {
                Ok(json!(format!("isbn-{}", obj["id"])))
            })),
            update_callback: Some(std::sync::Arc::new(|ctx, value, post, _, _, _| {
                if value == "bad" {
                    return Ok(Err(rf_core::WpError::with_data(
                        "isbn_bad",
                        "Bad ISBN",
                        json!({"status": 422}),
                    )));
                }
                let id = rf_core::php::absint(&post["ID"]);
                rf_models::meta::update_post_meta(ctx, id, "_isbn", value.clone(), &json!(""))?;
                Ok(Ok(()))
            })),
            schema: Some(json!({"type": "string", "description": "ISBN", "context": ["view", "edit"], "minLength": 2})),
        },
    );
}

#[test]
fn custom_types_and_taxonomies_match_php() {
    let (dp, dr) = ("rf_test_rest_wr_cpt_php", "rf_test_rest_wr_cpt_rust");
    let Some(t) = Pair::with(dp, dr, "", register_cpt, CPT_PHP) else { return };
    let mut pats = t.pats.clone();
    // rf-models' plain get_permalink fallback urlencodes hierarchical slugs (`one%2Fone-1`).
    pats.push(r#"\?chapter=[^"]*""#);
    let t = Pair { pats, ..t };
    for user in [0, 1] {
        t.same(user, Req::get("/wp/v2/types").query(json!({"context": if user == 1 { "edit" } else { "view" }})));
        t.same(user, Req::get("/wp/v2/types/book"));
        t.same(user, Req::get("/wp/v2/types/chapter"));
        t.same(user, Req::get("/wp/v2/taxonomies").query(json!({"type": "book"})));
        t.same(user, Req::get("/wp/v2/taxonomies/mood").query(json!({"context": "edit"})));
        t.same(user, Req::get("/myplugin/v1"));
        t.same(user, Req::new("OPTIONS", "/wp/v2/books"));
        t.same(user, Req::new("OPTIONS", "/myplugin/v1/chapter"));
        t.same(user, Req::get("/wp/v2/books"));
    }
    let g = t.same(1, Req::new("POST", "/wp/v2/genres").body(json!({"name": "Sci-Fi"})));
    let gid = id_of(&g);
    let m = t.same(1, Req::new("POST", "/myplugin/v1/mood").body(json!({"name": "Happy"})));
    let mid = id_of(&m);
    let b = t.same(
        1,
        Req::new("POST", "/wp/v2/books").body(json!({
            "title": "Dune", "status": "publish", "content": "Spice", "genres": [gid], "mood": [mid],
            "tags": [], "menu_order": 4, "isbn": "978", "format": "aside"
        })),
    );
    let bid = id_of(&b);
    t.same(1, Req::new("POST", &format!("/wp/v2/books/{bid}")).body(json!({"isbn": "bad"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/books/{bid}")).body(json!({"isbn": "x"})));
    t.same(1, Req::new("POST", &format!("/wp/v2/books/{bid}")).body(json!({"genres": [999]})));
    t.same(0, Req::get(&format!("/wp/v2/books/{bid}")).embed(json!(true)));
    t.same(0, Req::get("/wp/v2/books").query(json!({"genres": [gid], "_fields": "id,isbn,genres,mood"})));
    t.same(0, Req::get("/wp/v2/books").query(json!({"genres": {"terms": [gid], "include_children": true}, "mood_exclude": [1]})));
    t.same(0, Req::get("/wp/v2/books").query(json!({"tax_relation": "OR", "genres": [gid], "mood": [mid]})));
    t.same(0, Req::get("/wp/v2/posts").query(json!({"mood": [mid]})));
    t.same(0, Req::get(&format!("/wp/v2/genres/{gid}")));
    t.same(0, Req::get("/myplugin/v1/mood").query(json!({"post": bid})));
    let c = t.same(1, Req::new("POST", "/myplugin/v1/chapter").body(json!({"title": "One", "status": "publish"})));
    let cid = id_of(&c);
    t.same(1, Req::new("POST", "/myplugin/v1/chapter").body(json!({"title": "One.1", "status": "publish", "parent": cid})));
    t.same(1, Req::get("/myplugin/v1/chapter").query(json!({"parent": [cid], "context": "edit"})));
    t.same(0, Req::get("/wp/v2/search").query(json!({"subtype": "book"})));
    t.same(0, Req::get("/wp/v2/search").query(json!({"type": "term", "subtype": "genre"})));
    t.same(1, Req::get(&format!("/wp/v2/books/{bid}/revisions")));
    t.same(1, Req::new("DELETE", &format!("/wp/v2/books/{bid}")));
    t.same_rows(dr, "SELECT CONCAT(post_id,'|',meta_key,'|',meta_value) FROM wp_postmeta WHERE meta_key = '_isbn' ORDER BY meta_id");
    t.same_rows(dr, "SELECT CONCAT(object_id,'|',term_taxonomy_id) FROM wp_term_relationships ORDER BY object_id, term_taxonomy_id");
    t.finish();
}

#[test]
fn batch_writes_match_php() {
    let (dp, dr) = ("rf_test_rest_wr_batch_php", "rf_test_rest_wr_batch_rust");
    let Some(t) = Pair::new(dp, dr, "") else { return };
    t.same(1, Req::new("POST", "/batch/v1").body(json!({"requests": [
        {"path": "/wp/v2/posts", "body": {"title": "B1", "status": "publish"}},
        {"path": "/wp/v2/posts?context=edit", "body": {"title": "B2"}},
        {"method": "PUT", "path": "/wp/v2/posts/1", "body": {"title": "Edited by batch"}},
        {"method": "DELETE", "path": "/wp/v2/posts/1"},
        {"path": "/wp/v2/tags", "body": {"name": "batched"}},
        {"path": "/wp/v2/posts", "body": {"status": "bogus"}},
        {"path": "/wp/v2/comments", "body": {"post": 1, "content": "x"}},
        {"path": "http://example.org/wp/v2/posts"},
        {"path": "/wp/v2/types"},
        {"method": "PATCH", "path": "/wp/v2/settings", "body": {"title": "Batched"}}
    ]})));
    t.same(1, Req::new("POST", "/batch/v1").body(json!({"validation": "require-all-validate", "requests": [
        {"path": "/wp/v2/posts", "body": {"title": "V1"}},
        {"path": "/wp/v2/posts", "body": {"title": "V2", "author": "x"}}
    ]})));
    t.same(1, Req::new("POST", "/batch/v1").body(json!({"validation": "require-all-validate", "requests": [
        {"path": "/wp/v2/posts", "body": {"title": "V3"}},
        {"path": "/wp/v2/pages", "body": {"title": "V4", "headers": {"x": "y"}}, "headers": {"X-Custom": ["a", "b"]}}
    ]})));
    t.same(0, Req::new("POST", "/batch/v1").body(json!({"requests": [
        {"path": "/wp/v2/posts", "body": {"title": "anon"}}
    ]})));
    t.same(1, Req::new("POST", "/batch/v1").body(json!({"requests": (0..26).map(|_| json!({"path": "/wp/v2/posts"})).collect::<Vec<_>>()})));
    t.same_rows(dr, "SELECT CONCAT(ID,'|',post_type,'|',post_status,'|',post_title) FROM wp_posts ORDER BY ID");
    t.same_rows(dr, "SELECT option_value FROM wp_options WHERE option_name = 'blogname'");
    t.finish();
}

const SETTINGS_PHP: &str = r#"
register_setting( 'rf', 'rf_list', array( 'type' => 'array', 'show_in_rest' => array( 'schema' => array( 'items' => array( 'type' => 'string', 'enum' => array( 'a', 'b', 'c' ) ) ) ), 'default' => array( 'a' ) ) );
register_setting( 'rf', 'rf_obj', array( 'type' => 'object', 'show_in_rest' => array( 'name' => 'rfObject', 'schema' => array( 'properties' => array( 'n' => array( 'type' => 'integer', 'minimum' => 1 ), 's' => array( 'type' => 'string' ) ) ) ) ) );
register_setting( 'rf', 'rf_num', array( 'type' => 'number', 'show_in_rest' => true, 'default' => 1.5, 'description' => 'A number.', 'label' => 'Num' ) );
register_setting( 'rf', 'rf_hidden', array( 'type' => 'string', 'show_in_rest' => false ) );
register_setting( 'rf', 'rf_choice', array( 'type' => 'string', 'show_in_rest' => array( 'schema' => array( 'enum' => array( 'x', 'y' ) ) ), 'default' => 'x' ) );
"#;

fn register_settings(b: &mut rf_core::AppBuilder) {
    use rf_rest::settings::register_setting_boot;
    register_setting_boot(b, "rf", "rf_list", json!({"type": "array", "show_in_rest": {"schema": {"items": {"type": "string", "enum": ["a", "b", "c"]}}}, "default": ["a"]}), None);
    register_setting_boot(b, "rf", "rf_obj", json!({"type": "object", "show_in_rest": {"name": "rfObject", "schema": {"properties": {"n": {"type": "integer", "minimum": 1}, "s": {"type": "string"}}}}}), None);
    register_setting_boot(b, "rf", "rf_num", json!({"type": "number", "show_in_rest": true, "default": 1.5, "description": "A number.", "label": "Num"}), None);
    register_setting_boot(b, "rf", "rf_hidden", json!({"type": "string", "show_in_rest": false}), None);
    register_setting_boot(b, "rf", "rf_choice", json!({"type": "string", "show_in_rest": {"schema": {"enum": ["x", "y"]}}, "default": "x"}), None);
}

#[test]
fn custom_settings_match_php() {
    let (dp, dr) = ("rf_test_rest_wr_settings_php", "rf_test_rest_wr_settings_rust");
    let Some(t) = Pair::with(dp, dr, "", register_settings, SETTINGS_PHP) else { return };
    t.same(1, Req::get("/wp/v2/settings"));
    t.same(1, Req::new("OPTIONS", "/wp/v2/settings"));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"rf_list": ["b", "z"]})));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"rfObject": {"n": 0}})));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"rfObject": {"n": 2, "s": "t", "extra": 1}})));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"rf_num": "abc"})));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"rf_num": "2.25", "rf_choice": "y", "rf_list": ["c", "a"], "rf_hidden": "no"})));
    t.same(1, Req::get("/wp/v2/settings"));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"rf_choice": null, "rf_list": null})));
    t.same(1, Req::get("/wp/v2/settings").query(json!({"_fields": "rf_list,rf_choice,rfObject,rf_num"})));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"use_smilies": false, "posts_per_page": "7", "default_comment_status": "closed"})));
    t.same(1, Req::new("POST", "/wp/v2/settings").body(json!({"use_smilies": true, "rf_num": 0})));
    t.same_rows(dr, "SELECT CONCAT(option_name,'|',option_value,'|',autoload) FROM wp_options WHERE option_name LIKE 'rf\\_%' ORDER BY option_name");
    t.finish();
}
