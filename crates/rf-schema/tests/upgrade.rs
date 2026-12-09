//! wp_upgrade() / is_blog_installed() against real databases. The expected option diff of
//! the 51917 → current upgrade was captured by running PHP's `wp_upgrade()` (as
//! wp-admin/upgrade.php does, with `WP_INSTALLING`) on a PHP install with the same modifications (db_version 51917, http ping sites, `fresh`
//! admin colour, legacy autoload values, missing `user_count` / `wp_notes_notify`).

mod common;

use common::*;
use rf_core::{RfError, Value};
use rf_schema::{is_blog_installed, upgrade};
use std::collections::BTreeMap;
use std::sync::Mutex;

type Rows = BTreeMap<String, (String, String)>;

fn options(db: &rf_core::Db) -> Rows {
    db.get_results(
        "SELECT option_name, autoload, option_value FROM wp_options \
         WHERE option_name NOT LIKE '%transient%' AND option_name != 'cron'",
        (),
    )
    .unwrap()
    .into_iter()
    .map(|r| {
        (
            r.s("option_name").to_string(),
            (r.s("autoload").to_string(), r.s("option_value").to_string()),
        )
    })
    .collect()
}

static UPGRADE_ARGS: Mutex<Vec<Value>> = Mutex::new(Vec::new());

#[test]
fn upgrade_from_51917_matches_php() {
    let Some(app) = reference_copy("rf_test_schema_upgrade") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    let db = ctx.db();
    for sql in [
        "UPDATE wp_options SET option_value='51917' WHERE option_name='db_version'",
        "UPDATE wp_options SET option_value='http://rpc.pingomatic.com/\nhttp://rpc.twingly.com\nhttp://example.com/ping' WHERE option_name='ping_sites'",
        "UPDATE wp_options SET option_value='0' WHERE option_name='wp_attachment_pages_enabled'",
        "UPDATE wp_usermeta SET meta_value='fresh' WHERE meta_key='admin_color'",
        "DELETE FROM wp_options WHERE option_name IN ('wp_notes_notify','user_count','db_upgraded','theme_mods_oldtheme','use_bbcode','can_compress_scripts','recently_activated')",
        "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('theme_mods_oldtheme','a:0:{}','yes'),('use_bbcode','1','yes'),('can_compress_scripts','1','off'),('recently_activated','a:0:{}','on')",
        "UPDATE wp_options SET autoload='on' WHERE option_name IN ('fresh_site','wp_force_deactivated_plugins')",
    ] {
        db.query(sql, ()).unwrap();
    }
    let stylesheet = db
        .get_var(
            "SELECT option_value FROM wp_options WHERE option_name='stylesheet'",
            (),
        )
        .unwrap()
        .unwrap();
    let active_mods = format!("theme_mods_{stylesheet}");
    db.query(
        "DELETE FROM wp_options WHERE option_name = ?",
        (active_mods.as_str(),),
    )
    .unwrap();
    db.query(
        "INSERT INTO wp_options (option_name, option_value, autoload) VALUES (?, 'a:0:{}', 'yes')",
        (active_mods.as_str(),),
    )
    .unwrap();
    let ping_old = db
        .get_var(
            "SELECT option_value FROM wp_options WHERE option_name='ping_sites'",
            (),
        )
        .unwrap()
        .unwrap();
    assert!(ping_old.contains('\n'));

    rf_core::hooks::add_action(&ctx, "wp_upgrade", "test::capture", 10, |_ctx, args| {
        *UPGRADE_ARGS.lock().unwrap() = args.to_vec();
    });

    let before = options(db);
    assert!(upgrade(&ctx).unwrap());
    let after = options(db);

    let mut expected = before.clone();
    let set = |m: &mut Rows, k: &str, a: &str, v: &str| {
        m.insert(k.to_string(), (a.to_string(), v.to_string()));
    };
    set(
        &mut expected,
        "ping_sites",
        "on",
        "https://rpc.pingomatic.com/\nhttps://rpc.twingly.com\nhttp://example.com/ping",
    );
    set(
        &mut expected,
        "db_version",
        "on",
        &rf_core::WP_DB_VERSION.to_string(),
    );
    set(
        &mut expected,
        "wp_force_deactivated_plugins",
        "off",
        &before["wp_force_deactivated_plugins"].1,
    );
    set(&mut expected, "wp_attachment_pages_enabled", "on", "1");
    set(&mut expected, "fresh_site", "off", &before["fresh_site"].1);
    set(&mut expected, "theme_mods_oldtheme", "off", "a:0:{}");
    set(&mut expected, "recently_activated", "off", "a:0:{}");
    expected.remove("use_bbcode");
    expected.remove("can_compress_scripts");
    set(&mut expected, "wp_notes_notify", "on", "1");
    set(
        &mut expected,
        "user_count",
        "off",
        &db.get_var("SELECT COUNT(*) FROM wp_users", ())
            .unwrap()
            .unwrap(),
    );
    set(&mut expected, "db_upgraded", "auto", "1");

    let diff: Vec<_> = expected
        .keys()
        .chain(after.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|k| expected.get(*k) != after.get(*k))
        .map(|k| {
            format!(
                "{k}: expected {:?}, got {:?}",
                expected.get(k),
                after.get(k)
            )
        })
        .collect();
    assert!(
        diff.is_empty(),
        "option diff vs PHP wp_upgrade():\n{}",
        diff.join("\n")
    );

    let colors = db
        .get_col(
            "SELECT DISTINCT meta_value FROM wp_usermeta WHERE meta_key='admin_color'",
            (),
        )
        .unwrap();
    assert_eq!(colors, vec!["modern".to_string()]);
    // wp-admin/upgrade.php runs wp_upgrade() with WP_INSTALLING, so delete_transient()
    // only clears the object cache: the row stays (verified in tests/php_upgrade.rs).
    assert!(
        db.get_var("SELECT option_name FROM wp_options WHERE option_name='_transient_wp_core_block_css_files'", ())
            .unwrap()
            .is_some()
    );
    assert_eq!(
        *UPGRADE_ARGS.lock().unwrap(),
        vec![Value::from(rf_core::WP_DB_VERSION), Value::from(51917u64)]
    );
    assert!(rf_schema::db_delta(&ctx, "all", false).is_empty());

    // Already current: nothing to do.
    let ctx2 = cli(&app);
    assert!(!upgrade(&ctx2).unwrap());
    assert_eq!(options(ctx2.db()), after);
}

