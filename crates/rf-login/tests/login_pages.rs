//! wp-login.php: full-page HTML (and the relevant headers) of every action / error state
//! compared with PHP.

mod support;
use support::*;

fn pair(name: &str) -> Option<(PhpServer, std::sync::Arc<rf_core::App>)> {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return None;
    }
    let php = PhpServer::start(&format!("rf_test_rf_login_{name}_php"))?;
    let app = build_app(&format!("rf_test_rf_login_{name}_rs"), |_| {});
    Some((php, app))
}

const HEADERS: &[&str] = &[
    "content-type",
    "cache-control",
    "expires",
    "x-frame-options",
    "content-security-policy",
    "referrer-policy",
    "location",
    "x-redirect-by",
];

fn test_cookie() -> Vec<(String, String)> {
    vec![("wordpress_test_cookie".into(), "WP%20Cookie%20check".into())]
}

fn compare(
    php: &PhpServer,
    app: &std::sync::Arc<rf_core::App>,
    method: &str,
    path: &str,
    form: &[(&str, &str)],
    cookies: &[(String, String)],
) -> (HttpResult, HttpResult) {
    let p = php.request(method, path, form, cookies);
    let r = run(app, method, path, form, cookies);
    let what = format!("{method} {path} {form:?}");
    eprintln!("{what}: php {} {} bytes, rust {} {} bytes", p.status, p.body.len(), r.status, r.body.len());
    assert_eq!(p.status, r.status, "{what}: status");
    for h in HEADERS {
        assert_eq!(p.header(h).map(normalize), r.header(h).map(normalize), "{what}: header {h}");
    }
    let mut pc: Vec<String> = p.headers_named("set-cookie").iter().map(|c| normalize(c)).collect();
    let mut rc: Vec<String> = r.headers_named("set-cookie").iter().map(|c| normalize(c)).collect();
    pc.sort();
    rc.sort();
    assert_eq!(pc, rc, "{what}: cookies");
    assert_same(&what, &p.body, &r.body);
    (p, r)
}

#[test]
fn login_screens_get() {
    let Some((php, app)) = pair("get") else { return };
    for path in [
        "/wp-login.php",
        "/wp-login.php?action=login",
        "/wp-login.php?action=lostpassword",
        "/wp-login.php?action=retrievepassword",
        "/wp-login.php?action=lostpassword&error=expiredkey",
        "/wp-login.php?action=lostpassword&error=invalidkey",
        "/wp-login.php?action=register",
        "/wp-login.php?action=rp",
        "/wp-login.php?action=resetpass",
        "/wp-login.php?action=rp&key=abc&login=admin",
        "/wp-login.php?checkemail=confirm",
        "/wp-login.php?checkemail=registered",
        "/wp-login.php?action=checkemail&checkemail=confirm",
        "/wp-login.php?loggedout=true",
        "/wp-login.php?registration=disabled",
        "/wp-login.php?interim-login=1",
        "/wp-login.php?reauth=1",
        "/wp-login.php?redirect_to=http%3A%2F%2F127.0.0.1%3A8081%2Fwp-admin%2Foptions.php&reauth=1",
        "/wp-login.php?action=confirmaction",
        "/wp-login.php?action=confirmaction&request_id=5",
        "/wp-login.php?action=confirmaction&request_id=5&confirm_key=abc",
        "/wp-login.php?action=logout",
        "/wp-login.php?action=logout&_wpnonce=bad",
        "/wp-login.php?action=postpass",
        "/wp-login.php?action=confirm_admin_email",
        "/wp-login.php?action=entered_recovery_mode",
        "/wp-login.php?action=bogus",
        "/wp-login.php?wp_lang=en_US",
        "/wp-login.php?admin_email_remind_later=1",
    ] {
        compare(&php, &app, "GET", path, &[], &[]);
        compare(&php, &app, "GET", path, &[], &test_cookie());
    }
}

#[test]
fn login_screens_post_errors() {
    let Some((php, app)) = pair("posterr") else { return };
    let tc = test_cookie();
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("/wp-login.php", vec![("log", ""), ("pwd", ""), ("wp-submit", "Log In"), ("testcookie", "1")]),
        ("/wp-login.php", vec![("log", "admin"), ("pwd", ""), ("testcookie", "1")]),
        ("/wp-login.php", vec![("log", ""), ("pwd", "x"), ("testcookie", "1")]),
        ("/wp-login.php", vec![("log", "admin"), ("pwd", "wrong"), ("testcookie", "1")]),
        ("/wp-login.php", vec![("log", "nobody"), ("pwd", "wrong"), ("testcookie", "1")]),
        ("/wp-login.php", vec![("log", "admin@example.com"), ("pwd", "wrong"), ("testcookie", "1")]),
        ("/wp-login.php", vec![("log", "nobody@example.com"), ("pwd", "wrong"), ("testcookie", "1")]),
        ("/wp-login.php", vec![("log", "<b>x</b>"), ("pwd", "wrong"), ("rememberme", "forever")]),
        ("/wp-login.php?interim-login=1", vec![("log", "admin"), ("pwd", "wrong"), ("interim-login", "1")]),
        ("/wp-login.php?action=lostpassword", vec![("user_login", ""), ("wp-submit", "Get New Password")]),
        ("/wp-login.php?action=lostpassword", vec![("user_login", "nobody")]),
        ("/wp-login.php?action=lostpassword", vec![("user_login", "nobody@example.com")]),
        ("/wp-login.php?action=register", vec![("user_login", "x"), ("user_email", "x@example.com")]),
        ("/wp-login.php?action=postpass", vec![("post_password", "secret")]),
    ];
    for (path, form) in &cases {
        compare(&php, &app, "POST", path, form, &tc);
    }
    // Without the test cookie: the "cookies are blocked" error.
    compare(&php, &app, "POST", "/wp-login.php", &[("log", "admin"), ("pwd", "wrong"), ("testcookie", "1")], &[]);
}

