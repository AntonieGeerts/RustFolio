//! Differential upgrade tests: two copies of the reference install are turned into the
//! same "old" database (an older `db_version` plus legacy data), then one is upgraded by
//! PHP's `wp_upgrade()` (through `wp-php` with `$wpdb` switched to it) and the other by
//! RustFolio's [`rf_schema::upgrade`]. Every table is compared afterwards (structure and
//! rows). Skipped when MySQL or PHP is unavailable.

mod common;

use common::*;
use rf_core::{Ctx, Db, DbRow};

/// Legacy data shared by the scenarios (applied to both copies).
const LEGACY_SQL: &[&str] = &[
    // Options that older versions did not have (populate_options() adds them back).
    "DELETE FROM wp_options WHERE option_name IN ('wp_notes_notify','user_count','db_upgraded','wp_page_for_privacy_policy','show_comments_cookies_opt_in','initial_db_version','wp_force_deactivated_plugins','auto_update_core_dev','fresh_site')",
    // Options renamed / removed by the upgrade routines.
    "INSERT INTO wp_options (option_name, option_value, autoload) VALUES
        ('comment_whitelist', '1', 'yes'), ('blacklist_keys', 'spam\nviagra', 'yes'),
        ('use_bbcode', '1', 'yes'), ('can_compress_scripts', '1', 'no'), ('recently_activated', 'a:0:{}', 'yes'),
        ('theme_mods_twentyten', 'a:1:{i:0;b:0;}', 'yes'), ('rss_0123456789abcdef0123456789abcdef', 'x', 'yes'),
        ('_transient_dirsize_cache', 'a:0:{}', 'yes'), ('upgrade_500_was_gutenberg_active', '1', 'yes')",
    "UPDATE wp_options SET option_value = 'a:3:{i:0;s:19:\"akismet/akismet.php\";i:1;s:11:\"mp6/mp6.php\";i:2;s:9:\"hello.php\";}' WHERE option_name = 'active_plugins'",
    "UPDATE wp_options SET option_value = 'a:2:{s:9:\"a/a.php\";s:8:\"callback\";s:9:\"b/b.php\";a:1:{i:0;O:8:\"stdClass\":0:{}}}', autoload = 'yes' WHERE option_name = 'uninstall_plugins'",
    "UPDATE wp_options SET option_value = 'http://rpc.pingomatic.com/' WHERE option_name = 'ping_sites'",
    "UPDATE wp_options SET option_value = '1' WHERE option_name = 'thread_comments_depth'",
    "UPDATE wp_options SET autoload = 'yes' WHERE autoload = 'on'",
    "UPDATE wp_options SET autoload = 'no' WHERE autoload = 'off'",
    // User meta from old admin screens.
    "INSERT INTO wp_usermeta (user_id, meta_key, meta_value) VALUES
        (1, 'wp_metaboxorder_post', 'x'), (1, 'manageedit-tagscolumnshidden', 'x'), (1, 'screen_layout_dashboard', '2'),
        (1, 'wp_closedpostboxes_page', 'a:0:{}'), (1, 'show_admin_bar_admin', 'true'), (1, 'themes_last_view', 'x'),
        (1, 'plugins_last_view', 'all'), (1, 'wp_user-settings', 'wplink=1&editor=html')",
    "UPDATE wp_usermeta SET meta_value = 'fresh' WHERE meta_key = 'admin_color'",
    "UPDATE wp_users SET user_activation_key = '123:abc'",
    // Content.
    "INSERT INTO wp_postmeta (post_id, meta_key, meta_value) VALUES (1, '_post_restored_from', 'a:0:{}'), (2, 'old_slug', 'old-sample')",
    "INSERT INTO wp_posts (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, post_name, to_ping, pinged, post_modified, post_modified_gmt, post_content_filtered, guid, post_type)
        VALUES (1, '0000-00-00 00:00:00', '0000-00-00 00:00:00', 'draft', 'Old draft', '', 'draft', '', '', '', '2010-01-02 03:04:05', '2010-01-02 03:04:05', '', 'http://127.0.0.1:8081/?p=100', 'post')",
    "INSERT INTO wp_terms (name, slug, term_group) VALUES ('Standard', 'post-format-standard', 0)",
    "INSERT INTO wp_term_taxonomy (term_id, taxonomy, description, parent, count) SELECT term_id, 'post_format', '', 0, 1 FROM wp_terms WHERE slug = 'post-format-standard'",
    "INSERT INTO wp_term_relationships (object_id, term_taxonomy_id) SELECT 1, term_taxonomy_id FROM wp_term_taxonomy WHERE taxonomy = 'post_format'",
    // An oversized HTML comment (upgrade_430_fix_comments()) with a reply and meta.
    "INSERT INTO wp_comments (comment_ID, comment_post_ID, comment_author, comment_date, comment_date_gmt, comment_content, comment_approved, comment_type)
        VALUES (50, 1, 'x', '2016-01-01 00:00:00', '2016-01-01 00:00:00', CONCAT('<b>', REPEAT('a', 65520), '</b>'), '1', 'comment'),
               (51, 1, 'y', '2016-01-02 00:00:00', '2016-01-02 00:00:00', 'reply', '1', 'comment')",
    "UPDATE wp_comments SET comment_parent = 50 WHERE comment_ID = 51",
    "INSERT INTO wp_commentmeta (comment_id, meta_key, meta_value) VALUES (50, 'k', 'v')",
    "UPDATE wp_posts SET comment_count = 3 WHERE ID = 1",
];

