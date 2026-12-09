//! Test helpers.
//!
//! The dev MySQL server runs on 127.0.0.1:3307 (user `wp`, password `wp`). The database
//! `wp_ref` holds a pristine install made by real PHP WordPress 7.1.5 (also served at
//! http://127.0.0.1:8081 for comparing output). [`test_app`] clones `wp_ref` into a
//! scratch database so tests can mutate freely.

use crate::app::{App, AppBuilder};
use crate::config::Config;
use crate::db::Db;
use std::path::PathBuf;
use std::sync::Arc;

pub const TEST_DB_HOST: &str = "127.0.0.1";
pub const TEST_DB_PORT: u16 = 3307;
pub const TEST_DB_USER: &str = "wp";
pub const TEST_DB_PASS: &str = "wp";
pub const REFERENCE_DB: &str = "wp_ref";
/// The reference PHP WordPress (same DB as `wp_ref`).
pub const REFERENCE_URL: &str = "http://127.0.0.1:8081";

/// Path to the RustFolio web root (`<workspace>/web`).
pub fn web_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web").canonicalize().unwrap_or_else(|_| PathBuf::from("web"))
}

/// A config pointing at database `db_name` on the dev server, with fixed dev salts.
pub fn test_config(db_name: &str) -> Config {
    let src = format!(
        "define('DB_NAME','{db_name}');define('DB_USER','{TEST_DB_USER}');define('DB_PASSWORD','{TEST_DB_PASS}');\
         define('DB_HOST','{TEST_DB_HOST}:{TEST_DB_PORT}');\n\
         define( 'AUTH_KEY', 'rp-dev-auth_key' );\ndefine( 'SECURE_AUTH_KEY', 'rp-dev-secure_auth_key' );\n\
         define( 'LOGGED_IN_KEY', 'rp-dev-logged_in_key' );\ndefine( 'NONCE_KEY', 'rp-dev-nonce_key' );\n\
         define( 'AUTH_SALT', 'rp-dev-auth_salt' );\ndefine( 'SECURE_AUTH_SALT', 'rp-dev-secure_auth_salt' );\n\
         define( 'LOGGED_IN_SALT', 'rp-dev-logged_in_salt' );\ndefine( 'NONCE_SALT', 'rp-dev-nonce_salt' );\n\
         define( 'RUSTFOLIO_BRANDING', false );\n\
         $table_prefix = 'wp_';"
    );
    Config::parse_wp_config(&src, web_root())
}

/// Create (or reset) database `db_name` as a copy of the pristine reference install and
/// return a builder connected to it. Call your crate's `register()` on it, then `build()`.
pub fn test_builder(db_name: &str) -> AppBuilder {
    assert!(db_name.starts_with("rf_test_"), "test databases must be named rf_test_*");
    let admin = test_config(REFERENCE_DB);
    let db = Db::connect(&admin).expect("connect to dev MySQL on 127.0.0.1:3307 (run /var/www/wprust/.devdb/start.sh)");
    db.query(&format!("DROP DATABASE IF EXISTS `{db_name}`"), ()).unwrap();
    db.query(&format!("CREATE DATABASE `{db_name}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"), ()).unwrap();
    let tables = db.get_col("SHOW TABLES", ()).unwrap();
    for t in tables {
        db.query(&format!("CREATE TABLE `{db_name}`.`{t}` LIKE `{REFERENCE_DB}`.`{t}`"), ()).unwrap();
        db.query(&format!("INSERT INTO `{db_name}`.`{t}` SELECT * FROM `{REFERENCE_DB}`.`{t}`"), ()).unwrap();
    }
    let cfg = test_config(db_name);
    let db = Db::connect(&cfg).unwrap();
    normalize_reference_copy(&db);
    AppBuilder::new(cfg, Some(db))
}

/// Undo a background core auto-update of the reference install in a test copy.
///
/// The PHP site on :8081 (DB `wp_ref`) is a stock WordPress whose background updater can
/// move it to a newer release, which bumps `db_version`, sets `db_upgraded` and adds
/// release-specific options. Both RustFolio and the PHP oracle (`wp-php`, WordPress 7.1.5)
/// would then see an "upgrade required" database and redirect every admin screen to
/// `upgrade.php`. Tests describe a pristine 7.1.5 install, so the copy is put back into that
/// state (`wp_ref` itself is never touched).
fn normalize_reference_copy(db: &Db) {
    let current = db
        .get_var("SELECT option_value FROM wp_options WHERE option_name = 'db_version'", ())
        .ok()
        .flatten()
        .and_then(|v| v.parse::<u64>().ok());
    if current.is_some_and(|v| v > crate::WP_DB_VERSION) {
        let _ = db.query(
            "UPDATE wp_options SET option_value = ? WHERE option_name = 'db_version'",
            (crate::WP_DB_VERSION.to_string(),),
        );
        let _ = db.query(
            "DELETE FROM wp_options WHERE option_name IN ('db_upgraded', 'wp_random_base', 'auto_core_update_notified')",
            (),
        );
    }
    // The reference site's WP-cron runs `wp_site_health_scheduled_check` weekly, which stores
    // the Site Health result. Tests describe an install where it has not run yet (the
    // Dashboard's Site Health widget shows "No information yet…").
    let _ = db.query(
        "DELETE FROM wp_options WHERE option_name IN ('_transient_health-check-site-status-result', '_transient_timeout_health-check-site-status-result')",
        (),
    );
}

/// [`test_builder`] + `build()` with no extra registration.
pub fn test_app(db_name: &str) -> Arc<App> {
    test_builder(db_name).build()
}

/// An App without a database, for pure unit tests.
pub fn offline_app() -> Arc<App> {
    offline_builder().build()
}

/// An [`AppBuilder`] without a database, for pure unit tests that register hooks.
pub fn offline_builder() -> AppBuilder {
    AppBuilder::new(test_config("none"), None)
}
