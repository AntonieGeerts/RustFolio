//! Fixes requested by the wave-2 crates: `wp_get_nocache_headers()` with
//! `'Last-Modified' => false`, translatable reset/login strings (every msgid checked against
//! the PHP source), the locale switch around the reset email,
//! `wp_is_password_reset_allowed_for_user()` by user id and `wp_referer_field()` honouring
//! the `REQUEST_URI` override. Expected values from wp-php; DB tests skip without MySQL.

use rf_auth::die::{DieArgs, wp_die_response};
use rf_auth::redirect::{wp_get_nocache_headers, wp_get_nocache_headers_value};
use rf_auth::reset::{
    LocaleSwitcher, Mailer, retrieve_password, wp_is_password_reset_allowed_for_user_id,
};
use rf_auth::*;
use rf_core::{App, Ctx, Request, Value, json};
use std::process::Command;
use std::sync::{Arc, Mutex};

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

fn wp_php(code: &str) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        return None;
    }
    let out = Command::new(WP_PHP).arg(code).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn db_available() -> bool {
    let cfg = rf_core::testing::test_config(rf_core::testing::REFERENCE_DB);
    rf_core::Db::connect(&cfg).and_then(|db| db.get_var("SELECT 1", ())).is_ok()
}

fn app(name: &str, setup: impl FnOnce(&mut rf_core::AppBuilder)) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("skipping: dev MySQL unavailable");
        return None;
    }
    let mut b = rf_core::testing::test_builder(name);
    rf_auth::register(&mut b);
    setup(&mut b);
    Some(b.build())
}

fn req(path: &str) -> Request {
    let mut r = Request::get(path);
    r.host = "127.0.0.1:8081".into();
    r.remote_addr = "10.1.2.3".into();
    r
}

#[test]
fn nocache_headers_include_last_modified_false() {
    let ctx = Ctx::new(rf_core::testing::offline_app(), Request::get("/"));
    let Some(php) = wp_php("echo json_encode(wp_get_nocache_headers()); add_filter('nocache_headers', function($h){ $h['X-A'] = 'b'; $h['Last-Modified'] = 'x'; return $h; }); echo \"\\n\", json_encode(wp_get_nocache_headers());") else {
        eprintln!("wp-php unavailable; skipping");
        return;
    };
    let mut lines = php.lines();
    let plain: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let filtered: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let v = wp_get_nocache_headers_value(&ctx);
    assert_eq!(serde_json::to_string(&v).unwrap(), serde_json::to_string(&plain).unwrap());
    rf_core::hooks::add_filter(&ctx, "nocache_headers", "t", 10, |_, mut h, _| {
        h["X-A"] = json!("b");
        h["Last-Modified"] = json!("x");
        h
    });
    let v = wp_get_nocache_headers_value(&ctx);
    assert_eq!(serde_json::to_string(&v).unwrap(), serde_json::to_string(&filtered).unwrap());
    // The legacy list form still omits Last-Modified (nocache_headers() unsets it).
    assert!(wp_get_nocache_headers(&ctx).iter().all(|(k, _)| k != "Last-Modified"));
    assert_eq!(php_trim(" \t\n\r\0\x0Bx \u{a0}"), "x \u{a0}");
}

/// A translator that wraps every string in «…» and records the msgids it was asked for.
fn translating_app(
    name: &str,
    seen: Arc<Mutex<Vec<String>>>,
    sent: Arc<Mutex<Vec<MailMessage>>>,
    switches: Arc<Mutex<Vec<String>>>,
) -> Option<Arc<App>> {
    app(name, move |b| {
        b.ext.insert(rf_core::l10n::Translator(Arc::new(move |_ctx, text, _context, _domain| {
            seen.lock().unwrap().push(text.to_string());
            format!("«{text}»")
        })));
        b.registry::<Mailer>().set(move |_, m| {
            sent.lock().unwrap().push(m.clone());
            true
        });
        let (s1, s2) = (switches.clone(), switches);
        let ls = b.registry::<LocaleSwitcher>();
        ls.switch_to_user_locale = Some(Arc::new(move |_, id| {
            s1.lock().unwrap().push(format!("switch {id}"));
            true
        }));
        ls.restore_previous_locale = Some(Arc::new(move |_| s2.lock().unwrap().push("restore".into())));
    })
}

fn php_source() -> String {
    ["wp-includes/user.php", "wp-includes/pluggable.php"]
        .iter()
        .map(|f| std::fs::read_to_string(format!("/var/www/wprust/wordpress/{f}")).unwrap_or_default())
        .collect()
}

