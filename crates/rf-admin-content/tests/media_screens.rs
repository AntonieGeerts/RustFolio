//! Differential tests (Rust vs PHP, logged in as admin) for upload.php (grid and list) and
//! media-new.php.
//!
//! Normalised: nonces (same session on both sides, `normalize()`), and the parts produced by
//! other crates that are known to differ: the `_wpPluploadSettings` / `wpUploaderInit` JSON
//! (rf-media reports AVIF as not editable → extra `avif_upload_error`), and the "Logo" media
//! state (the `theme_mod_custom_logo` → `site_logo` filter of rf-blocklib-site is not wired in
//! the app).

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;
use common::*;

fn media_norm(s: &str) -> String {
    strip_external(&normalize(s))
}

#[test]
fn media_library_screens() {
    let db = "rf_test_adminc_media";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let cookies = login_cookies(&app, 1);
    for (script, q) in [
        ("wp-admin/upload.php", "mode=grid"),
        ("wp-admin/upload.php", "mode=list"),
        ("wp-admin/upload.php", "mode=list&attachment-filter=post_mime_type:image"),
        ("wp-admin/upload.php", "mode=list&attachment-filter=detached"),
        ("wp-admin/upload.php", "mode=list&attachment-filter=trash"),
        ("wp-admin/upload.php", "mode=list&attachment-filter=mine"),
        ("wp-admin/upload.php", "mode=list&s=png"),
        ("wp-admin/upload.php", "mode=list&orderby=title&order=asc"),
        ("wp-admin/upload.php", "mode=list&posted=1"),
        ("wp-admin/upload.php", "mode=list&deleted=2"),
        ("wp-admin/upload.php", "mode=list&m=0&attachment-filter=&filter_action=Filter&_wp_http_referer=%2Fwp-admin%2Fupload.php"),
        ("wp-admin/media-new.php", ""),
    ] {
        let r = Req::get(script, q, &cookies);
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "status {script}?{q}");
        assert_eq!(rs.redirect, ph.redirect, "redirect {script}?{q}");
        assert_same(&format!("{}-{}", script.trim_start_matches("wp-admin/"), q.replace(['=', '&', '%'], "_")), &media_norm(&rs.body), &media_norm(&ph.body));
    }
}

#[test]
fn media_library_mode_is_persisted_per_user() {
    let db = "rf_test_adminc_media_mode";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let cookies = login_cookies(&app, 1);
    // `mode=list` stores the `media_library_mode` user option; a plain request then uses it.
    let r = Req::get("wp-admin/upload.php", "mode=list", &cookies);
    let _ = rust(&app, &r);
    let mode = sql_col(&app, "SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = 'wp_media_library_mode'");
    assert_eq!(mode, vec!["list".to_string()]);
    let r = Req::get("wp-admin/upload.php", "", &cookies);
    let rs = rust(&app, &r);
    assert!(rs.body.contains("id=\"posts-filter\""), "list mode not persisted");
    let _ = rust(&app, &Req::get("wp-admin/upload.php", "mode=grid", &cookies));
}
