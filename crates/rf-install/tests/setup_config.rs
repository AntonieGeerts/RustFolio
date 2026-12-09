//! setup-config.php and the no-config mode, compared with a throwaway PHP WordPress copy
//! that has no wp-config.php. Both sides get the same requests (same Host header, so
//! every URL is identical). Skipped when PHP or MySQL is unavailable.

mod common;

use common::*;

struct Pair {
    php: PhpSite,
    web: TempWebRoot,
    app: std::sync::Arc<rf_core::App>,
    signal: rf_install::ReloadSignal,
}

impl Pair {
    fn new() -> Pair {
        let php = PhpSite::start(None);
        let web = TempWebRoot::new();
        let (app, signal) = no_config_app(
            web.path(),
            rf_install::InstallSettings {
                permalink_probe: Some(false),
                ..Default::default()
            },
        );
        Pair {
            php,
            web,
            app,
            signal,
        }
    }
    fn get(&self, path: &str, headers: &[(&str, &str)]) -> (Resp, Resp) {
        let php = self.php.request(path, None, headers);
        let rust = rust_request(&self.app, true, &self.php.host(), path, None, headers);
        (php, rust)
    }
    fn post(&self, path: &str, form: &[(&str, &str)], headers: &[(&str, &str)]) -> (Resp, Resp) {
        let php = self.php.request(path, Some(form), headers);
        let rust = rust_request(&self.app, true, &self.php.host(), path, Some(form), headers);
        (php, rust)
    }
}

const HDRS: &[&str] = &["content-type", "cache-control", "expires", "location"];

fn ua() -> Vec<(&'static str, &'static str)> {
    vec![("User-Agent", UA)]
}

fn db_form<'a>(
    dbname: &'a str,
    pwd: &'a str,
    host: &'a str,
    prefix: &'a str,
) -> Vec<(&'a str, &'a str)> {
    vec![
        ("dbname", dbname),
        ("uname", "wp"),
        ("pwd", pwd),
        ("dbhost", host),
        ("prefix", prefix),
        ("language", ""),
        ("submit", "Submit"),
    ]
}

/// Salts are random: replace the 64-character values of the eight key constants.
fn normalize_salts(s: &str) -> String {
    normalize(
        s,
        r"((?:AUTH|SECURE_AUTH|LOGGED_IN|NONCE)_(?:KEY|SALT)&#039;,\s*&#039;|(?:AUTH|SECURE_AUTH|LOGGED_IN|NONCE)_(?:KEY|SALT)',\s*')[^'\r\n]*?((?:&#039;|') \);)",
        "${1}SALT${2}",
    )
}