/// A valid, empty `.mo` file (magic, revision 0, no strings).
fn empty_mo() -> Vec<u8> {
    let mut v = Vec::new();
    for n in [0x950412de_u32, 0, 0, 28, 28, 0, 28] {
        v.extend_from_slice(&n.to_le_bytes());
    }
    v
}

#[test]
fn login_language_switcher() {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return;
    }
    // Two "installed" languages in a private WP_LANG_DIR used by both sides.
    let dir = std::env::temp_dir().join(format!("rf-login-langs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["de_DE.mo", "fr_FR.mo", "admin-de_DE.mo", "continents-cities-de_DE.mo"] {
        std::fs::write(dir.join(f), empty_mo()).unwrap();
    }
    let lang_dir = dir.to_string_lossy().into_owned();
    let Some(php) = PhpServer::start_env("rf_test_rf_login_langs_php", &[("RF_LANG_DIR", &lang_dir)]) else { return };
    let ld = lang_dir.clone();
    let app = build_app_pre(
        "rf_test_rf_login_langs_rs",
        move |b| {
            b.cfg.constants.insert("WP_LANG_DIR".into(), ld);
        },
        |_| {},
    );
    for path in [
        "/wp-login.php",
        "/wp-login.php?action=lostpassword",
        "/wp-login.php?action=register",
        "/wp-login.php?redirect_to=http%3A%2F%2F127.0.0.1%3A8081%2Fwp-admin%2F&reauth=1",
        "/wp-login.php?action=lostpassword&redirect_to=%2Fx%3Fa%3D1%26b%3D%3Cc%3E",
        "/wp-login.php?interim-login=1",
        "/wp-login.php?checkemail=confirm",
        "/wp-login.php?wp_lang=de_DE",
        "/wp-login.php?wp_lang=fr_FR&action=lostpassword",
    ] {
        let (p, _) = compare(&php, &app, "GET", path, &[], &test_cookie());
        if !path.contains("interim") && p.status == 200 {
            assert!(p.body.contains("language-switcher-locales"), "{path}: php shows the switcher");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `.mo` file with the given `(msgid, msgstr)` pairs (plus the header entry).
fn mo_file(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut all: Vec<(String, String)> = vec![(
        String::new(),
        "Content-Type: text/plain; charset=UTF-8\nPlural-Forms: nplurals=2; plural=(n != 1);\nLanguage: de_DE\n".into(),
    )];
    all.extend(entries.iter().map(|(a, b)| (a.to_string(), b.to_string())));
    all.sort();
    let n = all.len() as u32;
    let (orig_off, trans_off) = (28u32, 28 + 8 * n);
    let mut data_off = 28 + 16 * n;
    let mut head: Vec<u8> = Vec::new();
    // No hash table; PHP's MO reader wants hash_addr right after the translations table.
    for v in [0x950412de_u32, 0, n, orig_off, trans_off, 0, 28 + 16 * n] {
        head.extend_from_slice(&v.to_le_bytes());
    }
    let mut otab = Vec::new();
    let mut ttab = Vec::new();
    let mut data = Vec::new();
    for (o, _) in &all {
        otab.extend_from_slice(&(o.len() as u32).to_le_bytes());
        otab.extend_from_slice(&data_off.to_le_bytes());
        data.extend_from_slice(o.as_bytes());
        data.push(0);
        data_off += o.len() as u32 + 1;
    }
    for (_, t) in &all {
        ttab.extend_from_slice(&(t.len() as u32).to_le_bytes());
        ttab.extend_from_slice(&data_off.to_le_bytes());
        data.extend_from_slice(t.as_bytes());
        data.push(0);
        data_off += t.len() as u32 + 1;
    }
    [head, otab, ttab, data].concat()
}

#[test]
fn translated_login_pages() {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return;
    }
    let dir = std::env::temp_dir().join(format!("rf-login-langs-de-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("de_DE.mo"),
        mo_file(&[
            ("Log In", "Anmelden"),
            ("Lost Password", "Passwort vergessen"),
            ("Username or Email Address", "Benutzername oder E-Mail-Adresse"),
            ("Get New Password", "Neues Passwort anfordern"),
            ("<strong>Error:</strong> There is no account with that username or email address.", "<strong>Fehler:</strong> Es gibt kein Konto mit diesem Benutzernamen."),
            ("<strong>Error:</strong> Please enter a username or email address.", "<strong>Fehler:</strong> Bitte Benutzernamen eingeben."),
            (
                "<strong>Error:</strong> The email could not be sent. Your site may not be correctly configured to send emails. <a href=\"%s\">Get support for resetting your password</a>.",
                "<strong>Fehler:</strong> Die E-Mail konnte nicht gesendet werden. <a href=\"%s\">Hilfe</a>.",
            ),
            ("https://wordpress.org/documentation/article/reset-your-password/", "https://de.wordpress.org/passwort/"),
            ("&larr; Go to %s", "&larr; Zur\u{fc}ck zu %s"),
            ("Someone has requested a password reset for the following account:", "Jemand m\u{f6}chte das Passwort zur\u{fc}cksetzen:"),
            ("Username: %s", "Benutzername: %s"),
            ("[%s] Password Reset", "[%s] Passwort zur\u{fc}cksetzen"),
        ]),
    )
    .unwrap();
    let lang_dir = dir.to_string_lossy().into_owned();
    let Some(php) = PhpServer::start_env("rf_test_rf_login_de_php", &[("RF_LANG_DIR", &lang_dir)]) else { return };
    let ld = lang_dir.clone();
    let rs_db = "rf_test_rf_login_de_rs";
    let log = dir.join("mail.log").to_string_lossy().into_owned();
    let app = build_app_pre(
        rs_db,
        move |b| {
            b.cfg.constants.insert("WP_LANG_DIR".into(), ld);
        },
        move |b| {
            b.cfg.constants.insert("RUSTFOLIO_MAIL_LOG".into(), log);
        },
    );
    for db in [php.db.as_str(), rs_db] {
        sql(db, "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('WPLANG', 'de_DE', 'auto') ON DUPLICATE KEY UPDATE option_value = 'de_DE'");
    }
    let tc = test_cookie();
    for path in ["/wp-login.php", "/wp-login.php?action=lostpassword"] {
        let (p, _) = compare(&php, &app, "GET", path, &[], &tc);
        assert!(p.body.contains("Anmelden") || p.body.contains("Passwort vergessen"), "{path}: translated");
    }
    let cases: Vec<Vec<(&str, &str)>> = vec![
        vec![("user_login", "")],
        vec![("user_login", "nobody")],
        vec![("user_login", "nobody@example.com")],
    ];
    for form in &cases {
        let (p, _) = compare(&php, &app, "POST", "/wp-login.php?action=lostpassword", form, &tc);
        assert!(p.body.contains("<strong>Fehler:</strong>"), "{form:?}: translated error");
    }
    // The mail failure page (no sendmail on either side).
    if !std::path::Path::new("/usr/sbin/sendmail").exists() && !std::path::Path::new("/usr/bin/sendmail").exists() {
        let (p, _) = compare(&php, &app, "POST", "/wp-login.php?action=lostpassword", &[("user_login", "admin")], &tc);
        assert!(p.body.contains("de.wordpress.org/passwort"), "translated failure page");
    }
    // The reset e-mail itself, in the user's (site) locale.
    let out = wp_php_env(
        &php.db,
        "$m = array(); add_filter('pre_wp_mail', function($r, $a) use (&$m) { $m[] = $a; return true; }, 10, 2); retrieve_password('admin'); echo wp_json_encode($m);",
        &[("RF_LANG_DIR", &lang_dir)],
    );
    let pm: rf_core::Value = serde_json::from_str(out.trim()).expect("json");
    let sent: std::sync::Arc<parking_lot::Mutex<Vec<rf_login::mail::OutgoingMail>>> = Default::default();
    let s2 = sent.clone();
    let ld = lang_dir.clone();
    let app2 = build_app_pre(
        "rf_test_rf_login_de2_rs",
        move |b| {
            b.cfg.constants.insert("WP_LANG_DIR".into(), ld);
        },
        move |b| {
            b.registry::<rf_login::mail::MailTransport>().set(move |_, m| {
                s2.lock().push(m.clone());
                Ok(())
            });
        },
    );
    sql("rf_test_rf_login_de2_rs", "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('WPLANG', 'de_DE', 'auto') ON DUPLICATE KEY UPDATE option_value = 'de_DE'");
    let ctx = cli_ctx(&app2);
    rf_login::user::retrieve_password(&ctx, "admin").unwrap().unwrap();
    let r = sent.lock()[0].clone();
    assert_eq!(pm[0]["subject"].as_str().unwrap(), r.subject);
    assert!(r.subject.contains("Passwort zur\u{fc}cksetzen"));
    let key = |s: &str| regex::Regex::new(r"key=[^&]+").unwrap().replace(s, "key=K").into_owned();
    assert_eq!(key(pm[0]["message"].as_str().unwrap()), key(&r.body));
    assert!(r.body.starts_with("Jemand m\u{f6}chte"));
    let _ = std::fs::remove_dir_all(&dir);
}
