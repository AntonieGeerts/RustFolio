//! Differential tests (Rust vs PHP, logged in as admin) for the content Ajax actions:
//! menu-quick-search, dashboard-widgets, parse-embed, set-post-thumbnail,
//! get-post-thumbnail-html, save-attachment and add-menu-item.
//!
//! Normalised: nonces only (`normalize()`); the requests that write run against a pair of
//! databases (one per side) and compare both the response and the resulting rows.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;
use common::*;

/// [`pair`] on two copies of the rf-difftest demo content (it has attachments).
fn pair_cmp(db: &str) -> Option<Pair> {
    let rs = app_cmp(&format!("{db}_rs"))?;
    let php_db = format!("{db}_php");
    let ph = app_cmp(&php_db)?;
    let cookies = login_cookies(&rs, 1);
    copy_sessions(&rs, &ph, 1);
    Some(Pair { rs, ph, php_db, cookies })
}

#[test]
fn read_only_ajax_actions() {
    let db = "rf_test_adminc_ajax";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let cookies = login_cookies(&app, 1);
    for (get, body) in [
        ("", "action=menu-quick-search&type=quick-search-posttype-page&q=ab&response-format=markup"),
        ("", "action=menu-quick-search&type=quick-search-posttype-page&q=a&response-format=markup"),
        ("", "action=menu-quick-search&type=quick-search-posttype-post&q=e&response-format=json"),
        ("", "action=menu-quick-search&type=quick-search-taxonomy-category&q=a&response-format=markup"),
        ("", "action=menu-quick-search&type=quick-search-taxonomy-post_tag&q=a&response-format=json"),
        ("", "action=menu-quick-search&type=get-post-item&object_type=page&ID=2&response-format=markup"),
        ("", "action=menu-quick-search&type=get-post-item&object_type=category&ID=1&response-format=json"),
        ("", "action=menu-quick-search&type=quick-search-posttype-nope&q=a"),
        ("action=dashboard-widgets&pagenow=dashboard&widget=dashboard_primary", ""),
        ("action=dashboard-widgets&pagenow=dashboard&widget=other", ""),
        ("", "action=parse-embed&post_ID=1&shortcode=%5Bembed%5Dhttps%3A%2F%2Fexample.org%2F%5B%2Fembed%5D"),
        ("", "action=parse-embed&post_ID=0&shortcode="),
        ("", "action=parse-embed&post_ID=999999&shortcode=%5Bembed%5Dx%5B%2Fembed%5D"),
        ("", "action=parse-embed&post_ID=0&shortcode=%5Bembed%20src%3D%22%22%5D%5B%2Fembed%5D"),
        ("", "action=add-menu-item&menu-settings-column-nonce=bad"),
    ] {
        let r = if body.is_empty() {
            Req::get("wp-admin/admin-ajax.php", get, &cookies)
        } else {
            Req::post("wp-admin/admin-ajax.php", get, body, &cookies)
        };
        let rs = rust(&app, &r);
        let Some(ph) = php(db, &r) else { return };
        assert_eq!(rs.status, ph.status, "status {get}{body}");
        assert_same(&format!("ajax {get}{body}"), &normalize(&rs.body), &normalize(&ph.body));
    }
}

#[test]
fn featured_image_ajax_actions() {
    let Some(p) = pair_cmp("rf_test_adminc_thumb") else { return };
    if !php_available() {
        return;
    }
    let ids = sql_col(&p.rs, "SELECT ID FROM wp_posts WHERE post_type='attachment' AND post_mime_type LIKE 'image/%' ORDER BY ID LIMIT 1");
    let att = ids.first().expect("an attachment");
    let thumb = |app| sql_col(app, "SELECT meta_value FROM wp_postmeta WHERE post_id=1 AND meta_key='_thumbnail_id'");
    let upd = nonce(&p.rs, &p.cookies, 1, "update-post_1");
    let old = nonce(&p.rs, &p.cookies, 1, "set_post_thumbnail-1");
    for body in [
        format!("action=get-post-thumbnail-html&post_id=1&thumbnail_id={att}&_ajax_nonce={upd}"),
        format!("action=get-post-thumbnail-html&post_id=1&thumbnail_id=-1&_ajax_nonce={upd}"),
        format!("action=set-post-thumbnail&json=1&post_id=1&thumbnail_id={att}&_ajax_nonce={upd}"),
        format!("action=set-post-thumbnail&post_id=1&thumbnail_id=-1&_ajax_nonce={old}"),
        format!("action=set-post-thumbnail&post_id=1&thumbnail_id={att}&_ajax_nonce={old}"),
        format!("action=set-post-thumbnail&json=1&post_id=1&thumbnail_id=-1&_ajax_nonce={upd}"),
        format!("action=set-post-thumbnail&json=1&post_id=1&thumbnail_id=-1&_ajax_nonce={upd}"),
        "action=set-post-thumbnail&post_id=1&thumbnail_id=5&_ajax_nonce=bad".to_string(),
    ] {
        let r = Req::post("wp-admin/admin-ajax.php", "", &body, &p.cookies);
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).expect("php");
        assert_eq!(rs.status, ph.status, "status {body}");
        assert_same(&format!("thumb {body}"), &normalize(&rs.body), &normalize(&ph.body));
        assert_eq!(thumb(&p.rs), thumb(&p.ph), "{body}");
    }
}

#[test]
fn save_attachment_ajax_action() {
    let Some(p) = pair_cmp("rf_test_adminc_saveatt") else { return };
    if !php_available() {
        return;
    }
    let ids = sql_col(&p.rs, "SELECT ID FROM wp_posts WHERE post_type='attachment' ORDER BY ID LIMIT 1");
    let att = ids.first().expect("an attachment");
    let n = nonce(&p.rs, &p.cookies, 1, &format!("update-post_{att}"));
    let row = |app| {
        sql_col(
            app,
            &format!(
                "SELECT CONCAT_WS('|', post_title, post_excerpt, post_content, post_parent, (SELECT meta_value FROM wp_postmeta WHERE post_id=ID AND meta_key='_wp_attachment_image_alt')) FROM wp_posts WHERE ID={att}"
            ),
        )
    };
    for body in [
        format!("action=save-attachment&id={att}&nonce={n}&changes%5Btitle%5D=New%20%3Cb%3Etitle%3C%2Fb%3E&changes%5Bcaption%5D=Cap&changes%5Bdescription%5D=Desc"),
        format!("action=save-attachment&id={att}&nonce={n}&changes%5Balt%5D=Alt%20%3Ci%3Etext%3C%2Fi%3E%0Aline"),
        format!("action=save-attachment&id={att}&nonce={n}&changes%5Bparent%5D=1"),
        format!("action=save-attachment&id={att}&nonce={n}"),
        "action=save-attachment&id=1&nonce=bad&changes%5Btitle%5D=x".to_string(),
        format!("action=save-attachment&id=1&nonce={}&changes%5Btitle%5D=x", nonce(&p.rs, &p.cookies, 1, "update-post_1")),
    ] {
        let r = Req::post("wp-admin/admin-ajax.php", "", &body, &p.cookies);
        let rs = rust(&p.rs, &r);
        let ph = php(&p.php_db, &r).expect("php");
        assert_eq!(rs.status, ph.status, "status {body}");
        assert_same(&format!("save-attachment {body}"), &normalize(&rs.body), &normalize(&ph.body));
        assert_eq!(row(&p.rs), row(&p.ph), "{body}");
    }
}
