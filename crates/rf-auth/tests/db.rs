//! Database-backed tests against a fresh copy of the `wp_ref` reference install
//! (admin/admin, siteurl http://127.0.0.1:8081). Expected values come from wp-php.
//! Tests skip (pass) when the dev MySQL server is unreachable.

use rf_auth::app_passwords::ApplicationPasswords;
use rf_auth::authenticate::{Credentials, wp_authenticate, wp_logout, wp_signon};
use rf_auth::cookies::{generate_auth_cookie_for, wp_validate_auth_cookie};
use rf_auth::die::{DieArgs, wp_die_response};
use rf_auth::nonces::{
    check_admin_referer, wp_create_nonce, wp_get_referer, wp_nonce_ays, wp_verify_nonce,
};
use rf_auth::reset::{Mailer, check_password_reset_key, retrieve_password};
use rf_auth::sessions::SessionTokens;
use rf_auth::users::{get_user_by, get_user_meta_single};
use rf_auth::*;
use rf_core::{App, Ctx, Request, RfError, Value, WpError, json};
use std::sync::{Arc, Mutex};

const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG";
const COOKIEHASH: &str = "868d72495b7d63175cfbaed4ef4dd9ea"; // md5("http://127.0.0.1:8081")

fn db_available() -> bool {
    let cfg = rf_core::testing::test_config(rf_core::testing::REFERENCE_DB);
    rf_core::Db::connect(&cfg)
        .and_then(|db| db.get_var("SELECT 1", ()))
        .is_ok()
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
    r.headers.insert("user-agent".into(), "UA/1.0".into());
    r
}

fn set_cookies(ctx: &Ctx) -> Vec<String> {
    ctx.out
        .borrow()
        .headers
        .iter()
        .filter(|(n, _)| n == "Set-Cookie")
        .map(|(_, v)| v.clone())
        .collect()
}

#[test]
fn cookie_constants_for_reference_site() {
    let Some(app) = app("rf_test_auth_constants", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app, req("/"));
    let cc = cookie_constants(&ctx);
    // wp-php (on the 8082 install the same layout with its own hash)
    assert_eq!(cc.cookiehash, COOKIEHASH);
    assert_eq!(cc.auth_cookie, format!("wordpress_{COOKIEHASH}"));
    assert_eq!(cc.secure_auth_cookie, format!("wordpress_sec_{COOKIEHASH}"));
    assert_eq!(
        cc.logged_in_cookie,
        format!("wordpress_logged_in_{COOKIEHASH}")
    );
    assert_eq!(cc.user_cookie, format!("wordpressuser_{COOKIEHASH}"));
    assert_eq!(cc.pass_cookie, format!("wordpresspass_{COOKIEHASH}"));
    assert_eq!(cc.test_cookie, "wordpress_test_cookie");
    assert_eq!(cc.cookiepath, "/");
    assert_eq!(cc.sitecookiepath, "/");
    assert_eq!(cc.admin_cookie_path, "/wp-admin");
    assert_eq!(cc.plugins_cookie_path, "/wp-content/plugins");
    assert_eq!(cc.cookie_domain, "");
}

