//! Differential install tests: the same `wp_install()` call is made by the real PHP
//! WordPress 7.1.5 (through `wp-php`, with `$wpdb` switched to a fresh empty database) and by
//! RustFolio (into another fresh empty database); then every table is compared row by row.
//!
//! The scenarios cover inputs the `wp_ref` reference install does not: a private site, a
//! sub-directory URL, HTML/quotes in the title, a non-ASCII user name (`remove_accents()`),
//! a generated password, and translated install strings (gettext filters / a translator).
//! Skipped when MySQL or PHP is unavailable.

mod common;

use base64::Engine;
use common::*;
use rf_core::{Ctx, Db, DbRow, Value, json};
use rf_schema::{InstallArgs, install};
use std::rc::Rc;

struct Scenario {
    name: &'static str,
    title: &'static str,
    user: &'static str,
    email: &'static str,
    public: bool,
    password: &'static str,
    language: &'static str,
    url: &'static str,
    /// PHP run right before `wp_install()`.
    php_setup: &'static str,
    /// The same customisation for RustFolio.
    rust_setup: fn(&Ctx),
}

/// The admin connection (to create databases) — `None` when MySQL is down.
fn admin() -> Option<Db> {
    reference_db()
}

fn create_empty_db(admin: &Db, name: &str) {
    admin
        .query(&format!("DROP DATABASE IF EXISTS `{name}`"), ())
        .unwrap();
    admin
        .query(&format!("CREATE DATABASE `{name}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"), ())
        .unwrap();
}

fn connect(name: &str) -> Db {
    Db::connect(&rf_core::testing::test_config(name)).unwrap()
}

/// Runs the PHP installer; returns (time() before the install, wp_install()'s result).
fn php_install(db_name: &str, s: &Scenario) -> Option<(i64, Value)> {
    let args = json!({
        "db": db_name, "url": s.url, "title": s.title, "user": s.user, "email": s.email,
        "public": if s.public { 1 } else { 0 }, "password": s.password, "lang": s.language,
    });
    let b64 = base64::engine::general_purpose::STANDARD.encode(args.to_string());
    let code = format!(
        r#"require_once ABSPATH . 'wp-admin/includes/upgrade.php';
$a = json_decode( base64_decode( '{b64}' ), true );
define( 'WP_SITEURL', $a['url'] );
$wpdb->select( $a['db'] );
wp_cache_flush();
$GLOBALS['wp_roles'] = null;
wp_installing( true ); // wp-admin/install.php defines WP_INSTALLING.
add_filter( 'pre_wp_mail', '__return_false' );
add_filter( 'pre_http_request', function () {{ return new WP_Error( 'blocked', 'blocked' ); }} );
{setup}
$t = time();
$r = wp_install( $a['title'], $a['user'], $a['email'], $a['public'], '', wp_slash( $a['password'] ), $a['lang'] );
$wpdb->select( DB_NAME );
echo json_encode( array( 'time' => $t, 'r' => $r ) );"#,
        setup = s.php_setup
    );
    let out = wp_php(&code)?;
    let v: Value = serde_json::from_str(out.trim()).ok().or_else(|| {
        eprintln!("unexpected wp-php output: {out}");
        None
    })?;
    Some((v["time"].as_i64()?, v["r"].clone()))
}

fn rows(db: &Db, sql: &str) -> Vec<DbRow> {
    db.get_results(sql, ()).unwrap()
}

fn strip(mut r: DbRow, cols: &[&str]) -> DbRow {
    for c in cols {
        r.0.shift_remove(*c);
    }
    r
}

/// Options with the install-time timestamps made relative to `t`.
fn normalized_options(db: &Db, t: i64) -> Vec<(String, String, String, String)> {
    let ts = regex::Regex::new(r"i:(\d{10});").unwrap();
    rows(
        db,
        "SELECT option_id, option_name, option_value, autoload FROM wp_options ORDER BY option_id",
    )
    .into_iter()
    .map(|r| {
        let name = r.s("option_name").to_string();
        let mut value = r.s("option_value").to_string();
        match name.as_str() {
            "cron" => {
                value = ts
                    .replace_all(&value, |c: &regex::Captures| {
                        let d = c[1].parse::<i64>().unwrap() - t;
                        // Tolerate a clock tick during the PHP install.
                        format!("i:T+{};", (d + 30) / 60 * 60)
                    })
                    .into_owned();
            }
            "admin_email_lifespan" => {
                let d = value.parse::<i64>().unwrap() - t;
                assert!(
                    (15_552_000..15_552_060).contains(&d),
                    "admin_email_lifespan offset {d}"
                );
                value = "T+15552000".into();
            }
            _ => {}
        }
        (
            r.s("option_id").to_string(),
            name,
            value,
            r.s("autoload").to_string(),
        )
    })
    .collect()
}

