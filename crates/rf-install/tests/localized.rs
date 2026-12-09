//! The installer screens with installed (fake) language packs, compared with throwaway PHP
//! WordPress copies: setup-config.php, install.php (including the default content
//! `wp_install()` writes in the chosen language and a right-to-left language) and
//! upgrade.php on a localized site. Skipped when PHP or MySQL is unavailable.

mod common;

use common::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

const HDRS: &[&str] = &["content-type", "cache-control", "expires", "location"];

fn ua() -> Vec<(&'static str, &'static str)> {
    vec![("User-Agent", UA)]
}

fn fake_translations() -> rf_core::Value {
    rf_core::json!({ "translations": [
        { "language": "de_DE", "version": "7.1.5", "updated": "2026-01-01 00:00:00", "english_name": "German",
          "native_name": "Deutsch", "package": "https://example.org/de_DE.zip", "iso": { "1": "de" },
          "strings": { "continue": "Weiter" } },
        { "language": "es_ES", "version": "7.1.5", "updated": "2026-01-01 00:00:00", "english_name": "Spanish",
          "native_name": "Espa\u{f1}ol", "package": "https://example.org/es_ES.zip", "iso": { "1": "es" },
          "strings": { "continue": "Continuar" } },
        { "language": "he_IL", "version": "7.1.5", "updated": "2026-01-01 00:00:00", "english_name": "Hebrew",
          "native_name": "\u{5e2}\u{5b4}\u{5d1}\u{5b0}\u{5e8}\u{5b4}\u{5d9}\u{5ea}", "package": "https://example.org/he_IL.zip",
          "iso": { "1": "he" }, "strings": { "continue": "\u{5d4}\u{5de}\u{5e9}\u{5da}" } }
    ]})
}

fn db_form<'a>(
    dbname: &'a str,
    pwd: &'a str,
    prefix: &'a str,
    language: &'a str,
) -> Vec<(&'a str, &'a str)> {
    vec![
        ("dbname", dbname),
        ("uname", "wp"),
        ("pwd", pwd),
        ("dbhost", "127.0.0.1:3307"),
        ("prefix", prefix),
        ("language", language),
        ("submit", "Submit"),
    ]
}

fn normalize_salts(s: &str) -> String {
    normalize(
        s,
        r"((?:AUTH|SECURE_AUTH|LOGGED_IN|NONCE)_(?:KEY|SALT)&#039;,\s*&#039;|(?:AUTH|SECURE_AUTH|LOGGED_IN|NONCE)_(?:KEY|SALT)',\s*')[^'\r\n]*?((?:&#039;|') \);)",
        "${1}SALT${2}",
    )
}

#[test]
fn setup_config_localized_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let php = PhpSite::start(None);
    write_language_packs(&php.path().join("wp-content/languages"));
    let web = TempWebRoot::with_languages();
    let (app, signal) = no_config_app(
        web.path(),
        rf_install::InstallSettings {
            permalink_probe: Some(false),
            ..Default::default()
        },
    );
    let ua = ua();
    let get = |path: &str| {
        (
            php.request(path, None, &ua),
            rust_request(&app, true, &php.host(), path, None, &ua),
        )
    };
    let post = |path: &str, form: &[(&str, &str)]| {
        (
            php.request(path, Some(form), &ua),
            rust_request(&app, true, &php.host(), path, Some(form), &ua),
        )
    };

    for path in [
        "/wp-admin/setup-config.php?step=0&language=de_DE",
        "/wp-admin/setup-config.php?step=0&language=he_IL",
        "/wp-admin/setup-config.php?step=0&noapi&language=de-DE",
        "/wp-admin/setup-config.php?step=1&language=de_DE",
        "/wp-admin/setup-config.php?step=1&language=he_IL",
        // Not installed: step 0 stays English, step 1 loads nothing.
        "/wp-admin/setup-config.php?step=0&language=es_ES",
        "/wp-admin/setup-config.php?step=1&language=es_ES",
    ] {
        let (p, r) = get(path);
        assert_same(path, &p, &r, HDRS);
    }
    for (label, form) in [
        ("de empty prefix", db_form("x", "wp", "", "de_DE")),
        ("de wrong password", db_form("x", "nope", "wp_", "de_DE")),
        ("he wrong password", db_form("x", "nope", "wp_", "he_IL")),
    ] {
        let (p, r) = post("/wp-admin/setup-config.php?step=2", &form);
        assert_same(label, &p, &r, &["content-type", "cache-control"]);
    }

    let db = format!("rf_test_install_loc_sc_{}", std::process::id());
    create_empty_db(&db);
    let _guard = DropDbs(vec![db.clone()]);
    let (p, r) = post(
        "/wp-admin/setup-config.php?step=2",
        &db_form(&db, "wp", "wp_", "de_DE"),
    );
    assert_same("de written", &p, &r, &["content-type"]);
    assert!(p.body.contains("install.php?language=de_DE"));
    assert!(signal.take());
    let php_cfg = std::fs::read_to_string(php.path().join("wp-config.php")).unwrap();
    let rust_cfg = std::fs::read_to_string(web.path().join("wp-config.php")).unwrap();
    assert_eq!(normalize_salts(&php_cfg), normalize_salts(&rust_cfg));
}