#[test]
fn authenticate_admin() {
    let Some(app) = app("rf_test_auth_authenticate", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app, req("/wp-login.php"));
    let u = wp_authenticate(&ctx, "admin", "admin").expect("admin/admin");
    assert_eq!(u.id, 1);
    assert_eq!(
        wp_authenticate(&ctx, "<b>ad</b>min", "admin").unwrap().id,
        1
    );
    assert_eq!(
        wp_authenticate(&ctx, "admin@example.com", " admin ")
            .unwrap()
            .id,
        1
    );

    let codes = |e: &WpError| e.errors.clone();
    // Exact messages captured from wp-php (site URL differs: 8081 here).
    let e = wp_authenticate(&ctx, "admin", "wrong").unwrap_err();
    assert_eq!(
        codes(&e)["incorrect_password"][0],
        "<strong>Error:</strong> The password you entered for the username <strong>admin</strong> is incorrect. <a href=\"http://127.0.0.1:8081/wp-login.php?action=lostpassword\">Lost your password?</a>"
    );
    let e = wp_authenticate(&ctx, "admin@example.com", "wrong").unwrap_err();
    assert_eq!(
        codes(&e)["incorrect_password"][0],
        "<strong>Error:</strong> The password you entered for the email address <strong>admin@example.com</strong> is incorrect. <a href=\"http://127.0.0.1:8081/wp-login.php?action=lostpassword\">Lost your password?</a>"
    );
    let e = wp_authenticate(&ctx, "nobody", "wrong").unwrap_err();
    assert_eq!(
        codes(&e)["invalid_username"][0],
        "<strong>Error:</strong> The username <strong>nobody</strong> is not registered on this site. If you are unsure of your username, try your email address instead."
    );
    let e = wp_authenticate(&ctx, "nobody@example.com", "wrong").unwrap_err();
    assert_eq!(
        codes(&e)["invalid_email"][0],
        "Unknown email address. Check again or try your username."
    );
    let e = wp_authenticate(&ctx, "", "").unwrap_err();
    assert_eq!(
        e.get_error_codes(),
        vec!["empty_username", "empty_password"]
    );
    assert_eq!(
        e.get_error_message_for("empty_username"),
        "<strong>Error:</strong> The username field is empty."
    );
    let e = wp_authenticate(&ctx, "admin", "").unwrap_err();
    assert_eq!(e.get_error_codes(), vec!["empty_password"]);
}