#[test]
fn reset_and_login_strings_are_translated() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sent = Arc::new(Mutex::new(Vec::new()));
    let switches = Arc::new(Mutex::new(Vec::new()));
    let Some(app) = translating_app("rf_test_auth_w2_l10n", seen.clone(), sent.clone(), switches.clone()) else {
        return;
    };
    let ctx = Ctx::new(app, req("/wp-login.php?action=lostpassword"));
    retrieve_password(&ctx, "admin").unwrap().unwrap();
    let mail = sent.lock().unwrap()[0].clone();
    assert_eq!(mail.subject, "«[RustFolio Reference] Password Reset»");
    assert!(mail.message.starts_with(
        "«Someone has requested a password reset for the following account:»\r\n\r\n«Site Name: RustFolio Reference»\r\n\r\n«Username: admin»\r\n\r\n«If this was a mistake, ignore this email and nothing will happen.»\r\n\r\n«To reset your password, visit the following address:»\r\n\r\nhttp://127.0.0.1:8081/wp-login.php?login=admin&key="
    ), "{}", mail.message);
    assert!(mail.message.ends_with("«This password reset request originated from the IP address 10.1.2.3.»\r\n"));
    assert_eq!(*switches.lock().unwrap(), vec!["switch 1".to_string(), "restore".to_string()]);
    let e = retrieve_password(&ctx, "nobody").unwrap().unwrap_err();
    assert_eq!(e.errors["invalidcombo"][0], "«<strong>Error:</strong> There is no account with that username or email address.»");
    retrieve_password(&ctx, "").unwrap().unwrap_err();
    retrieve_password(&ctx, "nobody@example.com").unwrap().unwrap_err();
    rf_auth::reset::check_password_reset_key(&ctx, "", "admin").unwrap().unwrap_err();
    // Login errors.
    let e = rf_auth::authenticate::wp_authenticate(&ctx, "admin", "wrong").unwrap_err();
    assert!(e.get_error_message().starts_with("«<strong>Error:</strong> The password you entered for the username <strong>admin</strong> is incorrect.» <a href=\""), "{}", e.get_error_message());
    assert!(e.get_error_message().ends_with("\">«Lost your password?»</a>"));
    let e = rf_auth::authenticate::wp_authenticate(&ctx, "ghost", "x").unwrap_err();
    assert_eq!(e.get_error_message(), "«<strong>Error:</strong> The username <strong>ghost</strong> is not registered on this site. If you are unsure of your username, try your email address instead.»");
    rf_auth::authenticate::wp_authenticate(&ctx, "", "").unwrap_err();
    rf_auth::authenticate::wp_authenticate(&ctx, "ghost@example.com", "x").unwrap_err();
    rf_auth::authenticate::wp_authenticate(&ctx, "admin@example.com", "wrong").unwrap_err();
    // Every msgid exists verbatim as a gettext call in WordPress' PHP source.
    let src = php_source();
    let seen = seen.lock().unwrap().clone();
    assert!(seen.len() >= 15, "{seen:?}");
    for msgid in seen {
        let php_literal = format!("__( '{}' )", msgid.replace('\'', "\\'"));
        assert!(src.contains(&php_literal), "msgid not found in PHP source: {msgid:?}");
    }
}

#[test]
fn password_reset_allowed_by_user_id() {
    let Some(app) = app("rf_test_auth_w2_allowed", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app, req("/"));
    let Some(php) = wp_php("var_export([wp_is_password_reset_allowed_for_user(1), wp_is_password_reset_allowed_for_user(99999)]);") else {
        return;
    };
    assert_eq!(php.split_whitespace().collect::<String>(), "array(0=>true,1=>false,)");
    assert!(wp_is_password_reset_allowed_for_user_id(&ctx, 1).unwrap().unwrap());
    assert!(!wp_is_password_reset_allowed_for_user_id(&ctx, 99999).unwrap().unwrap());
    assert!(!wp_is_password_reset_allowed_for_user_id(&ctx, 0).unwrap().unwrap());
    rf_core::hooks::add_filter(&ctx, "allow_password_reset", "t", 10, |_, _, a| json!(a[0] != json!(1)));
    assert!(!wp_is_password_reset_allowed_for_user_id(&ctx, 1).unwrap().unwrap());
}

#[test]
fn referer_field_uses_request_uri_override() {
    let ctx = Ctx::new(rf_core::testing::offline_app(), req("/wp-admin/edit-tags.php?taxonomy=category&message=1&_wp_http_referer=x"));
    let Some(php) = wp_php("$_SERVER['REQUEST_URI'] = remove_query_arg( array( 'message' ), '/wp-admin/edit-tags.php?taxonomy=category&message=1&_wp_http_referer=x' ); echo wp_referer_field(false);") else {
        return;
    };
    let uri = rf_core::util::remove_query_arg(&["message"], &ctx.request_uri());
    ctx.set_request_uri(uri);
    assert_eq!(rf_auth::nonces::wp_referer_field(&ctx), php);
}

