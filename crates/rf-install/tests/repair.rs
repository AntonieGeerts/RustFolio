//! wp-admin/maint/repair.php compared with a throwaway PHP WordPress, each on its own copy
//! of the reference database. Skipped when PHP or MySQL is unavailable.

mod common;

use common::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct Pair {
    php: PhpSite,
    app: std::sync::Arc<rf_core::App>,
    php_db: String,
    rust_db: String,
}

impl Pair {
    fn new(extra: &str) -> Pair {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let php_db = format!("rf_test_install_rep_php_{pid}_{n}");
        let rust_db = format!("rf_test_install_rep_rust_{pid}_{n}");
        create_reference_copy(&php_db);
        create_reference_copy(&rust_db);
        let php = PhpSite::start(Some(&wp_config_php(&php_db, extra)));
        let app = db_app(&rust_db, extra, rf_install::InstallSettings::default());
        Pair {
            php,
            app,
            php_db,
            rust_db,
        }
    }
    fn get(&self, path: &str, headers: &[(&str, &str)]) -> (Resp, Resp) {
        let php = self.php.request(path, None, headers);
        let rust = rust_request(&self.app, false, &self.php.host(), path, None, headers);
        (php, rust)
    }
    fn sql(&self, sql: &str) {
        let a = admin_db().unwrap();
        for db in [&self.php_db, &self.rust_db] {
            a.query(&sql.replace("{db}", db), ()).unwrap();
        }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        drop_db(&self.php_db);
        drop_db(&self.rust_db);
    }
}

const HDRS: &[&str] = &["content-type", "cache-control", "expires", "location"];
const PAGE: &str = "/wp-admin/maint/repair.php";

#[test]
fn repair_not_allowed_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new("");
    let ua = [("User-Agent", UA)];
    for path in [
        PAGE.to_string(),
        format!("{PAGE}?repair=1"),
        format!("{PAGE}?referrer=is_blog_installed"),
    ] {
        let (php, rust) = p.get(&path, &ua);
        assert_same(&format!("not allowed {path}"), &php, &rust, HDRS);
    }
}

#[test]
fn repair_and_optimize_match_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new("define( 'WP_ALLOW_REPAIR', true );");
    let ua = [("User-Agent", UA)];
    for path in [
        PAGE.to_string(),
        format!("{PAGE}?referrer=is_blog_installed"),
        format!("{PAGE}?repair=1"),
        format!("{PAGE}?repair=2"),
        format!("{PAGE}?repair=0"),
    ] {
        let (php, rust) = p.get(&path, &ua);
        assert_same(&format!("allowed {path}"), &php, &rust, HDRS);
    }

    // A missing table: the check and the repair fail, and the problems list is shown.
    p.sql("DROP TABLE `{db}`.wp_links");
    for path in [format!("{PAGE}?repair=1"), format!("{PAGE}?repair=2")] {
        let (mut php, mut rust) = p.get(&path, &ua);
        // MySQL names the (per-side) database in the error.
        php.body = php.body.replace(&p.php_db, "DB");
        rust.body = rust.body.replace(&p.rust_db, "DB");
        assert!(
            php.body.contains("wp_links: Table"),
            "the problem is listed"
        );
        assert_same(&format!("missing table {path}"), &php, &rust, HDRS);
    }
}

#[test]
fn repair_without_options_table_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    // The situation repair.php exists for: is_blog_installed() cannot read `siteurl`.
    let p = Pair::new("define( 'WP_ALLOW_REPAIR', true );");
    p.sql("DROP TABLE `{db}`.wp_options");
    let ua = [("User-Agent", UA)];
    for path in [
        format!("{PAGE}?referrer=is_blog_installed"),
        format!("{PAGE}?repair=1"),
    ] {
        let (mut php, mut rust) = p.get(&path, &ua);
        php.body = php.body.replace(&p.php_db, "DB");
        rust.body = rust.body.replace(&p.rust_db, "DB");
        assert_same(&format!("no options {path}"), &php, &rust, HDRS);
    }
}