#[test]
fn setup_config_screens_match_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new();
    let ua = ua();

    // Steps -1 (falls through: no translations API), 0, 1, noapi, a language that is not installed.
    for path in [
        "/wp-admin/setup-config.php",
        "/wp-admin/setup-config.php?step=0",
        "/wp-admin/setup-config.php?step=0&noapi",
        "/wp-admin/setup-config.php?step=0&language=de_DE",
        "/wp-admin/setup-config.php?step=1",
        "/wp-admin/setup-config.php?step=1&noapi&language=fr_FR",
        "/wp-admin/setup-config.php?step=7",
    ] {
        let (php, rust) = p.get(path, &ua);
        assert_same(path, &php, &rust, HDRS);
    }
    // Mobile browsers get no autofocus.
    let (php, rust) = p.get(
        "/wp-admin/setup-config.php?step=1",
        &[("User-Agent", UA_MOBILE)],
    );
    assert_same("step 1 mobile", &php, &rust, HDRS);

    // Step 2 error pages.
    let missing_db = "rf_test_install_missing_db";
    drop_db(missing_db);
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("empty prefix", db_form("x", "wp", "127.0.0.1:3307", "")),
        ("blank prefix", db_form("x", "wp", "127.0.0.1:3307", "  ")),
        (
            "invalid prefix",
            db_form("x", "wp", "127.0.0.1:3307", "wp-1"),
        ),
        (
            "wrong password",
            db_form("x", "nope", "127.0.0.1:3307", "wp_"),
        ),
        (
            "wrong host",
            db_form("x", "wp", "rf-nonexistent.invalid", "wp_"),
        ),
        (
            "html in host",
            db_form("x", "wp", "rf-nonexistent.invalid:3306<b>'\"", "wp_"),
        ),
        (
            "missing database",
            db_form(missing_db, "wp", "127.0.0.1:3307", "wp_"),
        ),
        (
            "html in database name",
            db_form("a<b>&'c", "wp", "127.0.0.1:3307", "wp_"),
        ),
        (
            "numeric prefix",
            db_form("wp_ref", "wp", "127.0.0.1:3307", "123"),
        ),
        (
            "float prefix",
            db_form("wp_ref", "wp", "127.0.0.1:3307", "1e5"),
        ),
    ];
    for (label, form) in &cases {
        let php = p
            .php
            .request("/wp-admin/setup-config.php?step=2", Some(form), &ua);
        let rust = rust_request(
            &p.app,
            true,
            &p.php.host(),
            "/wp-admin/setup-config.php?step=2",
            Some(form),
            &ua,
        );
        assert_same(label, &php, &rust, &["content-type", "cache-control"]);
    }
    // With a language and noapi: the Try Again link carries them.
    let mut form = db_form("x", "wp", "127.0.0.1:3307", "");
    form.retain(|(k, _)| *k != "language");
    form.push(("language", "de_DE"));
    form.push(("noapi", "1"));
    let (php, rust) = p.post("/wp-admin/setup-config.php?step=2", &form, &ua);
    assert_same("language + noapi", &php, &rust, &["content-type"]);

    // The no-config wp-load.php behaviour.
    for path in [
        "/",
        "/wp-login.php",
        "/wp-admin/",
        "/wp-admin/install.php",
        "/?p=1",
    ] {
        let (php, rust) = p.get(path, &ua);
        assert_eq!(php.status, rust.status, "{path}: status");
        assert_eq!(
            php.header("location"),
            rust.header("location"),
            "{path}: location"
        );
    }
    let (php, rust) = p.get("/index.php?setup-config", &ua);
    assert_same("no config die page", &php, &rust, &["content-type"]);
    assert!(!p.signal.is_requested());
}