/// Loads the reference WordPress against database `db` (like `wp-php`) and returns its
/// output — the early `wp_die()` page when wp-settings.php dies.
fn php_load_db(db: &str) -> Option<String> {
    let code = "$_SERVER['HTTP_HOST']='127.0.0.1:8082'; $_SERVER['REQUEST_URI']='/'; $_SERVER['SERVER_NAME']='127.0.0.1'; define('WP_USE_THEMES', false); require '/var/www/wprust/reference/wp-eval/wp-load.php'; echo 'LOADED';";
    let out = Command::new("php").arg("-d").arg("display_errors=stderr").arg("-r").arg(code).env("RF_WP_DB", db).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn wp_die_before_settings_matches_php_early_page() {
    let Some(app) = app("rf_test_auth_w2_early_die", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/"));
    let msg = "<h1>Error establishing a database connection</h1>";
    let r = wp_die_response(&ctx, msg, "Database Error", DieArgs::default().before_settings());
    let body = r.body_str();
    assert!(body.starts_with("<!DOCTYPE html>\n<html dir='ltr'>\n"), "{body}");
    assert!(!body.contains("robots"));
    assert_eq!(r.status, 500);
    assert_eq!(r.header("Cache-Control"), Some("no-cache, must-revalidate, max-age=0, no-store, private"));
    // wp_die_early() is the same page.
    let rf_core::RfError::Halt(e) = rf_auth::die::wp_die_early(&ctx, msg, "Database Error", DieArgs::default()) else {
        panic!("expected a halt")
    };
    assert_eq!(e.body_str(), body);
    // Ground truth: PHP dies from wp_not_installed() → dead_db() when siteurl is missing.
    ctx.db().query("DELETE FROM wp_options WHERE option_name = 'siteurl'", ()).unwrap();
    if let Some(php) = php_load_db("rf_test_auth_w2_early_die") {
        assert_eq!(body, php);
    } else {
        eprintln!("php unavailable; skipping comparison");
    }
    // The late (fully loaded) page still has language_attributes() and robots.
    let ctx = Ctx::new(app, req("/"));
    let late = wp_die_response(&ctx, msg, "Database Error", DieArgs::default());
    assert!(late.body_str().starts_with("<!DOCTYPE html>\n<html lang=\"en-US\">\n"));
    assert!(late.body_str().contains("<meta name='robots'"));
}

#[test]
fn wp_die_early_rtl_and_translations() {
    let mut b = rf_core::testing::offline_builder();
    rf_auth::register(&mut b);
    b.ext.insert(rf_core::l10n::Translator(Arc::new(|_ctx, text, context, _domain| match (text, context) {
        ("ltr", "text direction") => "rtl".into(),
        ("WordPress &rsaquo; Error", "") => "Fehler".into(),
        ("&laquo; Back", "") => "Zurück".into(),
        _ => text.to_string(),
    })));
    let ctx = Ctx::new(b.build(), Request::get("/"));
    assert!(rf_auth::die::is_rtl(&ctx));
    let r = wp_die_response(&ctx, "x", "", DieArgs::default().before_settings().with_back_link());
    let body = r.body_str();
    assert!(body.starts_with("<!DOCTYPE html>\n<html dir='rtl'>\n"), "{body}");
    assert!(body.contains("\t<title>Fehler</title>\n"));
    assert!(body.contains("\t\tbody { font-family: Tahoma, Arial; }\t</style>"));
    assert!(body.contains("<a href='javascript:history.back()'>Zurück</a>"));
    assert!(!body.contains("robots"));
}

#[test]
fn language_attributes_without_db_use_the_locale() {
    // No database: the locale comes from WPLANG / the `locale` filter, not a hard-coded en-US.
    let ctx = Ctx::new(rf_core::testing::offline_app(), Request::get("/"));
    assert_eq!(rf_auth::die::get_language_attributes(&ctx), "lang=\"en-US\"");
    let mut b = rf_core::AppBuilder::new(
        rf_core::Config::parse_wp_config("define('WPLANG', 'de_DE'); $table_prefix = 'wp_';", rf_core::testing::web_root()),
        None,
    );
    rf_auth::register(&mut b);
    let ctx = Ctx::new(b.build(), Request::get("/"));
    assert_eq!(rf_auth::die::get_language_attributes(&ctx), "lang=\"de-DE\"");
    let ctx = Ctx::new(rf_core::testing::offline_app(), Request::get("/"));
    rf_core::hooks::add_filter(&ctx, "locale", "t", 10, |_, _, _| json!("pt_BR"));
    let got = rf_auth::die::get_language_attributes(&ctx);
    let Some(php) = wp_php("add_filter('locale', fn() => 'pt_BR'); echo get_language_attributes();") else {
        assert_eq!(got, "lang=\"pt-BR\"");
        return;
    };
    assert_eq!(got, php);
    // A translated `html_lang_attribute` wins when it is a valid tag.
    let mut b = rf_core::testing::offline_builder();
    rf_auth::register(&mut b);
    b.ext.insert(rf_core::l10n::Translator(Arc::new(|_ctx, text, _c, _d| {
        if text == "html_lang_attribute" { "de-CH".into() } else { text.to_string() }
    })));
    let ctx = Ctx::new(b.build(), Request::get("/"));
    assert_eq!(rf_auth::die::get_language_attributes(&ctx), "lang=\"de-CH\"");
}