fn local_offset_secs(row: &DbRow) -> i64 {
    let p = |s: &str| {
        chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
            .unwrap()
            .and_utc()
            .timestamp()
    };
    p(row.s("post_date")) - p(row.s("post_date_gmt"))
}

fn run(s: Scenario) {
    let Some(admin) = admin() else {
        eprintln!("skipping {}: dev MySQL unavailable", s.name);
        return;
    };
    let php_db = format!("rf_test_schema_php_{}", s.name);
    create_empty_db(&admin, &php_db);
    let Some((php_time, php_result)) = php_install(&php_db, &s) else {
        eprintln!("skipping {}: wp-php unavailable", s.name);
        return;
    };

    let app = empty_app(&format!("rf_test_schema_rs_{}", s.name)).unwrap();
    let ctx = cli(&app);
    (s.rust_setup)(&ctx);
    let hash = |p: &str| wp_hash_password(p);
    let result = install(
        &ctx,
        InstallArgs {
            blog_title: s.title.into(),
            user_name: s.user.into(),
            user_email: s.email.into(),
            is_public: s.public,
            user_password: s.password.into(),
            language: s.language.into(),
            site_url: s.url.into(),
            hash_password: &hash,
            mail: None,
            pingback_probe: None,
        },
    )
    .unwrap();

    // wp_install()'s return value.
    assert_eq!(json!(result.url), php_result["url"], "url");
    assert_eq!(json!(result.user_id), php_result["user_id"], "user_id");
    assert_eq!(
        json!(result.password_message),
        php_result["password_message"],
        "password_message"
    );
    if !s.password.trim().is_empty() {
        // PHP returns the trimmed, wp_slash()ed password it was given.
        assert_eq!(
            json!(rf_schema::util::wp_slash(s.password.trim())),
            php_result["password"],
            "password"
        );
    } else {
        assert_eq!(result.password.len(), 12);
    }

    let ours = ctx.db().clone();
    let php = connect(&php_db);

    // Options.
    let o = normalized_options(&ours, ctx.time());
    let p = normalized_options(&php, php_time);
    for (a, b) in o.iter().zip(p.iter()) {
        assert_eq!(a, b, "[{}] option", s.name);
    }
    assert_eq!(o.len(), p.len(), "[{}] number of options", s.name);

    // Content.
    let dated_posts = [
        "post_date",
        "post_date_gmt",
        "post_modified",
        "post_modified_gmt",
    ];
    let dated_comments = ["comment_date", "comment_date_gmt"];
    let user_volatile = ["user_pass", "user_registered"];
    for (sql, volatile) in [
        ("SELECT * FROM wp_posts ORDER BY ID", &dated_posts[..]),
        ("SELECT * FROM wp_postmeta ORDER BY meta_id", &[][..]),
        ("SELECT * FROM wp_terms ORDER BY term_id", &[][..]),
        (
            "SELECT * FROM wp_term_taxonomy ORDER BY term_taxonomy_id",
            &[][..],
        ),
        (
            "SELECT * FROM wp_term_relationships ORDER BY object_id",
            &[][..],
        ),
        (
            "SELECT * FROM wp_comments ORDER BY comment_ID",
            &dated_comments[..],
        ),
        ("SELECT * FROM wp_commentmeta", &[][..]),
        ("SELECT * FROM wp_links", &[][..]),
        ("SELECT * FROM wp_termmeta", &[][..]),
        ("SELECT * FROM wp_users ORDER BY ID", &user_volatile[..]),
        (
            "SELECT * FROM wp_usermeta WHERE meta_key != 'session_tokens' ORDER BY umeta_id",
            &[][..],
        ),
    ] {
        let a: Vec<DbRow> = rows(&ours, sql)
            .into_iter()
            .map(|r| strip(r, volatile))
            .collect();
        let b: Vec<DbRow> = rows(&php, sql)
            .into_iter()
            .map(|r| strip(r, volatile))
            .collect();
        assert_eq!(a, b, "[{}] {sql}", s.name);
    }
    // Local vs GMT post dates use the same timezone.
    let a = rows(
        &ours,
        "SELECT post_date, post_date_gmt FROM wp_posts ORDER BY ID",
    );
    let b = rows(
        &php,
        "SELECT post_date, post_date_gmt FROM wp_posts ORDER BY ID",
    );
    assert_eq!(
        a.iter().map(local_offset_secs).collect::<Vec<_>>(),
        b.iter().map(local_offset_secs).collect::<Vec<_>>()
    );

    // The tables themselves.
    for t in ours.get_col("SHOW TABLES", ()).unwrap() {
        assert_eq!(
            show_create(&ours, &t),
            show_create(&php, &t),
            "SHOW CREATE TABLE {t}"
        );
    }
    let _ = admin.query(&format!("DROP DATABASE IF EXISTS `{php_db}`"), ());
}