fn setup(db: &Db, db_version: u64) {
    for sql in LEGACY_SQL {
        db.query(sql, ()).unwrap_or_else(|e| panic!("{e}: {sql}"));
    }
    db.query(
        "UPDATE wp_options SET option_value = ? WHERE option_name = 'db_version'",
        (db_version.to_string(),),
    )
    .unwrap();
}

/// Remove capabilities that later `populate_roles_*()` add.
fn strip_new_caps(ctx: &Ctx) {
    let mut r = rf_schema::roles::Roles::load(ctx);
    for cap in [
        "edit_dashboard",
        "update_plugins",
        "delete_plugins",
        "install_plugins",
        "update_themes",
        "install_themes",
        "update_core",
        "list_users",
        "export",
    ] {
        r.remove_cap("administrator", cap);
    }
    r.add_cap("administrator", "add_users");
    r.add_cap("editor", "add_users");
    r.save(ctx).unwrap();
}

fn rows(db: &Db, sql: &str) -> Vec<DbRow> {
    db.get_results(sql, ()).unwrap()
}

/// The cron array as a sorted list of `timestamp|hook|key|event` entries, with timestamps
/// scheduled during the upgrade (relative to now) replaced by `RECENT`.
fn cron_entries(raw: &str) -> String {
    let now = chrono::Utc::now().timestamp();
    let v = rf_core::php::maybe_unserialize(raw);
    let mut out: Vec<String> = Vec::new();
    if let rf_core::Value::Object(m) = v {
        for (ts, hooks) in m {
            if ts == "version" {
                out.push(format!("version={}", rf_core::php::to_php_string(&hooks)));
                continue;
            }
            let t: i64 = ts.parse().unwrap_or(0);
            let ts = if (now - 600..now + 600).contains(&t) {
                "RECENT".to_string()
            } else {
                ts
            };
            if let rf_core::Value::Object(hooks) = hooks {
                for (hook, events) in hooks {
                    if let rf_core::Value::Object(events) = events {
                        for (key, ev) in events {
                            out.push(format!(
                                "{ts}|{hook}|{key}|{}",
                                rf_core::php::serialize(&ev)
                            ));
                        }
                    }
                }
            }
        }
    }
    out.sort();
    out.join("\n")
}

fn options(db: &Db) -> Vec<(String, String, String)> {
    rows(
        db,
        "SELECT option_name, option_value, autoload FROM wp_options ORDER BY option_name",
    )
    .into_iter()
    .map(|r| {
        let mut v = r.s("option_value").to_string();
        if r.s("option_name") == "cron" {
            v = cron_entries(&v);
        }
        (
            r.s("option_name").to_string(),
            v,
            r.s("autoload").to_string(),
        )
    })
    .collect()
}

