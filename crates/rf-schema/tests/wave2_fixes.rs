//! rf-schema's cron functions are wrappers over `rf_core::cron`, and `sanitize_option()` /
//! `update_option_wp()` sanitize exactly once, through the registered `OptionSanitizer`
//! when there is one. DB tests skip when MySQL is unavailable.

mod common;

use rf_core::{Ctx, Value, json};
use std::sync::{Arc, Mutex};

#[test]
fn cron_wrappers_match_rf_core_and_php() {
    let Some(app) = common::reference_copy("rf_test_schema_w2_cron") else {
        return;
    };
    let ctx = Ctx::cli(app);
    let ts = ctx.time() + 3600;
    assert!(rf_schema::cron::wp_schedule_event(&ctx, ts, "daily", "rf_w2_hook", json!(["a"])).unwrap());
    assert!(!rf_schema::cron::wp_schedule_event(&ctx, ts, "nope", "rf_w2_hook", json!([])).unwrap());
    assert!(rf_schema::cron::wp_schedule_single_event(&ctx, ts, "rf_w2_single", json!([])).unwrap());
    // Duplicate single event within 10 minutes.
    assert!(!rf_schema::cron::wp_schedule_single_event(&ctx, ts + 60, "rf_w2_single", json!([])).unwrap());
    // Visible through rf-core (one implementation, one cron array).
    let ev = rf_core::cron::wp_get_scheduled_event(&ctx, "rf_w2_hook", &json!(["a"]), None).unwrap().unwrap();
    assert_eq!(ev.timestamp, ts);
    assert_eq!(ev.interval, Some(86400));
    // PHP's wp_get_scheduled_event() has no `get_scheduled_event` filter (the old local
    // port applied one).
    rf_core::hooks::add_filter(&ctx, "get_scheduled_event", "t", 10, |_, _, _| json!(false));
    let e = rf_schema::cron::wp_get_scheduled_event(&ctx, "rf_w2_hook", &json!(["a"])).unwrap();
    assert_eq!(e, json!({"hook": "rf_w2_hook", "timestamp": ts, "schedule": "daily", "args": ["a"], "interval": 86400}));
    if let Some(php) = common::wp_php("$t = time() + 3600; wp_schedule_event($t, 'daily', 'rf_w2_php', ['a']); add_filter('get_scheduled_event', '__return_false'); $e = wp_get_scheduled_event('rf_w2_php', ['a']); echo json_encode([$e->schedule, $e->args, $e->interval, $e->timestamp === $t]); wp_clear_scheduled_hook('rf_w2_php', ['a']);") {
        assert_eq!(php.trim(), r#"["daily",["a"],86400,true]"#);
    }
    assert_eq!(rf_schema::cron::wp_clear_scheduled_hook(&ctx, "rf_w2_hook", &json!(["a"])).unwrap(), 1);
    assert_eq!(rf_schema::cron::wp_unschedule_hook(&ctx, "rf_w2_single").unwrap(), 1);
    assert_eq!(rf_schema::cron::wp_unschedule_hook(&ctx, "rf_w2_single").unwrap(), 0);
    assert!(rf_schema::cron::wp_get_scheduled_event(&ctx, "rf_w2_hook", &json!(["a"])).is_none());
    let crons = rf_schema::cron::get_cron_array(&ctx);
    assert!(!crons.contains_key("version"));
    assert!(rf_schema::cron::set_cron_array(&ctx, crons.clone()).is_ok());
    assert_eq!(rf_core::cron::_get_cron_array(&ctx).unwrap(), crons);
}

#[test]
fn sanitize_option_runs_once() {
    // Standalone (no OptionSanitizer): local port + one filter run.
    let Some(app) = common::reference_copy("rf_test_schema_w2_sanitize") else {
        return;
    };
    let ctx = Ctx::cli(app);
    let calls = Arc::new(Mutex::new(0));
    let c = calls.clone();
    rf_core::hooks::add_filter(&ctx, "sanitize_option_blogname", "t", 10, move |_, v, _| {
        *c.lock().unwrap() += 1;
        v
    });
    assert_eq!(rf_schema::sanitize::sanitize_option(&ctx, "blogname", json!("A & <B>")), json!("A &amp; &lt;B&gt;"));
    assert_eq!(*calls.lock().unwrap(), 1);
    *calls.lock().unwrap() = 0;
    assert!(rf_schema::util::update_option_wp(&ctx, "blogname", json!("A & <B>"), None).unwrap());
    assert_eq!(*calls.lock().unwrap(), 1, "sanitize_option_{{name}} must run once");
    assert_eq!(rf_core::options::get_option(&ctx, "blogname"), json!("A &amp; &lt;B&gt;"));
    // Unchanged value: no write.
    assert!(!rf_schema::util::update_option_wp(&ctx, "blogname", json!("A & <B>"), None).unwrap());
    assert!(!rf_schema::util::update_option_wp(&ctx, "rf_w2_missing", Value::Bool(false), None).unwrap());

    // With a registered OptionSanitizer, rf-schema delegates to it (once).
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s2 = seen.clone();
    let mut b = rf_core::testing::test_builder("rf_test_schema_w2_sanitize2");
    rf_schema::register(&mut b);
    b.ext.insert(rf_core::options::OptionSanitizer(Arc::new(move |_ctx, name, value| {
        s2.lock().unwrap().push(name.to_string());
        json!(format!("S({})", rf_core::php::to_php_string(&value)))
    })));
    let ctx = Ctx::cli(b.build());
    assert_eq!(rf_schema::sanitize::sanitize_option(&ctx, "blogname", json!("x")), json!("S(x)"));
    assert!(rf_schema::util::update_option_wp(&ctx, "blogdescription", json!("y"), None).unwrap());
    assert_eq!(rf_core::options::get_option(&ctx, "blogdescription"), json!("S(y)"));
    assert_eq!(*seen.lock().unwrap(), vec!["blogname".to_string(), "blogdescription".to_string()]);
}

/// `get_available_languages( $dir )` lists `*.mo` and `*.l10n.php` files like PHP (mo files
/// first, then languages only present as `.l10n.php`, prefixed files excluded).
#[test]
fn available_languages_include_l10n_php() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rf_schema_w2_langs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in [
        "de_DE.mo", "de_DE.l10n.php", "fr_FR.l10n.php", "es_ES.mo", "admin-de_DE.mo",
        "admin-network-de_DE.l10n.php", "continents-cities-de_DE.mo", "ms-de_DE.l10n.php",
        "he_IL.po", "ja.l10n.php", ".hidden.mo",
    ] {
        std::fs::write(dir.join(f), b"").unwrap();
    }
    let d = dir.to_string_lossy().to_string();
    let app = rf_core::testing::offline_app();
    let ctx = Ctx::cli(app);
    let got = rf_schema::sanitize::get_available_languages_in(&ctx, Some(&d));
    assert_eq!(got, vec!["de_DE", "es_ES", "fr_FR", "ja"]);
    if let Some(php) = common::wp_php(&format!("echo json_encode(array_values(get_available_languages('{d}')));")) {
        assert_eq!(php.trim(), serde_json::to_string(&got).unwrap());
    }
    // WP_LANG_DIR from the configuration.
    let mut b = rf_core::AppBuilder::new(
        rf_core::Config::parse_wp_config(&format!("define('WP_LANG_DIR', '{d}'); $table_prefix = 'wp_';"), rf_core::testing::web_root()),
        None,
    );
    rf_schema::register(&mut b);
    let ctx = Ctx::cli(b.build());
    assert_eq!(rf_schema::sanitize::get_available_languages(&ctx), vec!["de_DE", "es_ES", "fr_FR", "ja"]);
    // The `get_available_languages` filter gets `$dir` (null for WP_LANG_DIR).
    rf_core::hooks::add_filter(&ctx, "get_available_languages", "t", 10, |_, mut v, a| {
        v.as_array_mut().unwrap().push(json!(format!("dir={}", a[0])));
        v
    });
    assert_eq!(rf_schema::sanitize::get_available_languages(&ctx).last().unwrap(), "dir=null");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `CUSTOM_USER_TABLE` / `CUSTOM_USER_META_TABLE`: `$wpdb->tables()`, the schema and the
/// installer's user creation use the custom tables.
#[test]
fn custom_user_tables() {
    let db_name = "rf_test_schema_w2_custom_users";
    let Some(admin) = common::reference_db() else {
        return;
    };
    admin.query(&format!("DROP DATABASE IF EXISTS `{db_name}`"), ()).unwrap();
    admin
        .query(&format!("CREATE DATABASE `{db_name}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"), ())
        .unwrap();
    let mut cfg = rf_core::testing::test_config(db_name);
    cfg.constants.insert("CUSTOM_USER_TABLE".into(), "shared_users".into());
    cfg.constants.insert("CUSTOM_USER_META_TABLE".into(), "shared_usermeta".into());
    let db = rf_core::Db::connect(&cfg).unwrap();
    let mut b = rf_core::AppBuilder::new(cfg, Some(db));
    rf_schema::register(&mut b);
    let ctx = Ctx::cli(b.build());

    let tables = rf_schema::schema::wpdb_tables(ctx.db(), "global", false);
    assert_eq!(tables, vec!["shared_users", "shared_usermeta"]);
    let schema = rf_schema::wp_get_db_schema(ctx.db(), rf_schema::SchemaScope::Global, false);
    assert!(schema.contains("CREATE TABLE shared_users (") && schema.contains("CREATE TABLE shared_usermeta ("));
    assert!(!schema.contains("wp_users"));
    // Same SQL as PHP with `$wpdb->users` / `$wpdb->usermeta` pointing at the custom tables
    // (what wpdb::set_prefix() does for the constants).
    if let Some(php) = common::wp_php(
        "require_once ABSPATH . 'wp-admin/includes/schema.php'; global $wpdb; $wpdb->users = 'shared_users'; $wpdb->usermeta = 'shared_usermeta'; echo wp_get_db_schema('all');",
    ) {
        let rs = rf_schema::wp_get_db_schema(ctx.db(), rf_schema::SchemaScope::All, false);
        assert_eq!(rs, php);
    } else {
        eprintln!("wp-php unavailable; schema comparison skipped");
    }
    // The prefix-only variant is unchanged.
    assert!(rf_schema::wp_get_db_schema_for("wp_", "", rf_schema::SchemaScope::Global, false).contains("CREATE TABLE wp_users ("));

    let hash = |p: &str| common::wp_hash_password(p);
    let r = rf_schema::install(
        &ctx,
        rf_schema::InstallArgs {
            blog_title: "Custom".into(),
            user_name: "admin".into(),
            user_email: "admin@example.com".into(),
            is_public: true,
            user_password: "admin".into(),
            language: "en_US".into(),
            site_url: "http://127.0.0.1:8081/".into(),
            hash_password: &hash,
            mail: None,
            pingback_probe: None,
        },
    )
    .unwrap();
    assert_eq!(r.user_id, 1);
    let has = |t: &str| !ctx.db().get_col(&format!("SHOW TABLES LIKE '{t}'"), ()).unwrap().is_empty();
    assert!(has("shared_users") && has("shared_usermeta"));
    assert!(!has("wp_users") && !has("wp_usermeta"));
    assert_eq!(ctx.db().get_var("SELECT user_login FROM shared_users WHERE ID = 1", ()).unwrap().as_deref(), Some("admin"));
    assert_eq!(
        ctx.db()
            .get_var("SELECT meta_value FROM shared_usermeta WHERE user_id = 1 AND meta_key = 'wp_user_level'", ())
            .unwrap()
            .as_deref(),
        Some("10")
    );
    // A blog with only the custom user tables counts as not installed (they are skipped by
    // is_blog_installed()'s table scan).
    ctx.db().query("DELETE FROM wp_options WHERE option_name = 'siteurl'", ()).unwrap();
    for t in rf_schema::schema::wpdb_tables(ctx.db(), "blog", false) {
        ctx.db().query(&format!("DROP TABLE IF EXISTS {t}"), ()).unwrap();
    }
    assert!(!rf_schema::is_blog_installed(&Ctx::cli(ctx.app.clone())).unwrap());
}