#[test]
fn is_blog_installed_states() {
    let Some(app) = reference_copy("rf_test_schema_installed") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    assert!(is_blog_installed(&ctx).unwrap());

    // Some WordPress tables but no siteurl → dead_db().
    ctx.db()
        .query("DELETE FROM wp_options WHERE option_name='siteurl'", ())
        .unwrap();
    let ctx = cli(&app);
    match is_blog_installed(&ctx) {
        Err(RfError::Halt(resp)) => {
            assert_eq!(resp.status, 500);
            assert_eq!(
                resp.header("Cache-Control"),
                Some("no-cache, must-revalidate, max-age=0, no-store, private")
            );
            let body = String::from_utf8(resp.body.clone()).unwrap();
            assert!(body.contains("<div class=\"wp-die-message\"><h1>Error establishing a database connection</h1></div>"));
            assert!(body.contains("<title>Database Error</title>"));
            // Byte-identical to PHP's dead_db() page (front end): PHP dies from
            // wp_not_installed() while wp-settings.php loads (bare dir='ltr', no robots).
            assert!(body.starts_with("<!DOCTYPE html>\n<html dir='ltr'>\n"));
            assert!(!body.contains("name='robots'"));
            if let Some(php) = php_load_db("rf_test_schema_installed", "") {
                assert_eq!(body, php);
            }
            // wp-admin: the verbose `$wpdb->error`.
            let ctx = cli(&app);
            ctx.env_mut().pagenow = "index.php".into();
            ctx.env_mut().is_admin = true;
            let Err(RfError::Halt(resp)) = is_blog_installed(&ctx) else {
                panic!("expected dead_db halt");
            };
            let body = String::from_utf8(resp.body.clone()).unwrap();
            assert!(body.contains("<title>WordPress &rsaquo; Error</title>"));
            if let Some(php) = php_load_db("rf_test_schema_installed", "define( 'WP_ADMIN', true );") {
                assert_eq!(body, php);
            }
        }
        other => panic!("expected dead_db halt, got {other:?}"),
    }

    let Some(empty) = empty_app("rf_test_schema_installed_empty") else {
        return;
    };
    let ctx = cli(&empty);
    assert!(!is_blog_installed(&ctx).unwrap());
    assert!(!upgrade(&ctx).unwrap());
}
