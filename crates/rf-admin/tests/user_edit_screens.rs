//! Differential tests: profile.php, user-edit.php, user-new.php vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use std::sync::Arc;

fn compare(app: &Arc<rf_core::App>, db: &str, r: &Req, what: &str) -> Option<(Out, Out)> {
    let rs = rust(app, r);
    let ph = php(db, r)?;
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
    Some((rs, ph))
}

#[test]
fn profile_and_user_edit_screens() {
    let db = "rf_test_admin_profile";
    let Some(app) = app(db) else { return };
    let ids = seed_users(&app, 4);
    let cookies = login_cookies(&app, 1);
    compare(&app, db, &Req::get("wp-admin/profile.php", "", &cookies), "profile");
    compare(&app, db, &Req::get("wp-admin/profile.php", "updated=1", &cookies), "profile-updated");
    for (k, id) in ids.iter().enumerate() {
        compare(&app, db, &Req::get("wp-admin/user-edit.php", &format!("user_id={id}&wp_http_referer=%2Fwp-admin%2Fusers.php"), &cookies), &format!("user-edit-{k}"));
    }
    compare(&app, db, &Req::get("wp-admin/user-edit.php", "user_id=1", &cookies), "user-edit-self");
    compare(&app, db, &Req::get("wp-admin/user-edit.php", "user_id=999", &cookies), "user-edit-missing");
    // A subscriber: own profile, and someone else's.
    let sub = login_cookies(&app, ids[0]);
    compare(&app, db, &Req::get("wp-admin/profile.php", "", &sub), "profile-subscriber");
    compare(&app, db, &Req::get("wp-admin/user-edit.php", &format!("user_id={}", ids[1]), &sub), "user-edit-forbidden");
}

#[test]
fn user_new_screen() {
    let db = "rf_test_admin_usernew";
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, 1);
    compare(&app, db, &Req::get("wp-admin/user-new.php", "", &cookies), "user-new");
}

const USERS_Q: &str = "SELECT CONCAT_WS('|', ID, user_login, user_nicename, user_email, user_url, user_status, display_name) FROM wp_users ORDER BY ID";
const META_Q: &str = "SELECT CONCAT(user_id, ':', meta_key, '=', meta_value) FROM wp_usermeta WHERE meta_key NOT IN ('session_tokens') ORDER BY user_id, meta_key";

fn post(p: &Pair, script: &str, query: &str, body: &str, what: &str) {
    let referer = format!("http://127.0.0.1:8081/wp-admin/{script}");
    let r = Req::post(&format!("wp-admin/{script}"), query, body, &p.cookies).with_referer(&referer);
    let rs = rust(&p.rs, &r);
    let ph = php(&p.php_db, &r).unwrap();
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
    assert_eq!(sql_col(&p.rs, USERS_Q), sql_col(&p.ph, USERS_Q), "{what}: users");
    assert_eq!(sql_col(&p.rs, META_Q), sql_col(&p.ph, META_Q), "{what}: usermeta");
}

#[test]
fn profile_and_user_edit_updates() {
    let Some(p) = pair("rf_test_admin_userupd", 1) else { return };
    if !php_available() {
        return;
    }
    let ids = seed_users(&p.rs, 3);
    assert_eq!(ids, seed_users(&p.ph, 3));
    // Own profile: names, nickname, display name, URL, bio, colour scheme, toolbar.
    let n = nonce(&p.rs, &p.cookies, 1, "update-user_1");
    let body = format!(
        "_wpnonce={n}&_wp_http_referer=%2Fwp-admin%2Fprofile.php&from=profile&checkuser_id=1&admin_color=ocean&comment_shortcuts=true&admin_bar_front=1&locale=site-default&first_name=Ann&last_name=O%27Hara&nickname=annie&display_name=Ann+O%27Hara&email=admin%40example.com&url=example.org%2Fme&description=Hi+%3Cb%3Ethere%3C%2Fb%3E&pass1=&pass2=&action=update&user_id=1&submit=Update+Profile"
    );
    post(&p, "profile.php", "", &body, "profile-update");
    compare(&p.rs, &p.php_db, &Req::get("wp-admin/profile.php", "updated=1", &p.cookies), "profile-after-update");
    // Validation errors: empty nickname, mismatched passwords (an invalid own e-mail is
    // rf-login's `send_confirmation_on_profile_email()` business).
    let body = format!("_wpnonce={n}&from=profile&checkuser_id=1&nickname=&display_name=x&email=admin%40example.com&pass1=abc&pass2=abd&action=update&user_id=1");
    post(&p, "profile.php", "", &body, "profile-errors");
    // Someone else: role, e-mail, password.
    let uid = ids[1];
    let n = nonce(&p.rs, &p.cookies, 1, &format!("update-user_{uid}"));
    let body = format!(
        "_wpnonce={n}&wp_http_referer=%2Fwp-admin%2Fusers.php&role=editor&first_name=F&last_name=L&nickname=nick{uid}&display_name=F+L&email=changed{uid}%40example.org&url=&description=&action=update&user_id={uid}&submit=Update+User"
    );
    post(&p, "user-edit.php", &format!("user_id={uid}"), &body, "user-edit-update");
    compare(&p.rs, &p.php_db, &Req::get("wp-admin/user-edit.php", &format!("user_id={uid}&updated=1&wp_http_referer=%2Fwp-admin%2Fusers.php"), &p.cookies), "user-edit-after-update");
    // Duplicate e-mail.
    let body = format!("_wpnonce={n}&nickname=x&display_name=x&email=admin%40example.com&action=update&user_id={uid}");
    post(&p, "user-edit.php", &format!("user_id={uid}"), &body, "user-edit-dup-email");
    // Invalid e-mail, backslash in the password.
    let body = format!("_wpnonce={n}&nickname=x&display_name=x&email=nope&pass1=a%5Cb&pass2=a%5Cb&action=update&user_id={uid}");
    post(&p, "user-edit.php", &format!("user_id={uid}"), &body, "user-edit-bad-email");
    // Bad nonce.
    post(&p, "user-edit.php", &format!("user_id={uid}"), &format!("_wpnonce=bad&action=update&user_id={uid}"), "user-edit-bad-nonce");
}

