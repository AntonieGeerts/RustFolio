//! Differential tests: users.php (WP_Users_List_Table) vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

fn compare(app: &std::sync::Arc<rf_core::App>, db: &str, r: &Req, what: &str) {
    let rs = rust(app, r);
    let Some(ph) = php(db, r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
}

#[test]
fn users_list_many_rows() {
    let db = "rf_test_admin_users";
    let Some(app) = app(db) else { return };
    seed_users(&app, 27);
    let cookies = login_cookies(&app, 1);
    for (q, what) in [
        ("", "users"),
        ("paged=2", "users-p2"),
        ("role=author", "users-author"),
        ("orderby=email&order=desc", "users-email-desc"),
        ("s=user1", "users-search"),
        ("paged=9", "users-p9"),
        ("update=promote", "users-msg-promote"),
        ("update=del&delete_count=3", "users-msg-del"),
    ] {
        compare(&app, db, &Req::get("wp-admin/users.php", q, &cookies), what);
    }
    // A subscriber may not list users.
    let sub = login_cookies(&app, sql_col(&app, "SELECT user_id FROM wp_usermeta WHERE meta_key = 'wp_capabilities' AND meta_value LIKE '%subscriber%' ORDER BY user_id LIMIT 1")[0].parse().unwrap());
    compare(&app, db, &Req::get("wp-admin/users.php", "", &sub), "users-subscriber");
}

#[test]
fn users_promote_and_delete_flow() {
    let Some(p) = pair("rf_test_admin_userpost", 1) else { return };
    let ids_rs = seed_users(&p.rs, 6);
    let ids_ph = seed_users(&p.ph, 6);
    assert_eq!(ids_rs, ids_ph);
    let n = nonce(&p.rs, &p.cookies, 1, "bulk-users");
    let q = format!("_wpnonce={n}&new_role=editor&changeit=Change&users%5B%5D={}&users%5B%5D={}", ids_rs[0], ids_rs[1]);
    let r = Req::get("wp-admin/users.php", &q, &p.cookies);
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!((rs.status, rs.redirect.clone()), (ph.status, ph.redirect.clone()));
    let caps = "SELECT CONCAT(user_id, '=', meta_value) FROM wp_usermeta WHERE meta_key = 'wp_capabilities' ORDER BY user_id";
    assert_eq!(sql_col(&p.rs, caps), sql_col(&p.ph, caps));

    let n = nonce(&p.rs, &p.cookies, 1, "delete-users");
    let body = format!(
        "_wpnonce={n}&action=dodelete&users%5B%5D={a}&users%5B%5D={b}&delete_option%5B{a}%5D=delete&delete_option%5B{b}%5D=reassign&reassign_user%5B{b}%5D=1",
        a = ids_rs[2],
        b = ids_rs[3]
    );
    let r = Req::post("wp-admin/users.php", "", &body, &p.cookies);
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!((rs.status, rs.redirect.clone()), (ph.status, ph.redirect.clone()));
    let users = "SELECT CONCAT(ID, ':', user_login) FROM wp_users ORDER BY ID";
    assert_eq!(sql_col(&p.rs, users), sql_col(&p.ph, users));
    let posts = "SELECT CONCAT(ID, ':', post_author, ':', post_status) FROM wp_posts ORDER BY ID";
    assert_eq!(sql_col(&p.rs, posts), sql_col(&p.ph, posts));
}
