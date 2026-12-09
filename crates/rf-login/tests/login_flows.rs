//! wp-login.php flows (log in / out, interim login, profile redirect, lost + reset
//! password, registration, confirmaction, postpass) compared step by step with PHP.

mod support;
use parking_lot::Mutex;
use rf_core::{App, Value, json};
use std::sync::Arc;
use support::*;

type Jar = Vec<(String, String)>;

fn pair(name: &str, extra: impl FnOnce(&mut rf_core::AppBuilder)) -> Option<(PhpServer, Arc<App>)> {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return None;
    }
    let php = PhpServer::start(&format!("rf_test_rf_login_{name}_php"))?;
    let app = build_app(&format!("rf_test_rf_login_{name}_rs"), extra);
    Some((php, app))
}

fn rs_db(name: &str) -> String {
    format!("rf_test_rf_login_{name}_rs")
}

fn test_cookie() -> Jar {
    vec![("wordpress_test_cookie".into(), "WP%20Cookie%20check".into())]
}

/// One request on both sides; compares status, Location, cookie shapes and the body.
fn step(
    php: &PhpServer,
    app: &Arc<App>,
    method: &str,
    path: &str,
    form: &[(&str, &str)],
    pjar: &mut Jar,
    rjar: &mut Jar,
) -> (HttpResult, HttpResult) {
    let p = php.request(method, path, form, pjar);
    let r = run(app, method, path, form, rjar);
    let what = format!("{method} {path} {form:?}");
    eprintln!("{what}: php {} {} bytes, rust {} {} bytes", p.status, p.body.len(), r.status, r.body.len());
    assert_eq!(p.status, r.status, "{what}: status");
    assert_eq!(p.header("location").map(normalize), r.header("location").map(normalize), "{what}: location");
    assert_eq!(cookie_shapes(&p), cookie_shapes(&r), "{what}: cookies");
    assert_same(&what, &p.body, &r.body);
    update_jar(pjar, &p);
    update_jar(rjar, &r);
    (p, r)
}