#[test]
fn setup_config_writes_wp_config_like_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = Pair::new();
    let ua = ua();
    let db = "rf_test_install_sc_write";
    create_empty_db(db);
    let _guard = DropDbs(vec![db.to_string()]);

    // Not writable: the copy-and-paste textarea (with the generated config).
    let ro = |path: &std::path::Path, mode: &str| {
        assert!(
            std::process::Command::new("chmod")
                .arg(mode)
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    };
    ro(p.php.path(), "a-w");
    ro(&p.web.path(), "a-w");
    let form = db_form(db, "wp", "127.0.0.1:3307", "rf_");
    let (php, rust) = p.post("/wp-admin/setup-config.php?step=2", &form, &ua);
    ro(p.php.path(), "u+w");
    ro(&p.web.path(), "u+w");
    assert_same(
        "textarea",
        &php,
        &normalize_salts_resp(&rust, &php),
        &["content-type"],
    );
    assert!(!p.web.path().join("wp-config.php").exists());
    assert!(!p.signal.is_requested());

    // Writable: wp-config.php is written, the reload signal raised.
    let mut form = db_form(db, "wp", "127.0.0.1:3307", "rf_");
    form.retain(|(k, _)| *k != "language");
    form.push(("language", "it_IT"));
    let (php, rust) = p.post("/wp-admin/setup-config.php?step=2", &form, &ua);
    assert_same("written", &php, &rust, &["content-type"]);
    assert!(p.signal.take(), "reload requested");
    let php_cfg = std::fs::read_to_string(p.php.path().join("wp-config.php")).unwrap();
    let rust_path = p.web.path().join("wp-config.php");
    let rust_cfg = std::fs::read_to_string(&rust_path).unwrap();
    assert_eq!(normalize_salts(&php_cfg), normalize_salts(&rust_cfg));
    assert_ne!(php_cfg, rust_cfg, "salts are random");
    use std::os::unix::fs::PermissionsExt;
    let php_mode = std::fs::metadata(p.php.path().join("wp-config.php"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let rust_mode = std::fs::metadata(&rust_path).unwrap().permissions().mode() & 0o777;
    // WordPress makes the file 0666; RustFolio writes it 0640 (roadmap quick win 14).
    assert_eq!(php_mode, 0o666, "PHP: chmod 0666");
    assert_eq!(rust_mode, rf_install::setup_config::WP_CONFIG_MODE, "RustFolio: chmod 0640");
    // RustFolio can boot from it.
    let cfg = rf_core::Config::parse_wp_config(&rust_cfg, p.web.path());
    assert_eq!(cfg.db_name, db);
    assert_eq!(cfg.table_prefix, "rf_");
    assert_eq!(cfg.db_port, 3307);
    assert_eq!(
        rf_install::config::locate_wp_config(&p.web.path()),
        Some(rust_path.clone())
    );

    // From now on: "The file wp-config.php already exists" (409), for every step.
    for path in [
        "/wp-admin/setup-config.php",
        "/wp-admin/setup-config.php?step=2",
    ] {
        let (php, rust) = p.get(path, &ua);
        assert_same(path, &php, &rust, &["content-type", "cache-control"]);
    }
    assert!(
        p.signal.take(),
        "an existing config raises the reload signal"
    );
    // Other scripts redirect to themselves (served by the reloaded app).
    let rust = rust_request(&p.app, true, &p.php.host(), "/wp-login.php?a=1", None, &ua);
    assert_eq!(rust.status, 302);
    assert_eq!(rust.header("location"), Some("/wp-login.php?a=1"));
}

/// Rust's random salts differ from PHP's: copy PHP's salts into the Rust page so the rest
/// can be compared byte for byte.
fn normalize_salts_resp(rust: &Resp, php: &Resp) -> Resp {
    let mut r = rust.clone();
    r.body = normalize_salts(&rust.body);
    let mut p = php.clone();
    p.body = normalize_salts(&php.body);
    assert_same_body("textarea (salts normalized)", &p.body, &r.body);
    // Return the PHP body so the caller's comparison checks status/headers only.
    r.body = php.body.clone();
    r
}

#[test]
fn language_chooser_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let translations = rf_core::json!({ "translations": [
        { "language": "de_DE", "version": "7.1.5", "updated": "2026-01-01 00:00:00", "english_name": "German",
          "native_name": "Deutsch", "package": "https://example.org/de_DE.zip", "iso": { "1": "de" },
          "strings": { "continue": "Weiter" } },
        { "language": "fr_FR", "version": "7.1.5", "updated": "2026-01-01 00:00:00", "english_name": "French (France)",
          "native_name": "Fran\u{e7}ais", "package": "https://example.org/fr_FR.zip", "iso": { "1": "fr" },
          "strings": { "continue": "" } },
        { "language": "he_IL", "version": "7.1.5", "updated": "2026-01-01 00:00:00", "english_name": "Hebrew",
          "native_name": "\u{5e2}\u{5b4}\u{5d1}\u{5b0}\u{5e8}\u{5b4}\u{5d9}\u{5ea}", "package": "https://example.org/he_IL.zip",
          "iso": { "1": "he", "2": "heb" }, "strings": { "continue": "\"<&>\"" } }
    ]});
    let php = PhpSite::start(None);
    std::fs::write(
        php.path().join("wp-content/rf-fake-translations.json"),
        translations.to_string(),
    )
    .unwrap();
    let web = TempWebRoot::new();
    let mut b = rf_install::no_config::no_config_builder(web.path());
    let t = translations.clone();
    b.hooks
        .add_filter("translations_api", "test::fake", 10, move |_, _, _| {
            t.clone()
        });
    register_all(&mut b, Default::default());
    let app = b.build();
    let ua = ua();
    for path in [
        "/wp-admin/setup-config.php",
        "/wp-admin/setup-config.php?language=",
        "/wp-admin/setup-config.php?step=-1&language=xx",
    ] {
        let p = php.request(path, None, &ua);
        let r = rust_request(&app, true, &php.host(), path, None, &ua);
        assert_same(path, &p, &r, HDRS);
    }
    assert!(
        php.request("/wp-admin/setup-config.php", None, &ua)
            .body
            .contains("language-chooser wp-core-ui")
    );
}