#[test]
fn signon_sets_cookies_and_authenticates_next_request() {
    let Some(app) = app("rf_test_auth_signon", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/wp-login.php"));
    let creds = Credentials {
        user_login: "admin".into(),
        user_password: "admin".into(),
        remember: true,
    };
    let user = wp_signon(&ctx, Some(creds), None).unwrap().unwrap();
    assert_eq!(user.id, 1);
    let cookies = set_cookies(&ctx);
    assert_eq!(cookies.len(), 3, "{cookies:?}");
    assert!(cookies[0].starts_with(&format!("wordpress_{COOKIEHASH}=admin%7C")));
    assert!(cookies[0].contains("; path=/wp-content/plugins; HttpOnly"));
    assert!(cookies[1].contains("; path=/wp-admin; HttpOnly"));
    assert!(cookies[2].starts_with(&format!("wordpress_logged_in_{COOKIEHASH}=admin%7C")));
    assert!(cookies[2].contains("; path=/; HttpOnly"));
    // remember me: expiration 14 days, browser expiry +12h
    let max_age = 14 * 86400 + 12 * 3600;
    assert!(
        cookies[0].contains(&format!("Max-Age={max_age}")),
        "{}",
        cookies[0]
    );

    // the session was stored like WP_User_Meta_Session_Tokens does
    let sessions = get_user_meta_single(&ctx, 1, "session_tokens")
        .unwrap()
        .unwrap();
    let (verifier, session) = sessions.as_object().unwrap().iter().next().unwrap();
    assert_eq!(verifier.len(), 64);
    assert_eq!(
        session.as_object().unwrap().keys().collect::<Vec<_>>(),
        vec!["expiration", "ip", "ua", "login"]
    );
    assert_eq!(session["ip"], json!("10.1.2.3"));
    assert_eq!(session["ua"], json!("UA/1.0"));
    assert_eq!(session["expiration"], json!(ctx.time() + 14 * 86400));

    let value = |c: &str| -> String {
        let v = c.split(';').next().unwrap();
        rf_core::util::rawurldecode(v.split_once('=').unwrap().1)
    };
    let auth = value(&cookies[0]);
    let logged_in = value(&cookies[2]);

    // Front end: the logged-in cookie authenticates.
    let mut r = req("/");
    r.cookies.insert(
        format!("wordpress_logged_in_{COOKIEHASH}"),
        logged_in.clone(),
    );
    let front = Ctx::new(app.clone(), r);
    assert_eq!(front.current_user_id(), 1);
    // The nonce for this session verifies in the same session.
    let n = wp_create_nonce(&front, "my-action");
    assert_eq!(wp_verify_nonce(&front, &n, "my-action"), Some(1));

    // Admin: the logged-in cookie alone is not enough; the auth cookie is.
    let mut r = req("/wp-admin/index.php");
    r.cookies.insert(
        format!("wordpress_logged_in_{COOKIEHASH}"),
        logged_in.clone(),
    );
    assert_eq!(Ctx::new(app.clone(), r).current_user_id(), 0);
    let mut r = req("/wp-admin/index.php");
    r.cookies
        .insert(format!("wordpress_{COOKIEHASH}"), auth.clone());
    assert_eq!(Ctx::new(app.clone(), r).current_user_id(), 1);
    // admin-ajax.php is not blog admin: the logged-in cookie works there.
    let mut r = req("/wp-admin/admin-ajax.php");
    r.cookies.insert(
        format!("wordpress_logged_in_{COOKIEHASH}"),
        logged_in.clone(),
    );
    assert_eq!(Ctx::new(app.clone(), r).current_user_id(), 1);

    // Tampered cookie fails.
    let mut r = req("/");
    r.cookies.insert(
        format!("wordpress_logged_in_{COOKIEHASH}"),
        logged_in.replace("|admin", "|x").replacen('a', "b", 1),
    );
    assert_eq!(Ctx::new(app.clone(), r).current_user_id(), 0);

    // Logout destroys the session: the same cookie no longer authenticates.
    let mut r = req("/wp-login.php?action=logout");
    r.cookies.insert(
        format!("wordpress_logged_in_{COOKIEHASH}"),
        logged_in.clone(),
    );
    let out = Ctx::new(app.clone(), r);
    assert_eq!(out.current_user_id(), 1);
    wp_logout(&out).unwrap();
    assert_eq!(out.current_user_id(), 0);
    let cleared = set_cookies(&out);
    assert_eq!(cleared.len(), 17);
    assert!(cleared[0].starts_with(&format!("wordpress_{COOKIEHASH}=%20; expires=")));
    assert!(cleared.iter().any(|c| c.starts_with("wp-settings-1=%20")));
    assert!(
        cleared
            .iter()
            .any(|c| c.starts_with(&format!("wp-postpass_{COOKIEHASH}=%20")))
    );
    let mut r = req("/");
    r.cookies
        .insert(format!("wordpress_logged_in_{COOKIEHASH}"), logged_in);
    assert_eq!(Ctx::new(app, r).current_user_id(), 0);
}

#[test]
fn validates_php_generated_cookie() {
    let Some(app) = app("rf_test_auth_phpcookie", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/"));
    // Store a session for the token (what WP_Session_Tokens::update() does).
    SessionTokens::get_instance(&ctx, 1)
        .update(&ctx, TOKEN, json!({"expiration": 1893456000}))
        .unwrap();
    // Cookies produced by wp-php's wp_generate_auth_cookie(1, 1893456000, scheme, TOKEN).
    let auth = "admin|1893456000|abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG|81e23985340990e1c71e31aa452e5b8f3df73175ba3ff84304b17396efcac1bd";
    let logged_in = "admin|1893456000|abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG|6c9a6cfd428e8018eb6510438f07c57c50a6f94f39db9970286c1cc1f1b8fd6f";
    assert_eq!(
        wp_validate_auth_cookie(&ctx, auth, "auth").unwrap(),
        Some(1)
    );
    assert_eq!(
        wp_validate_auth_cookie(&ctx, logged_in, "logged_in").unwrap(),
        Some(1)
    );
    assert_eq!(
        wp_validate_auth_cookie(&ctx, auth, "logged_in").unwrap(),
        None
    );
    let user = get_user_by(&ctx, "login", "admin").unwrap().unwrap();
    assert_eq!(
        generate_auth_cookie_for(&ctx, &user, 1893456000, "auth", TOKEN),
        auth
    );
    assert_eq!(
        wp_generate_auth_cookie(&ctx, 1, 1893456000, "logged_in", TOKEN).unwrap(),
        logged_in
    );
    // Expired cookie
    let expired = generate_auth_cookie_for(&ctx, &user, ctx.time() - 10, "auth", TOKEN);
    assert_eq!(
        wp_validate_auth_cookie(&ctx, &expired, "auth").unwrap(),
        None
    );
    // Destroyed session
    SessionTokens::get_instance(&ctx, 1)
        .destroy(&ctx, TOKEN)
        .unwrap();
    assert_eq!(wp_validate_auth_cookie(&ctx, auth, "auth").unwrap(), None);
    assert!(
        get_user_meta_single(&ctx, 1, "session_tokens")
            .unwrap()
            .is_none()
    );
}

#[test]
fn session_tokens_format_and_lifecycle() {
    let Some(app) = app("rf_test_auth_sessions", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app, req("/"));
    let m = SessionTokens::get_instance(&ctx, 1);
    let t1 = m.create(&ctx, 1893456000).unwrap();
    assert_eq!(t1.len(), 43);
    let raw = ctx
        .db()
        .get_var(
            "SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = 'session_tokens'",
            (),
        )
        .unwrap()
        .unwrap();
    // Same layout as wp-php's WP_Session_Tokens::create().
    let expected = format!(
        "a:1:{{s:64:\"{}\";a:4:{{s:10:\"expiration\";i:1893456000;s:2:\"ip\";s:8:\"10.1.2.3\";s:2:\"ua\";s:6:\"UA/1.0\";s:5:\"login\";i:{};}}}}",
        SessionTokens::hash_token(&t1),
        ctx.time()
    );
    assert_eq!(raw, expected);
    let t2 = m.create(&ctx, 1893456000).unwrap();
    let t3 = m.create(&ctx, 1893456000).unwrap();
    assert_eq!(m.get_all(&ctx).unwrap().len(), 3);
    assert!(m.verify(&ctx, &t2).unwrap());
    m.destroy(&ctx, &t2).unwrap();
    assert!(!m.verify(&ctx, &t2).unwrap());
    m.destroy_others(&ctx, &t3).unwrap();
    assert_eq!(m.get_all(&ctx).unwrap().len(), 1);
    assert!(m.verify(&ctx, &t3).unwrap());
    // expired sessions are filtered out (and dropped on the next write)
    m.update(&ctx, "old", json!({"expiration": ctx.time() - 1}))
        .unwrap();
    assert!(!m.verify(&ctx, "old").unwrap());
    m.destroy_all(&ctx).unwrap();
    assert!(m.get_all(&ctx).unwrap().is_empty());
    SessionTokens::destroy_all_for_all_users(&ctx).unwrap();
}

#[test]
fn application_passwords_flow() {
    let Some(app) = app("rf_test_auth_apppw", |b| {
        b.hooks.add_filter(
            "wp_is_application_passwords_available",
            "test",
            10,
            |_, _, _| json!(true),
        );
    }) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/"));
    assert!(!ApplicationPasswords::is_in_use(&ctx));
    let (pw, item) = ApplicationPasswords::create_new_application_password(
        &ctx,
        1,
        &json!({"name": " My <b>App</b>\n x ", "app_id": "abc"}),
    )
    .unwrap()
    .unwrap();
    assert_eq!(pw.len(), 24);
    assert_eq!(item["name"], json!("My App x"));
    assert_eq!(item["app_id"], json!("abc"));
    assert_eq!(item["password"], json!(wp_fast_hash(&pw)));
    assert!(ApplicationPasswords::is_in_use(&ctx));
    let raw = ctx
        .db()
        .get_var("SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = '_application_passwords'", ())
        .unwrap()
        .unwrap();
    let expected = format!(
        "a:1:{{i:0;a:7:{{s:4:\"uuid\";s:36:\"{}\";s:6:\"app_id\";s:3:\"abc\";s:4:\"name\";s:8:\"My App x\";s:8:\"password\";s:49:\"{}\";s:7:\"created\";i:{};s:9:\"last_used\";N;s:7:\"last_ip\";N;}}}}",
        item["uuid"].as_str().unwrap(),
        wp_fast_hash(&pw),
        ctx.time()
    );
    assert_eq!(raw, expected);
    let err =
        ApplicationPasswords::create_new_application_password(&ctx, 1, &json!({"name": "<b></b>"}))
            .unwrap()
            .unwrap_err();
    assert_eq!(err.get_error_code(), "application_password_empty_name");

    // Basic auth on a REST request authenticates (chunked password works too). REST_REQUEST
    // is set by the REST server (never guessed from the URL).
    let mut r = req("/wp-json/wp/v2/users/me");
    let basic = base64_encode(&format!(
        "admin:{}",
        ApplicationPasswords::chunk_password(&pw)
    ));
    r.headers
        .insert("authorization".into(), format!("Basic {basic}"));
    let rest = Ctx::new(app.clone(), r.clone());
    assert_eq!(rest.current_user_id(), 0, "REST_REQUEST not defined yet (e.g. during init)");
    let rest = Ctx::new(app.clone(), r);
    rest.env_mut().rest_request = true;
    assert_eq!(rest.current_user_id(), 1);
    let used = ApplicationPasswords::get_user_application_password(
        &rest,
        1,
        item["uuid"].as_str().unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(used["last_ip"], json!("10.1.2.3"));
    // Not on front-end requests.
    let mut r = req("/");
    r.headers
        .insert("authorization".into(), format!("Basic {basic}"));
    assert_eq!(Ctx::new(app.clone(), r).current_user_id(), 0);
    // Wrong password
    let mut r = req("/wp-json/wp/v2/users/me");
    r.headers.insert(
        "authorization".into(),
        format!("Basic {}", base64_encode("admin:nope")),
    );
    let c = Ctx::new(app.clone(), r);
    c.env_mut().rest_request = true;
    let v = rf_auth::authenticate::wp_authenticate_application_password(
        &c,
        Value::Null,
        "admin",
        "nope",
    );
    assert_eq!(
        rf_auth::users::wp_error_from_value(&v)
            .unwrap()
            .get_error_code(),
        "incorrect_password"
    );
    assert_eq!(c.current_user_id(), 0);

    // update / delete keep PHP array semantics
    ApplicationPasswords::create_new_application_password(&ctx, 1, &json!({"name": "Second"}))
        .unwrap()
        .unwrap();
    ApplicationPasswords::update_application_password(
        &ctx,
        1,
        item["uuid"].as_str().unwrap(),
        &json!({"name": "Renamed"}),
    )
    .unwrap()
    .unwrap();
    assert!(ApplicationPasswords::application_name_exists_for_user(&ctx, 1, "renamed").unwrap());
    ApplicationPasswords::delete_application_password(&ctx, 1, item["uuid"].as_str().unwrap())
        .unwrap()
        .unwrap();
    let raw = ctx
        .db()
        .get_var("SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = '_application_passwords'", ())
        .unwrap()
        .unwrap();
    assert!(raw.starts_with("a:1:{i:1;a:7:{"), "{raw}");
    assert_eq!(
        ApplicationPasswords::delete_all_application_passwords(&ctx, 1)
            .unwrap()
            .unwrap(),
        1
    );
    let raw = ctx
        .db()
        .get_var("SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = '_application_passwords'", ())
        .unwrap()
        .unwrap();
    assert_eq!(raw, "a:0:{}");
}

fn base64_encode(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s)
}

#[test]
fn password_reset_flow() {
    let sent: Arc<Mutex<Vec<MailMessage>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = sent.clone();
    let Some(app) = app("rf_test_auth_reset", move |b| {
        b.registry::<Mailer>().set(move |_, m| {
            sink.lock().unwrap().push(m.clone());
            true
        });
    }) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/wp-login.php?action=lostpassword"));
    retrieve_password(&ctx, "admin").unwrap().unwrap();
    let mail = sent.lock().unwrap()[0].clone();
    assert_eq!(mail.to, "admin@example.com");
    assert_eq!(mail.subject, "[RustFolio Reference] Password Reset");
    let key_start = mail.message.find("&key=").unwrap() + 5;
    let key = &mail.message[key_start..key_start + 20];
    // wp-php message (site URL 8082 there; key/IP substituted)
    let expected = format!(
        "Someone has requested a password reset for the following account:\r\n\r\nSite Name: RustFolio Reference\r\n\r\nUsername: admin\r\n\r\nIf this was a mistake, ignore this email and nothing will happen.\r\n\r\nTo reset your password, visit the following address:\r\n\r\nhttp://127.0.0.1:8081/wp-login.php?login=admin&key={key}&action=rp&wp_lang=en_US\r\n\r\nThis password reset request originated from the IP address 10.1.2.3.\r\n"
    );
    assert_eq!(mail.message, expected);
    let stored = get_user_by(&ctx, "id", "1")
        .unwrap()
        .unwrap()
        .user_activation_key;
    assert_eq!(stored, format!("{}:{}", ctx.time(), wp_fast_hash(key)));

    let u = check_password_reset_key(&ctx, key, "admin")
        .unwrap()
        .unwrap();
    assert_eq!(u.id, 1);
    assert_eq!(
        check_password_reset_key(&ctx, "wrongkeywrongkey1234", "admin")
            .unwrap()
            .unwrap_err()
            .get_error_code(),
        "invalid_key"
    );
    assert_eq!(
        check_password_reset_key(&ctx, key, "nobody")
            .unwrap()
            .unwrap_err()
            .get_error_code(),
        "invalid_key"
    );
    assert_eq!(
        check_password_reset_key(&ctx, "", "admin")
            .unwrap()
            .unwrap_err()
            .get_error_message(),
        "Invalid key."
    );
    let mut later = Ctx::new(app.clone(), req("/"));
    later.request_time = ctx.time() + 86400 + 1;
    assert_eq!(
        check_password_reset_key(&later, key, "admin")
            .unwrap()
            .unwrap_err()
            .get_error_code(),
        "expired_key"
    );

    // errors
    let e = retrieve_password(&ctx, "nobody@example.com")
        .unwrap()
        .unwrap_err();
    assert_eq!(
        e.errors["invalid_email"][0],
        "<strong>Error:</strong> There is no account with that username or email address."
    );
    let e = retrieve_password(&ctx, "nobody").unwrap().unwrap_err();
    assert_eq!(
        e.errors["invalidcombo"][0],
        "<strong>Error:</strong> There is no account with that username or email address."
    );
    let e = retrieve_password(&ctx, "").unwrap().unwrap_err();
    assert_eq!(
        e.errors["empty_username"][0],
        "<strong>Error:</strong> Please enter a username or email address."
    );

    // reset_password: new password works, activation key cleared, rehash-free $wp$ hash.
    rf_auth::reset::reset_password(&ctx, &u, "n3w-pass").unwrap();
    let u2 = get_user_by(&ctx, "id", "1").unwrap().unwrap();
    assert!(u2.user_pass.starts_with("$wp$2y$10$"));
    assert_eq!(u2.user_activation_key, "");
    assert!(wp_authenticate(&ctx, "admin", "n3w-pass").is_ok());
    assert_eq!(
        get_user_meta_single(&ctx, 1, "default_password_nag").unwrap(),
        Some(json!(""))
    );
}

#[test]
fn legacy_hash_is_rehashed_on_login() {
    let Some(app) = app("rf_test_auth_rehash", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app, req("/"));
    // phpass hash of "secret" (wp-php)
    ctx.db()
        .query(
            "UPDATE wp_users SET user_pass = '$P$BYFjHVtrpzvXB4iuhDifAOudZWkWfa0' WHERE ID = 1",
            (),
        )
        .unwrap();
    let u = wp_authenticate(&ctx, "admin", "secret").unwrap();
    assert_eq!(u.id, 1);
    let pass = ctx
        .db()
        .get_var("SELECT user_pass FROM wp_users WHERE ID = 1", ())
        .unwrap()
        .unwrap();
    assert!(pass.starts_with("$wp$2y$10$"), "{pass}");
    assert!(wp_check_password(&ctx, "secret", &pass, Some(1)));
}

#[test]
fn wp_die_html_matches_reference() {
    let Some(app) = app("rf_test_auth_die", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/"));
    let r = wp_die_response(&ctx, "Hello <b>x</b>", "", DieArgs::default());
    assert_eq!(r.status, 500);
    assert_eq!(r.header("Content-Type"), Some("text/html; charset=UTF-8"));
    assert_eq!(r.header("Expires"), Some("Wed, 11 Jan 1984 05:00:00 GMT"));
    assert_eq!(r.body_str(), include_str!("fixtures/die1.html"));

    let ctx = Ctx::new(app.clone(), req("/"));
    let mut e = WpError::with_data("c1", "First msg", json!({"status": 404, "title": "T1"}));
    e.add("c2", "Second", None);
    e.add("c1", "Third", None);
    let args = DieArgs {
        text_direction: Some("rtl".into()),
        ..DieArgs::default()
    }
    .with_back_link()
    .with_link("http://x.com/a b?c=1&d=2", "Go");
    let r = wp_die_response(&ctx, e, "", args);
    assert_eq!(r.status, 404);
    assert_eq!(r.body_str(), include_str!("fixtures/die2.html"));

    // wp_nonce_ays() with a referer (wp-php output, host adjusted to this install)
    let mut rq = req("/wp-admin/post.php");
    rq.headers.insert(
        "referer".into(),
        "http://127.0.0.1:8081/wp-admin/edit.php?updated=1&x=2".into(),
    );
    let ctx = Ctx::new(app.clone(), rq);
    let RfError::Halt(r) = wp_nonce_ays(&ctx, "x") else {
        panic!()
    };
    assert_eq!(r.status, 403);
    let body = r.body_str();
    assert!(body.contains("\t<title>An error occurred.</title>\n"));
    assert!(body.ends_with(
        "\t<div class=\"wp-die-message\">The link you followed has expired.</p><p><a href=\"http://127.0.0.1:8081/wp-admin/edit.php?x=2\">Please try again.</a></div></body>\n</html>\n\t"
    ));
    assert_eq!(
        wp_get_referer(&ctx).as_deref(),
        Some("http://127.0.0.1:8081/wp-admin/edit.php?updated=1&x=2")
    );

    // check_admin_referer without a nonce dies with the same page
    match check_admin_referer(&ctx, "update-post", "_wpnonce") {
        Err(RfError::Halt(r)) => assert_eq!(r.status, 403),
        other => panic!("{other:?}"),
    }

    // additional_errors list
    let ctx = Ctx::new(app.clone(), req("/"));
    let args = DieArgs {
        response: Some(404),
        additional_errors: vec![json!({"code": "a", "message": "extra"})],
        ..DieArgs::default()
    };
    let r = wp_die_response(&ctx, "<p>x</p>", "My Title", args);
    assert!(r.body_str().ends_with("\t<div class=\"wp-die-message\"><ul>\n\t\t<li><p>x</p></li>\n\t\t<li>extra</li>\n\t</ul></div></body>\n</html>\n\t"));

    // external referers are rejected
    let mut rq = req("/");
    rq.headers
        .insert("referer".into(), "http://evil.com/x".into());
    assert_eq!(wp_get_referer(&Ctx::new(app, rq)), None);
}

#[test]
fn signon_failure_and_cookie_authenticate() {
    let Some(app) = app("rf_test_auth_signon_fail", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/wp-login.php"));
    let failed = Arc::new(Mutex::new(Vec::new()));
    let f2 = failed.clone();
    rf_core::hooks::add_action(&ctx, "wp_login_failed", "t", 10, move |_, a| {
        f2.lock().unwrap().push(a[0].clone());
    });
    let creds = Credentials {
        user_login: "admin".into(),
        user_password: "bad".into(),
        remember: false,
    };
    let e = wp_signon(&ctx, Some(creds), None).unwrap().unwrap_err();
    assert_eq!(e.get_error_code(), "incorrect_password");
    assert_eq!(failed.lock().unwrap().as_slice(), &[json!("admin")]);
    assert!(set_cookies(&ctx).is_empty());

    // Empty credentials with a stale auth cookie → expired_session.
    let mut r = req("/wp-login.php");
    r.method = "POST".into();
    r.cookies
        .insert(format!("wordpress_{COOKIEHASH}"), "admin|1|x|y".into());
    let ctx = Ctx::new(app.clone(), r);
    let e = wp_signon(&ctx, None, None).unwrap().unwrap_err();
    assert!(
        e.get_error_codes().contains(&"expired_session"),
        "{:?}",
        e.get_error_codes()
    );

    // POST login form, not remembered: session cookies (no expires)
    let mut r = req("/wp-login.php");
    r.method = "POST".into();
    r.post = json!({"log": "admin", "pwd": "admin"});
    let ctx = Ctx::new(app, r);
    let u = wp_signon(&ctx, None, None).unwrap().unwrap();
    assert_eq!(u.id, 1);
    let cookies = set_cookies(&ctx);
    assert!(
        cookies.iter().all(|c| !c.contains("expires=")),
        "{cookies:?}"
    );
    let sessions = get_user_meta_single(&ctx, 1, "session_tokens")
        .unwrap()
        .unwrap();
    let s = sessions.as_object().unwrap().values().next().unwrap();
    assert_eq!(s["expiration"], json!(ctx.time() + 2 * 86400));
}

#[test]
fn salt_fallback_to_options() {
    if !db_available() {
        return;
    }
    let mut b = rf_core::testing::test_builder("rf_test_auth_salt");
    b.cfg.constants.shift_remove("AUTH_KEY");
    b.cfg
        .constants
        .insert("AUTH_SALT".into(), "put your unique phrase here".into());
    b.cfg.constants.insert("NONCE_KEY".into(), "dup".into());
    b.cfg.constants.insert("NONCE_SALT".into(), "dup".into());
    rf_auth::register(&mut b);
    let app = b.build();
    let ctx = Ctx::new(app.clone(), req("/"));
    let s = wp_salt(&ctx, "auth");
    let key = rf_core::options::get_option_str(&ctx, "auth_key");
    let salt = rf_core::options::get_option_str(&ctx, "auth_salt");
    assert_eq!(key.len(), 64);
    assert_eq!(salt.len(), 64);
    assert_eq!(s, format!("{key}{salt}"));
    // duplicated constants fall back to options too
    let n = wp_salt(&ctx, "nonce");
    assert_eq!(
        n,
        format!(
            "{}{}",
            rf_core::options::get_option_str(&ctx, "nonce_key"),
            rf_core::options::get_option_str(&ctx, "nonce_salt")
        )
    );
    // stable across requests
    let ctx2 = Ctx::new(app.clone(), req("/"));
    assert_eq!(wp_salt(&ctx2, "auth"), s);
    // custom schemes: secret_key option + hmac-md5( scheme, key )
    let custom = wp_salt(&ctx2, "foo");
    let sk = rf_core::options::get_option_str(&ctx2, "secret_key");
    assert_eq!(sk.len(), 64);
    assert_eq!(
        custom,
        format!("{sk}{}", rf_auth::crypto::hmac_md5("foo", &sk))
    );
    // untouched constants still win
    assert_eq!(
        wp_salt(&ctx2, "logged_in"),
        "rp-dev-logged_in_keyrp-dev-logged_in_salt"
    );
}

#[test]
fn auth_redirect_to_login() {
    let Some(app) = app("rf_test_auth_redirect", |_| {}) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/wp-admin/"));
    match rf_auth::auth_redirect(&ctx) {
        Err(RfError::Halt(r)) => {
            let r = ctx.finalize(*r);
            assert_eq!(r.status, 302);
            assert_eq!(
                r.header("Location"),
                Some(
                    "http://127.0.0.1:8081/wp-login.php?redirect_to=http%3A%2F%2F127.0.0.1%3A8081%2Fwp-admin%2F&reauth=1"
                )
            );
            assert_eq!(r.header("X-Redirect-By"), Some("WordPress"));
            assert_eq!(
                r.header("Cache-Control"),
                Some("no-cache, must-revalidate, max-age=0, no-store, private")
            );
        }
        other => panic!("{other:?}"),
    }
    // with a valid auth cookie it passes
    let c = Ctx::new(app.clone(), req("/"));
    SessionTokens::get_instance(&c, 1)
        .update(&c, TOKEN, json!({"expiration": 1893456000}))
        .unwrap();
    let mut r = req("/wp-admin/");
    r.cookies.insert(
        format!("wordpress_{COOKIEHASH}"),
        "admin|1893456000|abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG|81e23985340990e1c71e31aa452e5b8f3df73175ba3ff84304b17396efcac1bd".into(),
    );
    let ctx = Ctx::new(app, r);
    assert!(rf_auth::auth_redirect(&ctx).is_ok());
    assert_eq!(ctx.current_user_id(), 1);
}

#[test]
fn reset_key_goes_through_user_updater() {
    let calls: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = calls.clone();
    let Some(app) = app("rf_test_auth_userupdater", move |b| {
        b.registry::<rf_auth::UserUpdater>().set(move |_, data| {
            sink.lock().unwrap().push(Value::Object(data.clone()));
            Ok(Err(WpError::new("db_update_error", "Could not update user in the database.")))
        });
    }) else {
        return;
    };
    let ctx = Ctx::new(app.clone(), req("/wp-login.php?action=lostpassword"));
    let u = get_user_by(&ctx, "login", "admin").unwrap().unwrap();
    let e = rf_auth::reset::get_password_reset_key(&ctx, Some(&u))
        .unwrap()
        .unwrap_err();
    assert_eq!(e.get_error_code(), "db_update_error");
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["ID"], json!(1));
    let key = calls[0]["user_activation_key"].as_str().unwrap();
    assert!(key.starts_with(&format!("{}:$generic$", ctx.time())));
    // The column was not written by rf-auth itself.
    assert_eq!(
        get_user_by(&ctx, "id", "1").unwrap().unwrap().user_activation_key,
        ""
    );
}
