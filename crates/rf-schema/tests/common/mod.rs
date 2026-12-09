//! Shared helpers for rf-schema integration tests.
#![allow(dead_code)]

use rf_core::testing::{REFERENCE_DB, test_config};
use rf_core::{App, AppBuilder, Ctx, Db};
use std::sync::Arc;

/// Connect to the reference database (read-only use). `None` when MySQL is unavailable.
pub fn reference_db() -> Option<Db> {
    let db = Db::connect(&test_config(REFERENCE_DB)).ok()?;
    db.get_var("SELECT 1", ()).ok()?;
    Some(db)
}

/// Create (or reset) an EMPTY database `db_name` and return an app connected to it.
/// `None` (test should be skipped) when the dev MySQL server is unavailable.
pub fn empty_app(db_name: &str) -> Option<Arc<App>> {
    assert!(db_name.starts_with("rf_test_"));
    let admin = reference_db()?;
    admin
        .query(&format!("DROP DATABASE IF EXISTS `{db_name}`"), ())
        .ok()?;
    admin
        .query(&format!("CREATE DATABASE `{db_name}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"), ())
        .ok()?;
    let cfg = test_config(db_name);
    let db = Db::connect(&cfg).ok()?;
    let mut b = AppBuilder::new(cfg, Some(db));
    rf_schema::register(&mut b);
    Some(b.build())
}

/// A copy of the reference install (`rf_core::testing::test_builder`), or `None` when
/// MySQL is unavailable.
pub fn reference_copy(db_name: &str) -> Option<Arc<App>> {
    reference_db()?;
    let mut b = rf_core::testing::test_builder(db_name);
    rf_schema::register(&mut b);
    Some(b.build())
}

pub fn cli(app: &Arc<App>) -> Ctx {
    Ctx::cli(app.clone())
}

/// `SHOW CREATE TABLE` without the volatile `AUTO_INCREMENT=n` clause.
pub fn show_create(db: &Db, table: &str) -> String {
    let row = db
        .get_row(&format!("SHOW CREATE TABLE `{table}`"), ())
        .unwrap()
        .unwrap();
    let sql = row.0.values().nth(1).cloned().flatten().unwrap_or_default();
    regex::Regex::new(r" AUTO_INCREMENT=\d+")
        .unwrap()
        .replace(&sql, "")
        .into_owned()
}

/// Run PHP inside the reference WordPress (`wp-php`); `None` if unavailable.
pub fn wp_php(code: &str) -> Option<String> {
    let out = std::process::Command::new("/var/www/wprust/reference/wp-php")
        .arg(code)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// WordPress 6.8+ `wp_hash_password()`: `'$wp' . password_hash( base64( hmac-sha384( trim($pw), 'wp-sha384' ) ), PASSWORD_BCRYPT )`.
pub fn wp_hash_password(password: &str) -> String {
    use base64::Engine;
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha384>::new_from_slice(b"wp-sha384").unwrap();
    mac.update(password.trim().as_bytes());
    let pre = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    let h = bcrypt::hash_with_result(pre, 10)
        .unwrap()
        .format_for_version(bcrypt::Version::TwoY);
    format!("$wp{h}")
}

/// Loads the reference WordPress (`wp-eval`'s wp-load.php, as `wp-php` does) against the
/// database `db` after running `pre` (e.g. `define( 'WP_ADMIN', true );`) and returns what
/// it printed — the early `wp_die()` page when wp-settings.php dies. `None` if PHP is
/// unavailable.
pub fn php_load_db(db: &str, pre: &str) -> Option<String> {
    let code = format!(
        "$_SERVER['HTTP_HOST']='127.0.0.1:8082'; $_SERVER['REQUEST_URI']='/'; $_SERVER['SERVER_NAME']='127.0.0.1'; define('WP_USE_THEMES', false); {pre} require '/var/www/wprust/reference/wp-eval/wp-load.php'; echo 'LOADED';"
    );
    let out = std::process::Command::new("php")
        .arg("-d")
        .arg("display_errors=stderr")
        .arg("-r")
        .arg(code)
        .env("RF_WP_DB", db)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}
