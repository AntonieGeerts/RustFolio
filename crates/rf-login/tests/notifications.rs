//! Account notification e-mails that are not part of a wp-login.php flow
//! (`wp_update_user()` password / e-mail change notices, the profile and admin e-mail change
//! confirmations, the erasure fulfillment notice), the site icon on the login screen and
//! favicon.ico, and the comment-link `wp_robots` rule — compared with PHP.

mod support;
use parking_lot::Mutex;
use rf_core::{App, Ctx, Value, json};
use std::sync::Arc;
use support::*;

type Mails = Arc<Mutex<Vec<rf_login::mail::OutgoingMail>>>;

/// Rust app on its own clone of `wp_ref` capturing mail; `None` when MySQL/PHP is missing.
fn setup(name: &str) -> Option<(String, String, Arc<App>, Mails)> {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return None;
    }
    if !php_available() {
        eprintln!("skipping: php unavailable");
        return None;
    }
    let php_db = format!("rf_test_rf_login_{name}_php");
    let rs_db = format!("rf_test_rf_login_{name}_rs");
    drop(clone_db(&php_db));
    let mails: Mails = Arc::default();
    let m = mails.clone();
    let app = build_app(&rs_db, move |b| {
        b.registry::<rf_login::mail::MailTransport>().set(move |_, mail| {
            m.lock().push(mail.clone());
            Ok(())
        });
    });
    Some((php_db, rs_db, app, mails))
}

/// The mails PHP would send while running `code` (`pre_wp_mail` short-circuit), as JSON.
fn php_mail(db: &str, code: &str) -> Vec<Value> {
    let out = wp_php(
        db,
        &format!(
            "$GLOBALS['rf_mails'] = array(); add_filter('pre_wp_mail', function($r, $atts) {{ $GLOBALS['rf_mails'][] = $atts; return true; }}, 10, 2); {code}; echo wp_json_encode($GLOBALS['rf_mails']);"
        ),
    );
    let v: Value = serde_json::from_str(out.trim()).expect("json");
    v.as_array().cloned().unwrap_or_default()
}

fn assert_mail_eq(what: &str, php: &Value, rs: &rf_login::mail::OutgoingMail, normalize: &dyn Fn(&str) -> String) {
    let to = match &php["to"] {
        Value::Array(a) => a[0].as_str().unwrap_or("").to_string(),
        v => v.as_str().unwrap_or("").to_string(),
    };
    assert_eq!(to, rs.to[0].0, "{what}: to");
    assert_eq!(php["subject"].as_str().unwrap_or(""), rs.subject, "{what}: subject");
    assert_eq!(normalize(php["message"].as_str().unwrap_or("")), normalize(&rs.body), "{what}: message");
}

fn ctx_as(app: &Arc<App>, user_id: u64, method: &str, form: &[(&str, &str)], admin: bool) -> Ctx {
    let ctx = Ctx::new(app.clone(), make_request(method, "/wp-admin/profile.php", form, &[]));
    ctx.env_mut().is_admin = admin;
    rf_core::hooks::do_action(&ctx, "init", &[]);
    rf_auth::wp_set_current_user(&ctx, user_id);
    ctx
}

#[test]
fn wp_update_user_password_and_email_change_notices() {
    let Some((php_db, _rs_db, app, mails)) = setup("upduser") else { return };
    let pm = php_mail(&php_db, "wp_update_user(array('ID' => 1, 'user_pass' => 'n3w-Pass!', 'user_email' => 'changed@example.com'))");
    assert_eq!(pm.len(), 2, "php sent {pm:?}");
    let ctx = cli_ctx(&app);
    let r = rf_models::users::wp_update_user(&ctx, &json!({"ID": 1, "user_pass": "n3w-Pass!", "user_email": "changed@example.com"}))
        .unwrap();
    assert_eq!(r.ok(), Some(1));
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 2);
    let id = |s: &str| s.to_string();
    assert_mail_eq("password changed", &pm[0], &sent[0], &id);
    assert_mail_eq("email changed", &pm[1], &sent[1], &id);
    assert!(sent[1].body.contains("was changed to changed@example.com"));

    // No change, no mail; a failed update (invalid ID) sends nothing either.
    mails.lock().clear();
    let r = rf_models::users::wp_update_user(&ctx, &json!({"ID": 1, "display_name": "Admin"})).unwrap();
    assert!(r.is_ok());
    assert!(mails.lock().is_empty());

    // `send_password_change_email` returning false suppresses the notice.
    rf_core::hooks::add_filter(&ctx, "send_password_change_email", "no", 10, |_, _, _| json!(false));
    rf_models::users::wp_update_user(&ctx, &json!({"ID": 1, "user_pass": "other-Pass1"})).unwrap().unwrap();
    assert!(mails.lock().is_empty());
}