#[test]
fn user_new_create() {
    let Some(p) = pair("rf_test_admin_usercreate", 1) else { return };
    if !php_available() {
        return;
    }
    let n = nonce(&p.rs, &p.cookies, 1, "create-user");
    let users_q = "SELECT CONCAT_WS('|', ID, user_login, user_nicename, user_email, user_url, display_name) FROM wp_users ORDER BY ID";
    let meta_q = "SELECT CONCAT(user_id, ':', meta_key, '=', meta_value) FROM wp_usermeta WHERE user_id > 1 ORDER BY user_id, meta_key";
    for (i, body) in [
        format!("action=createuser&_wpnonce_create-user={n}&user_login=newbie&email=newbie%40example.org&first_name=New&last_name=Bie&url=https%3A%2F%2Fnew.example&pass1=Str0ng%21Passw0rd%23&pass2=Str0ng%21Passw0rd%23&role=author&createuser=Add+User"),
        // Errors: existing login, bad e-mail, empty password.
        format!("action=createuser&_wpnonce_create-user={n}&user_login=admin&email=bad&pass1=&pass2=&role=subscriber&createuser=Add+User"),
        format!("action=createuser&_wpnonce_create-user={n}&user_login=&email=&role=subscriber&createuser=Add+User"),
    ]
    .iter()
    .enumerate()
    {
        let r = Req::post("wp-admin/user-new.php", "", body, &p.cookies).with_referer("http://127.0.0.1:8081/wp-admin/user-new.php");
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).unwrap();
        assert_eq!(rs.status, ph.status, "create {i}: status");
        assert_eq!(rs.redirect, ph.redirect, "create {i}: redirect");
        assert_same(&format!("user-new-{i}"), &normalize(&rs.body), &normalize(&ph.body));
        assert_eq!(sql_col(&p.rs, users_q), sql_col(&p.ph, users_q), "create {i}: users");
        assert_eq!(sql_col(&p.rs, meta_q), sql_col(&p.ph, meta_q), "create {i}: meta");
    }
}

