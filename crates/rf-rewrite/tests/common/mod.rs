//! Shared helpers for the differential tests: a scratch copy of the reference database,
//! a configured app, and the `wp-php` oracle (real WordPress 7.1.5) run against the same
//! scratch database. Tests are skipped (pass with a note) when MySQL or PHP is missing.
#![allow(dead_code)]

use rf_core::http::Request;
use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{App, Ctx, Value};
use std::process::Command;
use std::sync::Arc;

pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

/// Whether the dev MySQL and the PHP oracle are available.
pub fn available() -> bool {
    if rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_err() {
        eprintln!("skipped: dev MySQL not available");
        return false;
    }
    if !std::path::Path::new(WP_PHP).exists() {
        eprintln!("skipped: wp-php oracle not available");
        return false;
    }
    true
}

/// Create the scratch database `db` (a copy of wp_ref), run `sql` on it, and build an app
/// with rf-models, rf-auth and rf-rewrite registered.
pub fn app(db: &str, sql: &[String]) -> Arc<App> {
    let mut b = test_builder(db);
    for q in sql {
        b.db.as_ref().unwrap().query(q, ()).unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    rf_models::register(&mut b);
    rf_auth::register(&mut b);
    rf_rewrite::register(&mut b);
    b.build()
}

/// SQL setting an option on the scratch database.
pub fn set_option(name: &str, value: &str) -> String {
    let v = value.replace('\\', "\\\\").replace('\'', "\\'");
    format!(
        "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('{name}', '{v}', 'on') \
         ON DUPLICATE KEY UPDATE option_value = VALUES(option_value)"
    )
}

/// A request context for `path_query` on host 127.0.0.1:8081.
pub fn ctx(app: &Arc<App>, path_query: &str) -> Ctx {
    let mut req = Request::get(path_query);
    req.host = "127.0.0.1:8081".into();
    Ctx::new(app.clone(), req)
}

/// Run PHP in the reference WordPress against database `db`; returns stdout.
pub fn php(db: &str, code: &str) -> String {
    php_as(db, 0, code)
}

/// [`php`] as user `user` (0 = logged out).
pub fn php_as(db: &str, user: u64, code: &str) -> String {
    assert!(db.starts_with("rf_test_"), "the oracle must only run against scratch databases");
    let mut cmd = Command::new(WP_PHP);
    cmd.arg(code).env("RF_WP_DB", db);
    if user > 0 {
        cmd.env("WP_USER", user.to_string());
    }
    let out = cmd.output().expect("run wp-php");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() {
        panic!("wp-php failed: {}\n{}", String::from_utf8_lossy(&out.stderr), stdout);
    }
    stdout
}

/// Run PHP and parse its (last line) JSON output.
pub fn php_json(db: &str, code: &str) -> Value {
    php_json_as(db, 0, code)
}

/// [`php_json`] as user `user`.
pub fn php_json_as(db: &str, user: u64, code: &str) -> Value {
    let out = php_as(db, user, code);
    let line = out.lines().last().unwrap_or("null");
    serde_json::from_str(line).unwrap_or_else(|e| panic!("bad JSON from PHP ({e}): {out}"))
}

/// Standard content used by the link / parse / canonical tests. Returns SQL statements.
/// Posts (IDs fixed): 1 hello-world (existing), 2 sample-page (existing page),
/// 10 "second-post" 2024-03-05, 11 "123" numeric slug post, 12 parent page "parent",
/// 13 child page "child" (parent 12), 14 attachment "photo" (parent 10),
/// 15 private post "secret", 16 draft "drafty", 17 unattached attachment "loose",
/// 18 "multi-page" post with <!--nextpage-->, 19 page "blog" (posts page candidate).
/// Terms: 2 category "news" (child "local" 3), 4 tag "featured". User 2 "editor-jane".
pub fn content_sql() -> Vec<String> {
    let post = |id: u64, name: &str, title: &str, ptype: &str, status: &str, parent: u64, date: &str, content: &str| {
        format!(
            "INSERT INTO wp_posts (ID, post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, \
             post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, post_modified, \
             post_modified_gmt, post_content_filtered, post_parent, guid, menu_order, post_type, post_mime_type, comment_count) \
             VALUES ({id}, 1, '{date}', '{date}', '{content}', '{title}', '', '{status}', 'open', 'open', '', '{name}', '', '', \
             '{date}', '{date}', '', {parent}, 'http://127.0.0.1:8081/?p={id}', 0, '{ptype}', '{mime}', 0)",
            mime = if ptype == "attachment" { "image/jpeg" } else { "" }
        )
    };
    vec![
        post(10, "second-post", "Second Post", "post", "publish", 0, "2024-03-05 10:20:30", "Hello"),
        post(11, "123", "Numeric", "post", "publish", 0, "2024-04-01 08:00:00", "Num"),
        post(12, "parent", "Parent", "page", "publish", 0, "2024-01-01 00:00:00", "P"),
        post(13, "child", "Child", "page", "publish", 12, "2024-01-02 00:00:00", "C"),
        post(14, "photo", "Photo", "attachment", "inherit", 10, "2024-03-05 10:21:00", ""),
        post(15, "secret", "Secret", "post", "private", 0, "2024-05-01 00:00:00", "S"),
        post(16, "drafty", "Drafty", "post", "draft", 0, "2024-05-02 00:00:00", "D"),
        post(17, "loose", "Loose", "attachment", "inherit", 0, "2024-05-03 00:00:00", ""),
        post(18, "multi-page", "Multi", "post", "publish", 0, "2024-06-01 00:00:00", "a<!--nextpage-->b<!--nextpage-->c"),
        post(19, "blog", "Blog", "page", "publish", 0, "2024-01-03 00:00:00", ""),
        "INSERT INTO wp_postmeta (post_id, meta_key, meta_value) VALUES (14, '_wp_attached_file', '2024/03/photo.jpg'), (17, '_wp_attached_file', '2024/05/loose.jpg')".into(),
        "INSERT INTO wp_terms (term_id, name, slug, term_group) VALUES (2, 'News', 'news', 0), (3, 'Local', 'local', 0), (4, 'Featured', 'featured', 0)".into(),
        "INSERT INTO wp_term_taxonomy (term_taxonomy_id, term_id, taxonomy, description, parent, count) VALUES (2, 2, 'category', '', 0, 1), (3, 3, 'category', '', 2, 1), (4, 4, 'post_tag', '', 0, 1)".into(),
        "INSERT INTO wp_term_relationships (object_id, term_taxonomy_id, term_order) VALUES (10, 3, 0), (10, 4, 0), (18, 2, 0)".into(),
        "DELETE FROM wp_term_relationships WHERE object_id = 10 AND term_taxonomy_id = 1".into(),
        "INSERT INTO wp_users (ID, user_login, user_pass, user_nicename, user_email, user_url, user_registered, user_activation_key, user_status, display_name) VALUES (2, 'jane', '', 'editor-jane', 'Jane@Example.com', '', '2024-01-01 00:00:00', '', 0, 'Jane Doe')".into(),
        "INSERT INTO wp_usermeta (user_id, meta_key, meta_value) VALUES (2, 'wp_capabilities', 'a:1:{s:6:\"editor\";b:1;}')".into(),
        "UPDATE wp_posts SET post_author = 2 WHERE ID = 10".into(),
        "INSERT INTO wp_links (link_id, link_url, link_name, link_image, link_target, link_description, link_visible, link_owner, link_rating, link_updated, link_rel, link_notes, link_rss) VALUES (1, 'http://example.org/', 'Example', '', '', '', 'Y', 1, 0, '2024-01-01 00:00:00', '', '', '')".into(),
    ]
}