#[test]
fn email_change_confirmations() {
    let Some((php_db, rs_db, app, mails)) = setup("emailconf") else { return };
    let hash = |s: &str| regex::Regex::new(r"(newuseremail|adminhash)=[0-9a-f]{32}").unwrap().replace_all(s, "$1=HASH").into_owned();

    // Profile e-mail change request.
    let pm = php_mail(
        &php_db,
        "require_once ABSPATH . 'wp-admin/includes/admin.php'; wp_set_current_user(1); $_POST['email'] = 'someone@example.com'; send_confirmation_on_profile_email(1)",
    );
    assert_eq!(pm.len(), 1);
    let ctx = ctx_as(&app, 1, "POST", &[("email", "someone@example.com")], true);
    rf_core::hooks::do_action(&ctx, "personal_options_update", &[json!(1)]);
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 1);
    assert_mail_eq("profile email change", &pm[0], &sent[0], &hash);
    let st = ctx.st::<rf_login::user::ProfileEmailState>().borrow().clone();
    assert_eq!(st.email_override.as_deref(), Some("admin@example.com"));
    let meta = sql_var(&rs_db, "SELECT meta_value FROM wp_usermeta WHERE user_id=1 AND meta_key='_new_email'").unwrap();
    assert!(meta.contains("someone@example.com"), "{meta}");

    // Errors: invalid / already used address.
    for (email, code_msg) in [
        ("not-an-email", "<strong>Error:</strong> The email address is not correct."),
        ("admin@example.com ", "<strong>Error:</strong> The email address is not correct."),
    ] {
        let ctx = ctx_as(&app, 1, "POST", &[("email", email)], true);
        rf_login::user::send_confirmation_on_profile_email(&ctx, 1).unwrap();
        let st = ctx.st::<rf_login::user::ProfileEmailState>().borrow().clone();
        assert_eq!(st.errors.get_error_message(), code_msg, "{email}");
    }
    // Another user's profile: PHP returns false.
    let ctx = ctx_as(&app, 1, "POST", &[("email", "x@example.com")], true);
    assert_eq!(rf_login::user::send_confirmation_on_profile_email(&ctx, 2).unwrap(), Some(false));

    // Site admin e-mail change request (update_option_new_admin_email).
    mails.lock().clear();
    let pm = php_mail(
        &php_db,
        "require_once ABSPATH . 'wp-admin/includes/admin.php'; wp_set_current_user(1); update_option_new_admin_email('', 'boss@example.com')",
    );
    assert_eq!(pm.len(), 1);
    let ctx = ctx_as(&app, 1, "GET", &[], true);
    rf_core::options::update_option(&ctx, "new_admin_email", json!("boss@example.com"), None).unwrap();
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 1, "update_option_new_admin_email hook");
    assert_mail_eq("admin email change", &pm[0], &sent[0], &hash);
    let adminhash = sql_var(&rs_db, "SELECT option_value FROM wp_options WHERE option_name='adminhash'").unwrap();
    assert!(adminhash.contains("boss@example.com"));

    // The confirmed change notifies the old address (update_option_admin_email).
    mails.lock().clear();
    let pm = php_mail(
        &php_db,
        "require_once ABSPATH . 'wp-admin/includes/admin.php'; wp_site_admin_email_change_notification('admin@example.com', 'boss@example.com', 'admin_email')",
    );
    rf_core::options::update_option(&ctx, "admin_email", json!("boss@example.com"), None).unwrap();
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 1, "update_option_admin_email hook");
    assert_mail_eq("admin email changed", &pm[0], &sent[0], &|s| s.to_string());

    // Outside wp-admin the admin-filters.php hooks are not installed.
    mails.lock().clear();
    let front = ctx_as(&app, 1, "GET", &[], false);
    rf_core::options::update_option(&front, "new_admin_email", json!("other@example.com"), None).unwrap();
    assert!(mails.lock().is_empty());
}

