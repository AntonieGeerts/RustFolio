//! wp-admin/install.php compared with a throwaway PHP WordPress: both sides get a fresh,
//! empty database and the same requests (same Host header); after the install the database
//! contents are compared table by table. Skipped when PHP or MySQL is unavailable.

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
        let php_db = format!("rf_test_install_php_{pid}_{n}");
        let rust_db = format!("rf_test_install_rust_{pid}_{n}");
        create_empty_db(&php_db);
        create_empty_db(&rust_db);
        let php = PhpSite::start(Some(&wp_config_php(&php_db, extra)));
        let app = db_app(
            &rust_db,
            extra,
            rf_install::InstallSettings {
                permalink_probe: Some(false),
                ..Default::default()
            },
        );
        Pair {
            php,
            app,
            php_db,
            rust_db,
        }
    }
    fn req(
        &self,
        path: &str,
        form: Option<&[(&str, &str)]>,
        headers: &[(&str, &str)],
    ) -> (Resp, Resp) {
        let php = self.php.request(path, form, headers);
        let rust = rust_request(&self.app, false, &self.php.host(), path, form, headers);
        (php, rust)
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        drop_db(&self.php_db);
        drop_db(&self.rust_db);
    }
}

const HDRS: &[&str] = &["content-type", "cache-control", "expires", "location"];

/// The random password suggested by the form.
fn norm_form(mut r: Resp) -> Resp {
    r.body = normalize(&r.body, r#"data-pw="[^"]*""#, r#"data-pw="PW""#);
    r
}

fn same(label: &str, php: Resp, rust: Resp) {
    assert_same(label, &norm_form(php), &norm_form(rust), HDRS);
}

fn install_form<'a>(
    user: &'a str,
    pass1: &'a str,
    pass2: &'a str,
    email: &'a str,
) -> Vec<(&'a str, &'a str)> {
    vec![
        ("weblog_title", "Test <b>Site</b> & \"Co\""),
        ("user_name", user),
        ("admin_password", pass1),
        ("admin_password2", pass2),
        ("pw_weak", "on"),
        ("admin_email", email),
        ("blog_public", "0"),
        ("language", ""),
        ("Submit", "Install WordPress"),
    ]
}

#[test]
fn install_screens_and_database_match_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new("");
    let ua = [("User-Agent", UA)];
    let mobile = [("User-Agent", UA_MOBILE)];

    for path in [
        "/wp-admin/install.php",
        "/wp-admin/install.php?step=0",
        "/wp-admin/install.php?step=1",
        "/wp-admin/install.php?step=1&language=de_DE",
        "/wp-admin/install.php?step=1&language=xx_XX",
        "/wp-admin/install.php?step=9",
    ] {
        let (php, rust) = p.req(path, None, &ua);
        same(&format!("GET {path}"), php, rust);
    }
    let (php, rust) = p.req("/wp-admin/install.php?step=1", None, &mobile);
    same("mobile step 1", php, rust);

    // Step 2 validation errors re-display the form (nothing is installed).
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        (
            "empty user",
            install_form(
                "",
                "secret-pass-123",
                "secret-pass-123",
                "admin@example.org",
            ),
        ),
        (
            "invalid user",
            install_form(
                "a<b>c",
                "secret-pass-123",
                "secret-pass-123",
                "admin@example.org",
            ),
        ),
        (
            "password mismatch",
            install_form("admin", "secret-pass-123", "other", "admin@example.org"),
        ),
        (
            "empty email",
            install_form("admin", "secret-pass-123", "secret-pass-123", ""),
        ),
        (
            "invalid email",
            install_form(
                "admin",
                "secret-pass-123",
                "secret-pass-123",
                "not an email",
            ),
        ),
        ("html everywhere", install_form("x\"<y", "a", "b", "<a@b>")),
    ];
    for (label, form) in &cases {
        let (php, rust) = p.req("/wp-admin/install.php?step=2", Some(form), &ua);
        same(label, php, rust);
    }
    let mut form = install_form("", "p", "p", "admin@example.org");
    form.push(("language", "de_DE"));
    let (php, rust) = p.req("/wp-admin/install.php?step=2", Some(&form), &mobile);
    same("mobile error + language", php, rust);

    // The install itself.
    let form = install_form(
        "admin",
        "secret-pass-123",
        "secret-pass-123",
        "admin@example.org",
    );
    let (php, rust) = p.req("/wp-admin/install.php?step=2", Some(&form), &ua);
    same("success", php, rust);
    compare_databases(&p.php_db, &p.rust_db);

    // Installed: every step shows "Already Installed".
    for path in [
        "/wp-admin/install.php",
        "/wp-admin/install.php?step=1",
        "/wp-admin/install.php?step=2",
    ] {
        let (php, rust) = p.req(path, None, &ua);
        same(&format!("installed {path}"), php, rust);
    }
}