#[test]
fn private_subdirectory_site_with_unusual_names() {
    run(Scenario {
        name: "unusual",
        title: "Tom & Jerry's <b>Blög</b> \"quoted\" &amp; more",
        user: "Jösé Ñandú-Æsir",
        email: "Jose@Example.com",
        public: false,
        password: "pa\\ss\"w'rd ",
        language: "",
        url: "http://php.test/sub/dir",
        php_setup: "",
        rust_setup: |_| {},
    });
}

#[test]
fn generated_password_on_https() {
    run(Scenario {
        name: "generated",
        title: "Generated",
        user: "admin",
        email: "admin@example.org",
        public: true,
        password: "",
        language: "",
        url: "https://secure.example.org",
        php_setup: "",
        rust_setup: |_| {},
    });
}

/// Every translatable install string is wrapped in « » by `gettext` /
/// `gettext_with_context` filters on both sides: this pins down exactly which strings
/// WordPress translates (and the slug/URL/number sanitizing applied to translations).
#[test]
fn gettext_filters_apply_to_the_same_strings() {
    run(Scenario {
        name: "gettext",
        title: "Translated",
        user: "admin",
        email: "admin@example.com",
        public: true,
        password: "secret",
        language: "",
        url: "http://127.0.0.1:8081",
        php_setup: r#"add_filter( 'gettext', function ( $t ) { return '«' . $t . '»'; } );
add_filter( 'gettext_with_context', function ( $t ) { return '«' . $t . '»'; } );"#,
        rust_setup: |ctx| {
            let wrap = |_: &Ctx, v: Value, _: &[Value]| {
                json!(format!("«{}»", rf_core::php::to_php_string(&v)))
            };
            rf_core::hooks::add_filter(ctx, "gettext", "test_wrap", 10, wrap);
            rf_core::hooks::add_filter(ctx, "gettext_with_context", "test_wrap", 10, wrap);
        },
    });
}

/// A "German" install: PHP maps a few strings with gettext filters, RustFolio gets the same
/// mapping through `rf_schema::l10n::set_translator()` — including a timezone string as
/// the default GMT offset (→ `timezone_string`, local post dates) and a localized
/// WordPress.org URL.
#[test]
fn translator_localizes_defaults() {
    run(Scenario {
        name: "translated",
        title: "Mein Blog",
        user: "admin",
        email: "admin@example.de",
        public: true,
        password: "geheim",
        language: "",
        url: "http://127.0.0.1:8081",
        php_setup: r#"$map = array(
  'Uncategorized' => 'Allgemein', 'Hello world!' => 'Hallo Welt!', 'hello-world' => 'hallo-welt',
  'Sample Page' => 'Beispiel-Seite', 'sample-page' => 'beispiel-seite', 'F j, Y' => 'j. F Y', 'g:i a' => 'G:i',
  'https://wordpress.org/' => 'https://de.wordpress.org/', 'A WordPress Commenter' => 'Ein WordPress-Kommentator',
  'Privacy Policy' => 'Datenschutzerklärung', 'privacy-policy' => 'datenschutzerklaerung', 'Comments' => 'Kommentare',
  'Your chosen password.' => 'Dein gewähltes Passwort.', 'My Site' => 'Meine Website',
);
add_filter( 'gettext', function ( $t, $text ) use ( $map ) { return $map[ $text ] ?? $t; }, 10, 2 );
add_filter( 'gettext_with_context', function ( $t, $text, $context ) use ( $map ) {
  if ( 'default GMT offset or timezone string' === $context ) { return 'Europe/Berlin'; }
  if ( 'start of week' === $context ) { return '0'; }
  if ( 'Default category slug' === $context ) { return 'allgemein'; }
  return $map[ $text ] ?? $t;
}, 10, 3 );"#,
        rust_setup: |ctx| {
            rf_schema::l10n::set_translator(
                ctx,
                Rc::new(|_: &Ctx, text: &str, context: &str| {
                    match context {
                        "default GMT offset or timezone string" => return "Europe/Berlin".into(),
                        "start of week" => return "0".into(),
                        "Default category slug" => return "allgemein".into(),
                        _ => {}
                    }
                    match text {
                        "Uncategorized" => "Allgemein",
                        "Hello world!" => "Hallo Welt!",
                        "hello-world" => "hallo-welt",
                        "Sample Page" => "Beispiel-Seite",
                        "sample-page" => "beispiel-seite",
                        "F j, Y" => "j. F Y",
                        "g:i a" => "G:i",
                        "https://wordpress.org/" => "https://de.wordpress.org/",
                        "A WordPress Commenter" => "Ein WordPress-Kommentator",
                        "Privacy Policy" => "Datenschutzerklärung",
                        "privacy-policy" => "datenschutzerklaerung",
                        "Comments" => "Kommentare",
                        "Your chosen password." => "Dein gewähltes Passwort.",
                        "My Site" => "Meine Website",
                        other => other,
                    }
                    .to_string()
                }),
            );
        },
    });
}