#[test]
fn erasure_fulfillment_notice() {
    let Some((php_db, _rs_db, app, mails)) = setup("erasure") else { return };
    let code = "$id = wp_create_user_request('gone@example.com', 'remove_personal_data', array(), 'confirmed'); wp_update_post(array('ID' => $id, 'post_status' => 'request-completed'));";
    let pm = php_mail(&php_db, &format!("{code} _wp_privacy_send_erasure_fulfillment_notification($id)"));
    assert_eq!(pm.len(), 1);
    let ctx = ctx_as(&app, 1, "GET", &[], true);
    let id = rf_login::user_request::wp_create_user_request(&ctx, "gone@example.com", "remove_personal_data", &json!({}), "confirmed")
        .unwrap()
        .unwrap();
    // Not completed yet: nothing is sent.
    rf_core::hooks::do_action(&ctx, "wp_privacy_personal_data_erased", &[json!(id)]);
    assert!(mails.lock().is_empty());
    rf_models::posts::insert::wp_update_post(&ctx, &json!({"ID": id, "post_status": "request-completed"}), true).unwrap().unwrap();
    rf_core::hooks::do_action(&ctx, "wp_privacy_personal_data_erased", &[json!(id)]);
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 1);
    assert_mail_eq("erasure fulfilled", &pm[0], &sent[0], &|s| s.to_string());
    // Only once.
    rf_core::hooks::do_action(&ctx, "wp_privacy_personal_data_erased", &[json!(id)]);
    assert_eq!(mails.lock().len(), 1);
}

/// An attachment with site-icon sizes (no file needed) set as `site_icon`, created by PHP on
/// both databases so the rows are identical.
const SITE_ICON_PHP: &str = r#"
$id = wp_insert_attachment(array('post_title' => 'icon', 'post_mime_type' => 'image/png', 'post_status' => 'inherit', 'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2024/01/icon.png'), '2024/01/icon.png');
$sizes = array();
foreach (array(270, 192, 180, 32) as $s) {
    $sizes["site_icon-$s"] = array('file' => "icon-{$s}x{$s}.png", 'width' => $s, 'height' => $s, 'mime-type' => 'image/png', 'filesize' => 100);
}
wp_update_attachment_metadata($id, array('width' => 512, 'height' => 512, 'file' => '2024/01/icon.png', 'filesize' => 1000, 'sizes' => $sizes, 'image_meta' => array()));
update_option('site_icon', $id);
echo $id;
"#;

#[test]
fn site_icon_login_head_and_favicon() {
    if !db_available() || !php_available() {
        eprintln!("skipping: MySQL or PHP unavailable");
        return;
    }
    let Some(php) = PhpServer::start("rf_test_rf_login_siteicon_php") else { return };
    let rs_db = "rf_test_rf_login_siteicon_rs";
    let app = build_app(rs_db, |_| {});
    let pid = wp_php(&php.db, SITE_ICON_PHP);
    let rid = wp_php(rs_db, SITE_ICON_PHP);
    assert_eq!(pid.trim(), rid.trim());

    let tc = vec![("wordpress_test_cookie".to_string(), "WP%20Cookie%20check".to_string())];
    let p = php.request("GET", "/wp-login.php", &[], &tc);
    let r = run(&app, "GET", "/wp-login.php", &[], &tc);
    assert!(p.body.contains("icon-32x32.png"), "php has the icon links");
    assert_same("login with site icon", &p.body, &r.body);

    let ctx = cli_ctx(&app);
    assert!(rf_login::site_icon::has_site_icon(&ctx));
    assert_eq!(
        rf_login::site_icon::get_site_icon_url(&ctx, 512, ""),
        "http://127.0.0.1:8081/wp-content/uploads/2024/01/icon.png"
    );

    let p = php.request("GET", "/?favicon=1", &[], &[]);
    let r = run_with(&app, "GET", "/favicon.ico", &[], &[], rf_login::robots::favicon_response);
    assert_eq!(p.status, r.status);
    assert_eq!(p.header("location"), r.header("location"));
    assert_eq!(r.header("location"), Some("http://127.0.0.1:8081/wp-content/uploads/2024/01/icon-32x32.png"));
}