#[test]
fn install_with_generated_password_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new("");
    let ua = [("User-Agent", UA)];
    let mut form = install_form("Some.User", "", "", "user@example.org");
    form.retain(|(k, _)| *k != "blog_public");
    form.push(("blog_public", "1"));
    let (php, rust) = p.req("/wp-admin/install.php?step=2", Some(&form), &ua);
    // The generated password is shown once.
    let pw = r#"<code>[^<]*</code><br />"#;
    let php = Resp {
        body: normalize(&php.body, pw, "<code>PW</code><br />"),
        ..php
    };
    let rust = Resp {
        body: normalize(&rust.body, pw, "<code>PW</code><br />"),
        ..rust
    };
    same("generated password", php, rust);
    compare_databases(&p.php_db, &p.rust_db);
}

#[test]
fn install_requirement_pages_match_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let ua = [("User-Agent", UA)];
    // DO_NOT_UPGRADE_GLOBAL_TABLES blocks the installer.
    let p = Pair::new("define( 'DO_NOT_UPGRADE_GLOBAL_TABLES', true );");
    let (php, rust) = p.req("/wp-admin/install.php", None, &ua);
    same("DO_NOT_UPGRADE_GLOBAL_TABLES", php, rust);
}

#[test]
fn install_edge_cases_match_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    // A plugin hooked on blog_privacy_selector turns the checkbox into radio buttons.
    const MU: &str = "<?php add_action( 'blog_privacy_selector', function () { echo '<p class=\"rf-privacy\">extra</p>'; } );";
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id();
    let php_db = format!("rf_test_install_php_{pid}_{n}");
    let rust_db = format!("rf_test_install_rust_{pid}_{n}");
    create_empty_db(&php_db);
    create_empty_db(&rust_db);
    let php = PhpSite::start_with(Some(&wp_config_php(&php_db, "")), Some(MU));
    let app = db_app_with(
        &rust_db,
        "",
        rf_install::InstallSettings {
            permalink_probe: Some(false),
            ..Default::default()
        },
        |b| {
            b.hooks
                .add_action("blog_privacy_selector", "test::privacy", 10, |ctx, _| {
                    ctx.echo("<p class=\"rf-privacy\">extra</p>");
                });
        },
    );
    let p = Pair {
        php,
        app,
        php_db,
        rust_db,
    };
    let ua = [("User-Agent", UA)];

    let (php, rust) = p.req("/wp-admin/install.php", None, &ua);
    assert!(php.body.contains("rf-privacy"));
    same("privacy selector", php, rust);
    // GET step 2: the validation error, no install.
    let (php, rust) = p.req("/wp-admin/install.php?step=2", None, &ua);
    same("GET step 2", php, rust);
    let mut form = install_form("", "p", "p", "admin@example.org");
    form.retain(|(k, _)| *k != "blog_public");
    form.push(("blog_public", "1"));
    let (php, rust) = p.req("/wp-admin/install.php?step=2", Some(&form), &ua);
    same("radio checked 1", php, rust);
    // blog_public is stored as the posted integer.
    let mut form = install_form(
        "admin",
        "secret-pass-123",
        "secret-pass-123",
        "admin@example.org",
    );
    form.retain(|(k, _)| *k != "blog_public");
    form.push(("blog_public", "2"));
    let (php, rust) = p.req("/wp-admin/install.php?step=2", Some(&form), &ua);
    same("blog_public 2", php, rust);
    compare_databases(&p.php_db, &p.rust_db);
    let a = admin_db().unwrap();
    let v = a
        .get_var(
            &format!(
                "SELECT option_value FROM `{}`.wp_options WHERE option_name = 'blog_public'",
                p.rust_db
            ),
            (),
        )
        .unwrap();
    assert_eq!(v.as_deref(), Some("2"));
}

#[test]
fn install_with_damaged_database_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    // Some WordPress tables but no options table: is_blog_installed() → dead_db().
    let p = Pair::new("");
    let a = admin_db().unwrap();
    for db in [&p.php_db, &p.rust_db] {
        a.query(
            &format!("CREATE TABLE `{db}`.`wp_posts` LIKE `wp_ref`.`wp_posts`"),
            (),
        )
        .unwrap();
    }
    let ua = [("User-Agent", UA)];
    for path in ["/wp-admin/install.php", "/wp-admin/install.php?step=2"] {
        let (php, rust) = p.req(path, None, &ua);
        assert!(
            php.body
                .contains("maint/repair.php?referrer=is_blog_installed"),
            "{path}: PHP's dead_db page"
        );
        same(&format!("damaged {path}"), php, rust);
    }
}