fn run(name: &str, db_version: u64, roles: bool) {
    let php_name = format!("rf_test_schema_upgphp_{name}");
    let rs_name = format!("rf_test_schema_upgrs_{name}");
    let Some(php_app) = reference_copy(&php_name) else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let app = reference_copy(&rs_name).unwrap();
    for a in [&php_app, &app] {
        let ctx = cli(a);
        setup(ctx.db(), db_version);
        if roles {
            strip_new_caps(&ctx);
        }
    }

    let code = format!(
        r#"require_once ABSPATH . 'wp-admin/includes/upgrade.php';
$wpdb->select( '{php_name}' );
wp_cache_flush();
$GLOBALS['wp_roles'] = null;
wp_installing( true ); // wp-admin/upgrade.php defines WP_INSTALLING.
wp_upgrade();
$wpdb->select( DB_NAME );
echo 'ok';"#
    );
    match wp_php(&code) {
        Some(out) if out.trim().ends_with("ok") => {}
        other => {
            eprintln!("skipping: wp-php unavailable ({other:?})");
            return;
        }
    }

    let ctx = cli(&app);
    assert!(rf_schema::upgrade(&ctx).unwrap());

    let ours = ctx.db().clone();
    let php = cli(&php_app).db().clone();
    let (a, b) = (options(&ours), options(&php));
    for (x, y) in a.iter().zip(b.iter()) {
        assert_eq!(x, y, "[{name}] option");
    }
    assert_eq!(a.len(), b.len(), "[{name}] number of options");
    for sql in [
        "SELECT * FROM wp_posts ORDER BY ID",
        "SELECT * FROM wp_postmeta ORDER BY meta_id",
        "SELECT * FROM wp_comments ORDER BY comment_ID",
        "SELECT * FROM wp_commentmeta ORDER BY meta_id",
        "SELECT * FROM wp_terms ORDER BY term_id",
        "SELECT * FROM wp_term_taxonomy ORDER BY term_taxonomy_id",
        "SELECT * FROM wp_term_relationships ORDER BY object_id, term_taxonomy_id",
        "SELECT * FROM wp_termmeta ORDER BY meta_id",
        "SELECT * FROM wp_users ORDER BY ID",
        "SELECT * FROM wp_usermeta ORDER BY umeta_id",
        "SELECT * FROM wp_links",
    ] {
        assert_eq!(rows(&ours, sql), rows(&php, sql), "[{name}] {sql}");
    }
    let tables = ours.get_col("SHOW TABLES", ()).unwrap();
    assert_eq!(tables, php.get_col("SHOW TABLES", ()).unwrap());
    for t in tables {
        assert_eq!(
            show_create(&ours, &t),
            show_create(&php, &t),
            "[{name}] SHOW CREATE TABLE {t}"
        );
    }
    // The routines really ran (both sides agree, so check one).
    let var = |sql: &str| ours.get_var(sql, ()).unwrap();
    if db_version < 32364 {
        assert_eq!(
            var("SELECT COUNT(*) FROM wp_comments WHERE comment_ID = 50").as_deref(),
            Some("0")
        );
        assert_eq!(
            var("SELECT comment_parent FROM wp_comments WHERE comment_ID = 51").as_deref(),
            Some("0")
        );
        assert_eq!(
            var("SELECT COUNT(*) FROM wp_commentmeta WHERE comment_id = 50").as_deref(),
            Some("0")
        );
    }
    if db_version < 22422 {
        assert_eq!(
            var("SELECT COUNT(*) FROM wp_terms WHERE slug = 'post-format-standard'").as_deref(),
            Some("0")
        );
    }
    if db_version < 26691 {
        let plugins =
            var("SELECT option_value FROM wp_options WHERE option_name = 'active_plugins'")
                .unwrap();
        assert!(!plugins.contains("mp6"), "{plugins}");
    }
    if db_version < 48575 {
        let keys = var("SELECT option_value FROM wp_options WHERE option_name = 'disallowed_keys'")
            .unwrap();
        assert_eq!(keys, "spam\nviagra");
    }
    // A second run has nothing to do.
    assert!(!rf_schema::upgrade(&cli(&app)).unwrap());
}

/// WordPress 3.3 (db 19470): `upgrade_340()` … `upgrade_700()`, `pre_schema_upgrade()` and
/// `upgrade_430_fix_comments()`.
#[test]
fn upgrade_from_wordpress_3_3_matches_php() {
    run("wp33", 19470, false);
}

/// WordPress 2.5 (db 7000): every ported routine from `upgrade_250()` on, including the
/// role updates and the zero-date fix.
#[test]
fn upgrade_from_wordpress_2_5_matches_php() {
    run("wp25", 7000, true);
}

/// WordPress 5.9 (db 51917): only the recent routines.
#[test]
fn upgrade_from_wordpress_5_9_matches_php() {
    run("wp59", 51917, false);
}
