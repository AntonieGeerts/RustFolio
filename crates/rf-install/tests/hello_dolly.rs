//! The Hello Dolly port compared with the PHP plugin run inside the reference WordPress
//! (`reference/wp-php` oracle, read-only). Skipped when the oracle or MySQL is unavailable.

mod common;

use common::*;
use std::collections::BTreeSet;
use std::process::Command;

const ORACLE: &str = "/var/www/wprust/reference/wp-php";

fn oracle(code: &str) -> Option<String> {
    let out = Command::new(ORACLE).arg(code).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// PHP: load hello.php, collect the distinct `hello_dolly()` outputs of many calls (the
/// lyric is random) plus `dolly_css()`, optionally under another locale.
fn php_outputs(locale: Option<&str>) -> Option<(BTreeSet<String>, String)> {
    let filter = locale
        .map(|l| format!("add_filter( 'locale', function () {{ return '{l}'; }} );"))
        .unwrap_or_default();
    let code = format!(
        "include_once WP_PLUGIN_DIR . '/hello.php'; {filter} $s = array();\
         for ( $i = 0; $i < 600; $i++ ) {{ ob_start(); hello_dolly(); $s[ ob_get_clean() ] = 1; }}\
         ob_start(); dolly_css(); echo json_encode( array( array_keys( $s ), ob_get_clean() ) );"
    );
    let v: serde_json::Value = serde_json::from_str(&oracle(&code)?).ok()?;
    let set = v[0]
        .as_array()?
        .iter()
        .filter_map(|s| s.as_str().map(String::from))
        .collect();
    Some((set, v[1].as_str()?.to_string()))
}

fn rust_outputs(
    app: &std::sync::Arc<rf_core::App>,
    locale: Option<&str>,
) -> (BTreeSet<String>, String) {
    let ctx = rf_core::Ctx::new(
        app.clone(),
        make_request("127.0.0.1:8082", "/wp-admin/", None, &[]),
    );
    if let Some(l) = locale {
        let l = l.to_string();
        rf_core::hooks::add_filter(&ctx, "locale", "test_locale", 10, move |_, _, _| {
            serde_json::json!(l.clone())
        });
    }
    let set: BTreeSet<String> = (0..rf_install::hello_dolly::lyric_count())
        .map(|i| {
            rf_install::hello_dolly::dolly_markup(&ctx, &rf_install::hello_dolly::lyric(&ctx, i))
        })
        .collect();
    // The plugin's own hooks print the same things.
    use rf_core::plugin::Plugin;
    rf_install::hello_dolly::HelloDolly.load(&ctx);
    rf_core::hooks::do_action(&ctx, "admin_notices", &[]);
    let notice = ctx.take_output();
    assert!(
        set.contains(&notice),
        "admin_notices prints one of the lyric paragraphs: {notice}"
    );
    rf_core::hooks::do_action(&ctx, "admin_head", &[]);
    (set, ctx.take_output())
}

#[test]
fn hello_dolly_matches_php() {
    if !environment_ok() || !std::path::Path::new(ORACLE).exists() {
        eprintln!("skipping: PHP oracle or MySQL unavailable");
        return;
    }
    struct DropDb(String);
    impl Drop for DropDb {
        fn drop(&mut self) {
            drop_db(&self.0);
        }
    }
    let db = DropDb(format!("rf_test_install_dolly_{}", std::process::id()));
    create_reference_copy(&db.0);
    let app = db_app(&db.0, "", rf_install::InstallSettings::default());
    for locale in [None, Some("de_DE")] {
        let Some((php_set, php_css)) = php_outputs(locale) else {
            panic!("oracle failed");
        };
        let (rust_set, rust_css) = rust_outputs(&app, locale);
        // 27 lines, 17 distinct (the song repeats some).
        assert_eq!(
            php_set.len(),
            17,
            "PHP produced every distinct lyric ({locale:?})"
        );
        assert_eq!(php_set, rust_set, "lyric paragraphs ({locale:?})");
        assert_eq!(php_css, rust_css, "dolly_css ({locale:?})");
    }
}