#[test]
fn comment_links_are_not_indexed() {
    if !db_available() {
        return;
    }
    let app = build_app("rf_test_rf_login_robotsreply_rs", |_| {});
    let robots_for = |path: &str| {
        let ctx = Ctx::new(app.clone(), make_request("GET", path, &[], &[]));
        rf_core::hooks::do_action(&ctx, "muplugins_loaded", &[]);
        rf_login::robots::get_wp_robots(&ctx)
    };
    // PHP: wp_robots() on the front end of the (public) reference site.
    assert_eq!(robots_for("/?p=1"), "<meta name='robots' content='max-image-preview:large' />\n");
    assert_eq!(robots_for("/?p=1&replytocom=1"), "<meta name='robots' content='max-image-preview:large, noindex, follow' />\n");
    assert_eq!(
        robots_for("/?p=1&unapproved=2&moderation-hash=abc"),
        "<meta name='robots' content='max-image-preview:large, noindex, follow' />\n"
    );
    assert_eq!(robots_for("/?p=1&unapproved=2"), "<meta name='robots' content='max-image-preview:large' />\n");
}

#[test]
fn wp_mail_headers_like_phpmailer() {
    let Some((php_db, _rs_db, app, mails)) = setup("mailhdr") else { return };
    // (to, headers) cases; PHP's PHPMailer state is captured in phpmailer_init.
    let cases: Vec<(Value, Value)> = vec![
        (
            json!("A <a@example.com>, b@example.com"),
            json!("From: \"Site Bot\" <bot@example.com>\r\nCc: c@example.com, A@example.com\r\nBcc: Dee <d@example.com>\r\nReply-To: r@example.com, R@example.com\r\nContent-Type: text/html; charset=\"ISO-8859-1\"\r\nX-Custom: yes\r\nMIME-Version: 1.0\r\nnot a header"),
        ),
        (json!(["x@example.com", "bad-address", "X@example.com"]), json!(["From: plain@example.com", "content-type: text/plain"])),
        (json!("y@example.com"), json!("Content-Type: multipart/mixed; boundary=\"abc\"")),
        (json!("z@example.com"), json!("")),
    ];
    let php_cases = serde_json::to_string(&cases).unwrap().replace('\'', "\\'");
    let out = wp_php(
        &php_db,
        &format!(
            r#"$out = array();
            add_action('phpmailer_init', function($m) use (&$out) {{
                $out[] = array('from' => $m->From, 'from_name' => $m->FromName,
                    'to' => $m->getToAddresses(), 'cc' => $m->getCcAddresses(), 'bcc' => $m->getBccAddresses(),
                    'reply_to' => array_values($m->getReplyToAddresses()), 'content_type' => $m->ContentType,
                    'charset' => $m->CharSet, 'headers' => $m->getCustomHeaders());
                $m->Mailer = 'smtp'; $m->Host = '127.0.0.1'; $m->Port = 1; $m->Timeout = 1;
            }});
            foreach (json_decode('{php_cases}', true) as $c) {{ wp_mail($c[0], 'Subject', 'Body', $c[1]); }}
            echo wp_json_encode($out);"#
        ),
    );
    let php: Vec<Value> = serde_json::from_str(out.trim()).expect("json");
    let ctx = cli_ctx(&app);
    for (to, headers) in &cases {
        assert!(rf_login::mail::wp_mail(&ctx, to, "Subject", "Body", headers, &json!([])));
    }
    let sent = mails.lock().clone();
    assert_eq!(php.len(), sent.len());
    let pairs = |l: &[(String, String)]| json!(l.iter().map(|(a, n)| json!([a, n])).collect::<Vec<_>>());
    for (p, r) in php.iter().zip(sent.iter()) {
        let rv = json!({
            "from": r.from, "from_name": r.from_name, "to": pairs(&r.to), "cc": pairs(&r.cc), "bcc": pairs(&r.bcc),
            "reply_to": pairs(&r.reply_to), "content_type": r.content_type, "charset": r.charset, "headers": pairs(&r.headers),
        });
        assert_eq!(p, &rv);
    }
}