#[test]
fn language_choosers_with_installed_languages_match_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let translations = fake_translations();
    let ua = ua();

    // setup-config.php (no configuration).
    let php = PhpSite::start(None);
    write_language_packs(&php.path().join("wp-content/languages"));
    std::fs::write(
        php.path().join("wp-content/rf-fake-translations.json"),
        translations.to_string(),
    )
    .unwrap();
    let web = TempWebRoot::with_languages();
    let mut b = rf_install::no_config::no_config_builder(web.path());
    let t = translations.clone();
    b.hooks
        .add_filter("translations_api", "test::fake", 10, move |_, _, _| {
            t.clone()
        });
    register_all(&mut b, Default::default());
    let app = b.build();
    for path in [
        "/wp-admin/setup-config.php",
        "/wp-admin/setup-config.php?step=-1",
    ] {
        let p = php.request(path, None, &ua);
        let r = rust_request(&app, true, &php.host(), path, None, &ua);
        assert!(
            p.body.contains("data-installed=\"1\">Deutsch"),
            "PHP marks de_DE installed"
        );
        assert_same(path, &p, &r, HDRS);
    }
    // Choosing a language posts to step 0.
    let form = [("language", "de_DE")];
    let p = php.request("/wp-admin/setup-config.php?step=0", Some(&form), &ua);
    let r = rust_request(
        &app,
        true,
        &php.host(),
        "/wp-admin/setup-config.php?step=0",
        Some(&form),
        &ua,
    );
    assert_same("setup-config chosen", &p, &r, HDRS);
    drop(php);

    // install.php (configured, empty database).
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let (php_db, rust_db) = (
        format!("rf_test_install_loc_ch_php_{}_{n}", std::process::id()),
        format!("rf_test_install_loc_ch_rust_{}_{n}", std::process::id()),
    );
    create_empty_db(&php_db);
    create_empty_db(&rust_db);
    let _guard = DropDbs(vec![php_db.clone(), rust_db.clone()]);
    let langs = tempfile::Builder::new()
        .prefix("rf-install-langs-")
        .tempdir()
        .unwrap();
    write_language_packs(langs.path());
    let extra = format!("define( 'WP_LANG_DIR', '{}' );", langs.path().display());
    let php = PhpSite::start(Some(&wp_config_php(&php_db, &extra)));
    std::fs::write(
        php.path().join("wp-content/rf-fake-translations.json"),
        translations.to_string(),
    )
    .unwrap();
    let t = translations.clone();
    let app = db_app_with(
        &rust_db,
        &extra,
        rf_install::InstallSettings {
            permalink_probe: Some(false),
            ..Default::default()
        },
        |b| {
            b.hooks
                .add_filter("translations_api", "test::fake", 10, move |_, _, _| {
                    t.clone()
                });
        },
    );
    for path in ["/wp-admin/install.php", "/wp-admin/install.php?step=0"] {
        let p = php.request(path, None, &ua);
        let r = rust_request(&app, false, &php.host(), path, None, &ua);
        assert!(p.body.contains("language-chooser"), "PHP shows the chooser");
        assert_same(path, &p, &r, HDRS);
    }
    let form = [("language", "he_IL")];
    let p = php.request("/wp-admin/install.php?step=1", Some(&form), &ua);
    let r = rust_request(
        &app,
        false,
        &php.host(),
        "/wp-admin/install.php?step=1",
        Some(&form),
        &ua,
    );
    let norm = |s: &str| normalize(s, r#"data-pw="[^"]*""#, r#"data-pw="PW""#);
    assert_same_body("install chosen he_IL", &norm(&p.body), &norm(&r.body));
}

struct InstallPair {
    php: PhpSite,
    app: std::sync::Arc<rf_core::App>,
    php_db: String,
    rust_db: String,
    _langs: tempfile::TempDir,
}

