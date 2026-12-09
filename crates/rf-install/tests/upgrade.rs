//! wp-admin/upgrade.php compared with a throwaway PHP WordPress, each on its own copy of
//! the reference database. Skipped when PHP or MySQL is unavailable.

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
    /// `reference`: copy the reference install (else an empty database).
    fn new(reference: bool) -> Pair {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let php_db = format!("rf_test_install_upg_php_{pid}_{n}");
        let rust_db = format!("rf_test_install_upg_rust_{pid}_{n}");
        for db in [&php_db, &rust_db] {
            if reference {
                create_reference_copy(db);
            } else {
                create_empty_db(db);
            }
        }
        let php = PhpSite::start(Some(&wp_config_php(&php_db, "")));
        let app = db_app(&rust_db, "", rf_install::InstallSettings::default());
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
    fn set_db_version(&self, v: &str) {
        let a = admin_db().unwrap();
        for db in [&self.php_db, &self.rust_db] {
            a.query(
                &format!(
                    "UPDATE `{db}`.wp_options SET option_value = ? WHERE option_name = 'db_version'"
                ),
                (v,),
            )
            .unwrap();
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

#[test]
fn upgrade_screens_and_database_match_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new(true);
    let ua = [("User-Agent", UA)];

    // Up to date.
    for path in [
        "/wp-admin/upgrade.php",
        "/wp-admin/upgrade.php?step=1",
        "/wp-admin/upgrade.php?step=abc",
    ] {
        let (php, rust) = p.get(path, &ua);
        assert_same(&format!("current {path}"), &php, &rust, HDRS);
    }

    // An older database: step 0 (with and without a referer), step 1 (backto variants).
    p.set_db_version("60421");
    let referer = [
        ("User-Agent", UA),
        (
            "Referer",
            "http://127.0.0.1:8081/wp-admin/options-general.php?a=1&b=<x>",
        ),
    ];
    for (path, headers) in [
        ("/wp-admin/upgrade.php", &ua[..]),
        ("/wp-admin/upgrade.php?step=0", &referer[..]),
        (
            "/wp-admin/upgrade.php?step=0&_wp_http_referer=%2Fwp-admin%2Fedit.php",
            &ua[..],
        ),
    ] {
        let (php, rust) = p.get(path, headers);
        assert_same(&format!("old {path}"), &php, &rust, HDRS);
    }
    let (php, rust) = p.get("/wp-admin/upgrade.php?step=1&backto=%2Fwp-admin%2Foptions-general.php%3Fa%3D1%26b%3D%3Cx%3E", &ua);
    assert_same("step 1 relative backto", &php, &rust, HDRS);
    compare_databases(&p.php_db, &p.rust_db);

    p.set_db_version("60421");
    let (php, rust) = p.get(
        "/wp-admin/upgrade.php?step=1&backto=http%3A%2F%2Fevil.example%2Fx",
        &ua,
    );
    assert_same("step 1 foreign backto", &php, &rust, HDRS);

    p.set_db_version("60421");
    let (php, rust) = p.get("/wp-admin/upgrade.php?step=1", &ua);
    assert_same("step 1 no backto", &php, &rust, HDRS);

    // The AJAX-style database upgrade.
    p.set_db_version("60421");
    let (php, rust) = p.get("/wp-admin/upgrade.php?step=upgrade_db", &ua);
    assert_same("upgrade_db", &php, &rust, &["cache-control"]);
    compare_databases(&p.php_db, &p.rust_db);
}

#[test]
fn upgrade_without_install_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new(false);
    let ua = [("User-Agent", UA)];
    let (php, rust) = p.get("/wp-admin/upgrade.php", &ua);
    assert_same("not installed", &php, &rust, HDRS);
}

#[test]
fn upgrade_with_damaged_database_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new(false);
    let a = admin_db().unwrap();
    for db in [&p.php_db, &p.rust_db] {
        a.query(
            &format!("CREATE TABLE `{db}`.`wp_comments` LIKE `wp_ref`.`wp_comments`"),
            (),
        )
        .unwrap();
    }
    let ua = [("User-Agent", UA)];
    for path in [
        "/wp-admin/upgrade.php",
        "/wp-admin/upgrade.php?step=1",
        "/wp-admin/upgrade.php?step=upgrade_db",
    ] {
        let (php, rust) = p.get(path, &ua);
        assert!(
            php.body.contains("referrer=is_blog_installed"),
            "{path}: dead_db"
        );
        assert_same(&format!("damaged {path}"), &php, &rust, HDRS);
    }
}