#[test]
fn profile_application_passwords_table() {
    // `WP_ENVIRONMENT_TYPE=local` makes application passwords available over plain HTTP.
    let db = "rf_test_admin_apppw";
    let Some(app) = app_with(db, |b| {
        b.cfg.constants.insert("WP_ENVIRONMENT_TYPE".into(), "local".into());
    }) else {
        return;
    };
    let ids = seed_users(&app, 2);
    let cookies = login_cookies(&app, 1);
    let check = |q: &str, script: &str, what: &str| {
        let r = Req::get(script, q, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php_env(db, &r, &[("WP_ENVIRONMENT_TYPE", "local")]) else { return };
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
        assert!(rs.body.contains("tmpl-application-password-row"), "{what}: table");
    };
    check("", "wp-admin/profile.php", "profile-apppw-empty");
    // Two passwords for the admin (one used), one for another user.
    let ctx = ctx_as(&app, 1);
    use rf_auth::app_passwords::ApplicationPasswords as Ap;
    let (_, a) = Ap::create_new_application_password(&ctx, 1, &rf_core::json!({"name": "CLI <tool>"})).unwrap().unwrap();
    Ap::create_new_application_password(&ctx, 1, &rf_core::json!({"name": "Phone"})).unwrap().unwrap();
    Ap::create_new_application_password(&ctx, ids[0], &rf_core::json!({"name": "Other"})).unwrap().unwrap();
    let uuid = rf_core::php::to_php_string(&a["uuid"]);
    Ap::record_application_password_usage(&ctx, 1, &uuid).unwrap().unwrap();
    check("", "wp-admin/profile.php", "profile-apppw");
    check(&format!("user_id={}", ids[0]), "wp-admin/user-edit.php", "user-edit-apppw");
}

/// `authorize-application.php`: the request screen (valid and invalid requests), reject /
/// approve POSTs (the generated password is normalized), and the unavailable case.
#[test]
fn authorize_application_flow() {
    let db = "rf_test_admin_authapp";
    let Some(app) = app_with(db, |b| {
        b.cfg.constants.insert("WP_ENVIRONMENT_TYPE".into(), "local".into());
    }) else {
        return;
    };
    let cookies = login_cookies(&app, 1);
    let pw_norm = |s: &str| {
        let s = normalize(s);
        let s = regex::Regex::new(r#"value="(?:[A-Za-z0-9]{4} ){5}[A-Za-z0-9]{4}""#).unwrap().replace_all(&s, "value=\"PW\"").into_owned();
        regex::Regex::new(r"password=[A-Za-z0-9]{24}").unwrap().replace_all(&s, "password=PW").into_owned()
    };
    let check = |r: Req, env: &[(&str, &str)], what: &str| {
        let rs = rust(&app, &r);
        let Some(ph) = php_env(db, &r, env) else { return };
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_eq!(rs.redirect.as_deref().map(pw_norm), ph.redirect.as_deref().map(pw_norm), "{what}: redirect");
        assert_same(what, &pw_norm(&rs.body), &pw_norm(&ph.body));
    };
    let local = [("WP_ENVIRONMENT_TYPE", "local")];
    let s = "wp-admin/authorize-application.php";
    for (q, what) in [
        ("", "authapp-bare"),
        ("app_name=My+App&app_id=0b3f7a8e-1c2d-4e5f-8a9b-0c1d2e3f4a5b&success_url=https%3A%2F%2Fexample.org%2Fcb%3Fx%3D1", "authapp-success"),
        ("app_name=My+App&success_url=https%3A%2F%2Fexample.org%2Fcb&reject_url=https%3A%2F%2Fexample.org%2Fno", "authapp-reject-url"),
        ("app_name=Loop&success_url=http%3A%2F%2F127.0.0.1%3A9000%2Fcb", "authapp-loopback"),
        ("app_name=X&success_url=http%3A%2F%2Fexample.org%2Fcb", "authapp-insecure"),
        ("app_name=X&success_url=javascript%3Aalert(1)&reject_url=nourl", "authapp-bad-urls"),
        ("app_name=X&app_id=not-a-uuid", "authapp-bad-id"),
    ] {
        check(Req::get(s, q, &cookies), &local, what);
    }
    // Not a local environment over plain HTTP: application passwords are unavailable.
    let plain_db = "rf_test_admin_authapp_plain";
    let plain = common::app(plain_db).unwrap();
    let r = Req::get(s, "app_name=X&success_url=https%3A%2F%2Fexample.org%2Fcb", &login_cookies(&plain, 1));
    let rs = rust(&plain, &r);
    if let Some(ph) = php(plain_db, &r) {
        assert_eq!(rs.status, ph.status, "authapp-unavailable: status");
        assert_same("authapp-unavailable", &normalize(&rs.body), &normalize(&ph.body));
    }
    let n = nonce(&app, &cookies, 1, "authorize_application_password");
    let form = |extra: &str| format!("_wpnonce={n}&_wp_http_referer=%2Fwp-admin%2Fauthorize-application.php&action=authorize_application_password&app_id=&{extra}");
    for (body, what) in [
        (form("app_name=A&success_url=&reject_url=https%3A%2F%2Fexample.org%2Fno&reject=1"), "authapp-post-reject"),
        (form("app_name=A&success_url=&reject_url=&reject=1"), "authapp-post-reject-admin"),
        (form("app_name=Approved&success_url=&reject_url=&approve=1"), "authapp-post-approve"),
        (form("app_name=Approved2&success_url=https%3A%2F%2Fexample.org%2Fcb&reject_url=&approve=1"), "authapp-post-approve-redirect"),
        (form("app_name=&success_url=&reject_url=&approve=1"), "authapp-post-empty-name"),
    ] {
        let r = Req::post(s, "", &body, &cookies);
        if what == "authapp-post-approve" {
            assert!(rust(&app, &r).body.contains("new-application-password-value"), "{what}: approved");
        }
        check(r, &local, what);
    }
    let names = sql_col(&app, "SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = '_application_passwords'");
    assert!(names.first().is_some_and(|v| v.contains("Approved") && v.contains("Approved2")), "{names:?}");
}