impl InstallPair {
    fn new(reference: bool) -> InstallPair {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let php_db = format!("rf_test_install_loc_php_{pid}_{n}");
        let rust_db = format!("rf_test_install_loc_rust_{pid}_{n}");
        for db in [&php_db, &rust_db] {
            if reference {
                create_reference_copy(db);
            } else {
                create_empty_db(db);
            }
        }
        let langs = tempfile::Builder::new()
            .prefix("rf-install-langs-")
            .tempdir()
            .unwrap();
        write_language_packs(langs.path());
        let extra = format!("define( 'WP_LANG_DIR', '{}' );", langs.path().display());
        let php = PhpSite::start(Some(&wp_config_php(&php_db, &extra)));
        let app = db_app(
            &rust_db,
            &extra,
            rf_install::InstallSettings {
                permalink_probe: Some(false),
                ..Default::default()
            },
        );
        InstallPair {
            php,
            app,
            php_db,
            rust_db,
            _langs: langs,
        }
    }
    fn req(&self, path: &str, form: Option<&[(&str, &str)]>) -> (Resp, Resp) {
        let ua = ua();
        (
            self.php.request(path, form, &ua),
            rust_request(&self.app, false, &self.php.host(), path, form, &ua),
        )
    }
    fn sql(&self, sql: &str) {
        let a = admin_db().unwrap();
        for db in [&self.php_db, &self.rust_db] {
            a.query(&sql.replace("{db}", db), ()).unwrap();
        }
    }
}

impl Drop for InstallPair {
    fn drop(&mut self) {
        drop_db(&self.php_db);
        drop_db(&self.rust_db);
    }
}

fn same(label: &str, php: Resp, rust: Resp) {
    let norm = |mut r: Resp| {
        r.body = normalize(&r.body, r#"data-pw="[^"]*""#, r#"data-pw="PW""#);
        r
    };
    assert_same(label, &norm(php), &norm(rust), HDRS);
}

fn install_form<'a>(user: &'a str, language: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("weblog_title", "Meine Website"),
        ("user_name", user),
        ("admin_password", "secret-pass-123"),
        ("admin_password2", "secret-pass-123"),
        ("admin_email", "admin@example.org"),
        ("language", language),
        ("Submit", "Install WordPress"),
    ]
}

#[test]
fn install_in_german_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = InstallPair::new(false);
    for path in [
        "/wp-admin/install.php?language=de_DE",
        "/wp-admin/install.php?step=1&language=de_DE",
        "/wp-admin/install.php?step=1&language=es_ES",
    ] {
        let (php, rust) = p.req(path, None);
        same(path, php, rust);
    }
    let (php, rust) = p.req(
        "/wp-admin/install.php?step=2",
        Some(&install_form("", "de_DE")),
    );
    same("de validation error", php, rust);

    let (php, rust) = p.req(
        "/wp-admin/install.php?step=2",
        Some(&install_form("admin", "de_DE")),
    );
    assert!(
        php.body.contains("Geschafft!"),
        "PHP used the language pack"
    );
    same("de success", php, rust);
    compare_databases(&p.php_db, &p.rust_db);
    let a = admin_db().unwrap();
    let title = a
        .get_var(
            &format!(
                "SELECT post_title FROM `{}`.wp_posts WHERE ID = 1",
                p.rust_db
            ),
            (),
        )
        .unwrap();
    assert_eq!(
        title.as_deref(),
        Some("Hallo Welt!"),
        "translated default content"
    );
}

#[test]
fn install_rtl_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = InstallPair::new(false);
    let (php, rust) = p.req("/wp-admin/install.php?step=1&language=he_IL", None);
    assert!(
        php.body.contains("admin-color-modern rtl"),
        "PHP renders right-to-left"
    );
    same("he step 1", php, rust);
    let (php, rust) = p.req(
        "/wp-admin/install.php?step=2",
        Some(&install_form("admin", "he_IL")),
    );
    same("he success", php, rust);
    compare_databases(&p.php_db, &p.rust_db);
}

#[test]
fn upgrade_localized_site_matches_php() {
    if !environment_ok() {
        eprintln!("skipping: PHP or MySQL unavailable");
        return;
    }
    let p = InstallPair::new(true);
    p.sql("UPDATE `{db}`.wp_options SET option_value = 'de_DE' WHERE option_name = 'WPLANG'");
    p.sql("INSERT IGNORE INTO `{db}`.wp_options (option_name, option_value, autoload) VALUES ('WPLANG', 'de_DE', 'auto')");
    for path in ["/wp-admin/upgrade.php", "/wp-admin/upgrade.php?step=1"] {
        let (php, rust) = p.req(path, None);
        same(&format!("current {path}"), php, rust);
    }
    p.sql("UPDATE `{db}`.wp_options SET option_value = '60421' WHERE option_name = 'db_version'");
    let (php, rust) = p.req("/wp-admin/upgrade.php", None);
    assert!(
        php.body.contains("Datenbank-Aktualisierung"),
        "PHP loaded de_DE"
    );
    same("old step 0", php, rust);
    let (php, rust) = p.req("/wp-admin/upgrade.php?step=1", None);
    same("old step 1", php, rust);
    compare_databases(&p.php_db, &p.rust_db);
}
