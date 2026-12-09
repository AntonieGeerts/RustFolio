//! Differential tests: rf-admin screens vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;


/// Full-page GET comparison for `user_id`.
fn screen(db: &str, script: &str, query: &str, user_id: u64) {
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, user_id);
    let r = Req::get(script, query, &cookies);
    let rs = rust(&app, &r);
    let Some(ph) = php(db, &r) else { return };
    let what = format!("{}{}-u{user_id}", script.trim_start_matches("wp-admin/").trim_end_matches(".php"), if query.is_empty() { String::new() } else { format!("-{}", query.replace(['=', '&'], "_")) });
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(&what, &normalize(&rs.body), &normalize(&ph.body));
}

#[test]
fn options_writing_reading_discussion_admin() {
    let db = "rf_test_admin_optwrd";
    screen(db, "wp-admin/options-writing.php", "", 1);
    screen(db, "wp-admin/options-reading.php", "", 1);
    screen(db, "wp-admin/options-discussion.php", "", 1);
}

#[test]
fn options_media_admin() {
    let db = "rf_test_admin_optmedia";
    let Some(app) = app(db) else { return };
    let cookies = login_cookies(&app, 1);
    let r = Req::get("wp-admin/options-media.php", "", &cookies);
    let rs = rust(&app, &r);
    let Some(ph) = php(db, &r) else { return };
    assert_eq!(rs.status, ph.status);
    assert_same("options-media", &normalize(&rs.body), &normalize(&ph.body));
}

fn options(app: &std::sync::Arc<rf_core::App>, names: &[&str]) -> Vec<String> {
    let list = names.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(",");
    sql_col(app, &format!("SELECT CONCAT(option_name, '=', option_value) FROM wp_options WHERE option_name IN ({list}) ORDER BY option_name"))
}

#[test]
fn options_php_general_post_flow() {
    let Some(p) = pair("rf_test_admin_optpost", 1) else { return };
    let n = nonce(&p.rs, &p.cookies, 1, "general-options");
    let referer = "http://127.0.0.1:8081/wp-admin/options-general.php";
    let body = format!(
        "option_page=general&action=update&_wpnonce={n}&_wp_http_referer=%2Fwp-admin%2Foptions-general.php&blogname=Rust+%26+Folio+%3Cb%3E&blogdescription=A+tag%27line&siteurl=http%3A%2F%2F127.0.0.1%3A8081&home=http%3A%2F%2F127.0.0.1%3A8081&new_admin_email=admin%40example.org&default_role=author&WPLANG=&timezone_string=UTC%2B2&date_format=custom&date_format_custom=d%2Fm%2FY&time_format=H%3Ai&time_format_custom=H%3Ai&start_of_week=0&users_can_register=1&submit=Save+Changes"
    );
    let r = Req::post("wp-admin/options.php", "", &body, &p.cookies).with_referer(referer);
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!(rs.status, ph.status);
    assert_eq!(rs.redirect, ph.redirect);
    let names = ["blogname", "blogdescription", "default_role", "timezone_string", "gmt_offset", "date_format", "time_format", "start_of_week", "users_can_register", "WPLANG", "admin_email"];
    assert_eq!(options(&p.rs, &names), options(&p.ph, &names));
    let t = sql_col(&p.rs, "SELECT option_value FROM wp_options WHERE option_name = '_transient_settings_errors'");
    let tp = sql_col(&p.ph, "SELECT option_value FROM wp_options WHERE option_name = '_transient_settings_errors'");
    assert_eq!(t, tp, "settings_errors transient");

    // Bad nonce: wp_die page (403 "The link you followed has expired.").
    let r = Req::post("wp-admin/options.php", "", "option_page=general&action=update&_wpnonce=bad&blogname=x", &p.cookies).with_referer(referer);
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!(rs.status, ph.status);
    assert_same("options-php-bad-nonce", &normalize(&rs.body), &normalize(&ph.body));
}

#[test]
fn options_php_all_settings_screen() {
    screen("rf_test_admin_optall", "wp-admin/options.php", "", 1);
}