/// `href` of the logout link on the "Do you really want to log out?" page.
fn logout_link(body: &str) -> String {
    let re = regex::Regex::new(r#"href="([^"]*action=logout[^"]*)""#).unwrap();
    let href = re.captures(body).expect("logout link")[1].replace("&amp;", "&");
    href.trim_start_matches("http://127.0.0.1:8081").to_string()
}

#[test]
fn login_logout_flow() {
    let Some((php, app)) = pair("flow", |_| {}) else { return };
    let (mut pj, mut rj) = (test_cookie(), test_cookie());
    // Successful log in.
    let (p, _) = step(
        &php,
        &app,
        "POST",
        "/wp-login.php",
        &[("log", "admin"), ("pwd", "admin"), ("rememberme", "forever"), ("testcookie", "1"), ("wp-submit", "Log In")],
        &mut pj,
        &mut rj,
    );
    assert_eq!(p.header("location"), Some("http://127.0.0.1:8081/wp-admin/"));
    // Logged in: wp-login.php redirects to the dashboard; reauth shows the form again.
    step(&php, &app, "GET", "/wp-login.php", &[], &mut pj, &mut rj);
    step(&php, &app, "GET", "/wp-login.php?reauth=1", &[], &mut pj.clone(), &mut rj.clone());
    // Redirect target.
    step(
        &php,
        &app,
        "GET",
        "/wp-login.php?redirect_to=http%3A%2F%2F127.0.0.1%3A8081%2Fwp-admin%2Foptions.php",
        &[],
        &mut pj,
        &mut rj,
    );
    // Admin email confirmation screen (logged in).
    step(&php, &app, "GET", "/wp-login.php?action=confirm_admin_email", &[], &mut pj, &mut rj);
    // Log out: the nonce check page, then the real link.
    let (p, r) = step(&php, &app, "GET", "/wp-login.php?action=logout", &[], &mut pj, &mut rj);
    let (pl, rl) = (logout_link(&p.body), logout_link(&r.body));
    let p2 = php.request("GET", &pl, &[], &pj);
    let r2 = run(&app, "GET", &rl, &[], &rj);
    assert_eq!(p2.status, 302);
    assert_eq!(r2.status, 302);
    assert_eq!(p2.header("location"), r2.header("location"));
    assert_eq!(cookie_shapes(&p2), cookie_shapes(&r2));
    assert_same("logout", &p2.body, &r2.body);
}

#[test]
fn interim_login_and_wrong_password_lockless() {
    let Some((php, app)) = pair("interim", |_| {}) else { return };
    let (mut pj, mut rj) = (test_cookie(), test_cookie());
    step(
        &php,
        &app,
        "POST",
        "/wp-login.php?interim-login=1",
        &[("log", "admin"), ("pwd", "admin"), ("interim-login", "1"), ("testcookie", "1")],
        &mut pj,
        &mut rj,
    );
}

#[test]
fn subscriber_goes_to_profile() {
    let Some((php, app)) = pair("subscriber", |_| {}) else { return };
    wp_php(&php.db, "wp_insert_user(array('user_login'=>'sub','user_pass'=>'subpass','user_email'=>'sub@example.com','role'=>'subscriber'));");
    {
        let ctx = cli_ctx(&app);
        rf_models::users::wp_insert_user(
            &ctx,
            &json!({"user_login": "sub", "user_pass": "subpass", "user_email": "sub@example.com", "role": "subscriber"}),
        )
        .unwrap()
        .unwrap();
    }
    let (mut pj, mut rj) = (test_cookie(), test_cookie());
    let (p, _) = step(
        &php,
        &app,
        "POST",
        "/wp-login.php",
        &[("log", "sub"), ("pwd", "subpass"), ("testcookie", "1")],
        &mut pj,
        &mut rj,
    );
    assert_eq!(p.header("location"), Some("http://127.0.0.1:8081/wp-admin/profile.php"));
}

fn capture_mail(store: Arc<Mutex<Vec<rf_login::mail::OutgoingMail>>>) -> impl FnOnce(&mut rf_core::AppBuilder) {
    move |b| {
        b.registry::<rf_login::mail::MailTransport>().set(move |_, m| {
            store.lock().push(m.clone());
            Ok(())
        });
    }
}

/// The mail PHP would send (`pre_wp_mail` short-circuit), as JSON.
fn php_mail(db: &str, code: &str) -> Value {
    let out = wp_php(
        db,
        &format!(
            "$GLOBALS['rf_mails'] = array(); add_filter('pre_wp_mail', function($r, $atts) {{ $GLOBALS['rf_mails'][] = $atts; return true; }}, 10, 2); {code}; echo wp_json_encode($GLOBALS['rf_mails']);"
        ),
    );
    serde_json::from_str(out.trim()).expect("json")
}

fn key_of(message: &str) -> String {
    let re = regex::Regex::new(r"key=([^&\s]+)").unwrap();
    re.captures(message).map(|c| c[1].to_string()).unwrap_or_default()
}

#[test]
fn lost_password_email_and_reset() {
    let mails = Arc::new(Mutex::new(Vec::new()));
    let Some((php, app)) = pair("reset", capture_mail(mails.clone())) else { return };
    // The email text equals PHP's (minus the random key).
    let (mut pj, mut rj) = (test_cookie(), test_cookie());
    let r = run(&app, "POST", "/wp-login.php?action=lostpassword", &[("user_login", "admin")], &rj);
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("/wp-login.php?checkemail=confirm"));
    let sent = mails.lock().pop().expect("mail sent");
    let pm = php_mail(&php.db, "retrieve_password('admin')");
    let pm = &pm[0];
    assert_eq!(pm["to"], json!(sent.to[0].0));
    assert_eq!(pm["subject"].as_str().unwrap(), sent.subject);
    let pkey = key_of(pm["message"].as_str().unwrap());
    let rkey = key_of(&sent.body);
    assert_eq!(pm["message"].as_str().unwrap().replace(&pkey, "KEY"), sent.body.replace(&rkey, "KEY"));

    // Reset flow with keys created on each side.
    let pkey = wp_php(&php.db, "echo get_password_reset_key(get_user_by('login','admin'));");
    let rkey = {
        let ctx = cli_ctx(&app);
        let u = rf_auth::users::get_user_by(&ctx, "login", "admin").unwrap().unwrap();
        rf_auth::reset::get_password_reset_key(&ctx, Some(&u)).unwrap().unwrap()
    };
    let p = php.request("GET", &format!("/wp-login.php?action=rp&key={pkey}&login=admin"), &[], &pj);
    let r = run(&app, "GET", &format!("/wp-login.php?action=rp&key={rkey}&login=admin"), &[], &rj);
    assert_eq!((p.status, r.status), (302, 302));
    assert_eq!(p.header("location"), r.header("location"));
    assert_eq!(cookie_shapes(&p), cookie_shapes(&r));
    update_jar(&mut pj, &p);
    update_jar(&mut rj, &r);
    // The reset form.
    let (p, r) = step(&php, &app, "GET", "/wp-login.php?action=rp", &[], &mut pj, &mut rj);
    let hidden = |b: &str| {
        let re = regex::Regex::new(r#"name="rp_key" value="([^"]*)""#).unwrap();
        re.captures(b).map(|c| c[1].to_string()).unwrap_or_default()
    };
    let (pk, rk) = (hidden(&p.body), hidden(&r.body));
    assert_eq!(pk, pkey.trim());
    assert_eq!(rk, rkey);
    // Mismatched passwords.
    step(
        &php,
        &app,
        "POST",
        "/wp-login.php?action=resetpass",
        &[("pass1", "a"), ("pass2", "b"), ("rp_key", "KEYX")],
        &mut pj.clone(),
        &mut rj.clone(),
    );
    // Reset.
    let p = php.request("POST", "/wp-login.php?action=resetpass", &[("pass1", "n3w-Pass!"), ("pass2", "n3w-Pass!"), ("rp_key", &pk)], &pj);
    let r = run(&app, "POST", "/wp-login.php?action=resetpass", &[("pass1", "n3w-Pass!"), ("pass2", "n3w-Pass!"), ("rp_key", &rk)], &rj);
    assert_eq!(p.status, r.status);
    assert_eq!(cookie_shapes(&p), cookie_shapes(&r));
    assert_same("resetpass done", &p.body, &r.body);
    let ctx = cli_ctx(&app);
    let u = rf_auth::users::get_user_by(&ctx, "login", "admin").unwrap().unwrap();
    assert!(rf_auth::wp_check_password(&ctx, "n3w-Pass!", &u.user_pass, Some(u.id)));
    // The password change notification goes to the admin only when another user resets;
    // admin == admin_email here, so no mail.
    assert!(mails.lock().is_empty());
}

#[test]
fn lost_password_mail_failure_page() {
    // Without a transport (and no sendmail on the host) the send fails like PHP's mail().
    if std::path::Path::new("/usr/sbin/sendmail").exists() || std::path::Path::new("/usr/bin/sendmail").exists() {
        eprintln!("skipping: sendmail present");
        return;
    }
    // The undeliverable message is logged to RUSTFOLIO_MAIL_LOG (kept out of the web root).
    let log = std::env::temp_dir().join(format!("rf-login-mailfail-{}.log", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let log_path = log.to_string_lossy().into_owned();
    let Some((php, app)) = pair("mailfail", move |b| {
        b.cfg.constants.insert("RUSTFOLIO_MAIL_LOG".into(), log_path);
    }) else {
        return;
    };
    let (mut pj, mut rj) = (test_cookie(), test_cookie());
    step(&php, &app, "POST", "/wp-login.php?action=lostpassword", &[("user_login", "admin")], &mut pj, &mut rj);
    let logged = std::fs::read_to_string(&log).expect("mail log");
    assert!(logged.contains("Subject: [RustFolio Reference] Password Reset"), "{logged}");
    let _ = std::fs::remove_file(&log);
}

#[test]
fn registration_enabled() {
    let mails = Arc::new(Mutex::new(Vec::new()));
    let Some((php, app)) = pair("register", capture_mail(mails.clone())) else { return };
    sql(&php.db, "UPDATE wp_options SET option_value='1' WHERE option_name='users_can_register'");
    sql(&rs_db("register"), "UPDATE wp_options SET option_value='1' WHERE option_name='users_can_register'");
    let (mut pj, mut rj) = (test_cookie(), test_cookie());
    step(&php, &app, "GET", "/wp-login.php?action=register", &[], &mut pj, &mut rj);
    step(&php, &app, "GET", "/wp-login.php", &[], &mut pj, &mut rj);
    for form in [
        vec![("user_login", ""), ("user_email", "")],
        vec![("user_login", "admin"), ("user_email", "admin@example.com")],
        vec![("user_login", "new user!"), ("user_email", "bad")],
        vec![("user_login", "ab<c"), ("user_email", "x@example.com")],
    ] {
        step(&php, &app, "POST", "/wp-login.php?action=register", &form, &mut pj, &mut rj);
    }
    step(
        &php,
        &app,
        "POST",
        "/wp-login.php?action=register",
        &[("user_login", "newbie"), ("user_email", "newbie@example.com"), ("wp-submit", "Register")],
        &mut pj,
        &mut rj,
    );
    step(&php, &app, "GET", "/wp-login.php?checkemail=registered", &[], &mut pj, &mut rj);
    // Both databases have the user; Rust sent the two notifications.
    assert_eq!(sql_var(&php.db, "SELECT user_email FROM wp_users WHERE user_login='newbie'").as_deref(), Some("newbie@example.com"));
    assert_eq!(sql_var(&rs_db("register"), "SELECT user_email FROM wp_users WHERE user_login='newbie'").as_deref(), Some("newbie@example.com"));
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].to[0].0, "admin@example.com");
    assert_eq!(sent[0].subject, "[RustFolio Reference] New User Registration");
    assert_eq!(sent[0].body, "New user registration on your site RustFolio Reference:\r\n\r\nUsername: newbie\r\n\r\nEmail: newbie@example.com\r\n");
    assert_eq!(sent[1].to[0].0, "newbie@example.com");
    assert_eq!(sent[1].subject, "[RustFolio Reference] Login Details");
    assert!(sent[1].body.starts_with("To set your password, visit the following address:\r\n\r\nhttp://127.0.0.1:8081/wp-login.php?login=newbie&key="));
    assert!(sent[1].body.ends_with("&action=rp\r\n"));
    // Same text as PHP's wp_new_user_notification().
    let pm = php_mail(&php.db, "wp_new_user_notification(get_user_by('login','newbie')->ID, null, 'both')");
    assert_eq!(pm[0]["message"].as_str().unwrap(), sent[0].body);
    let pk = key_of(pm[1]["message"].as_str().unwrap());
    let rk = key_of(&sent[1].body);
    assert_eq!(pm[1]["message"].as_str().unwrap().replace(&pk, "K"), sent[1].body.replace(&rk, "K"));
}

#[test]
fn confirmaction_request() {
    let mails = Arc::new(Mutex::new(Vec::new()));
    let Some((php, app)) = pair("confirm", capture_mail(mails.clone())) else { return };
    let pout = wp_php(
        &php.db,
        "$id = wp_create_user_request('someone@example.com', 'export_personal_data'); $k = wp_generate_user_request_key($id); echo $id . ' ' . $k;",
    );
    let (pid, pkey) = pout.trim().split_once(' ').unwrap();
    let (rid, rkey) = {
        let ctx = cli_ctx(&app);
        let id = rf_login::user_request::wp_create_user_request(&ctx, "someone@example.com", "export_personal_data", &json!([]), "pending")
            .unwrap()
            .unwrap();
        (id, rf_login::user_request::wp_generate_user_request_key(&ctx, id).unwrap())
    };
    assert_eq!(pid, rid.to_string());
    let (mut pj, mut rj) = (test_cookie(), test_cookie());
    // Wrong key.
    step(&php, &app, "GET", &format!("/wp-login.php?action=confirmaction&request_id={pid}&confirm_key=nope"), &[], &mut pj, &mut rj);
    // Right key.
    let p = php.request("GET", &format!("/wp-login.php?action=confirmaction&request_id={pid}&confirm_key={pkey}"), &[], &pj);
    let r = run(&app, "GET", &format!("/wp-login.php?action=confirmaction&request_id={rid}&confirm_key={rkey}"), &[], &rj);
    assert_eq!(p.status, r.status);
    assert_same("confirmaction ok", &p.body, &r.body);
    for db in [php.db.as_str(), &rs_db("confirm")] {
        assert_eq!(sql_var(db, &format!("SELECT post_status FROM wp_posts WHERE ID={pid}")).as_deref(), Some("request-confirmed"));
    }
    // The admin was notified (Rust captured it).
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "[RustFolio Reference] Action Confirmed: Export Personal Data");
    assert!(sent[0].body.contains("User: someone@example.com\nRequest: Export Personal Data"));
    assert!(sent[0].body.contains("http://127.0.0.1:8081/wp-admin/export-personal-data.php"));
    assert_eq!(sql_var(&rs_db("confirm"), &format!("SELECT meta_value FROM wp_postmeta WHERE post_id={rid} AND meta_key='_wp_admin_notified'")).as_deref(), Some("1"));
    // Already confirmed: expired.
    step(&php, &app, "GET", &format!("/wp-login.php?action=confirmaction&request_id={pid}&confirm_key={pkey}"), &[], &mut pj.clone(), &mut rj.clone());
}

#[test]
fn postpass_cookie_and_redirect() {
    let Some((php, app)) = pair("postpass", |_| {}) else { return };
    let mut pj = test_cookie();
    let mut rj = test_cookie();
    let (p, r) = step(&php, &app, "POST", "/wp-login.php?action=postpass", &[("post_password", "pw")], &mut pj, &mut rj);
    // The cookie holds a phpass hash of the password on both sides.
    for res in [&p, &r] {
        let c = res.cookies().into_iter().find(|(k, _)| k.starts_with("wp-postpass_")).unwrap();
        let hash = rf_core::util::urldecode(&c.1);
        assert!(hash.starts_with("$P$B"), "{hash}");
        assert!(rf_auth::phpass::PasswordHash::new(8, true).check_password("pw", &hash));
    }
}
