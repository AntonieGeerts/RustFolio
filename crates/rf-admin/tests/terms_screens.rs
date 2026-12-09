//! Differential tests: edit-tags.php (WP_Terms_List_Table) vs the reference PHP WordPress.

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
fn edit_tags_many_rows() {
    let db = "rf_test_admin_terms";
    let Some(app) = app(db) else { return };
    seed_terms(&app, 26);
    let cookies = login_cookies(&app, 1);
    for (q, what) in [
        ("taxonomy=category", "cats"),
        ("taxonomy=category&paged=2", "cats-p2"),
        ("taxonomy=category&orderby=name&order=desc", "cats-name-desc"),
        ("taxonomy=category&s=Cat+1", "cats-search"),
        ("taxonomy=category&message=1", "cats-msg"),
        ("taxonomy=post_tag", "tags"),
        ("taxonomy=post_tag&paged=2", "tags-p2"),
        ("taxonomy=post_tag&message=4&error=1", "tags-err"),
        ("taxonomy=post_tag&paged=7", "tags-p7"),
        ("taxonomy=nope", "bad-tax"),
    ] {
        compare(&app, db, &Req::get("wp-admin/edit-tags.php", q, &cookies), what);
    }
    // term.php (edit form).
    let cat = sql_col(&app, "SELECT term_id FROM wp_term_taxonomy WHERE taxonomy = 'category' AND parent > 0 ORDER BY term_id LIMIT 1")[0].clone();
    let tag = sql_col(&app, "SELECT term_id FROM wp_term_taxonomy WHERE taxonomy = 'post_tag' ORDER BY term_id LIMIT 1")[0].clone();
    for (q, what) in [
        (format!("taxonomy=category&tag_ID={cat}"), "term-cat"),
        (format!("taxonomy=category&tag_ID={cat}&message=3&wp_http_referer=%2Fwp-admin%2Fedit-tags.php%3Ftaxonomy%3Dcategory%26paged%3D2"), "term-cat-msg"),
        (format!("taxonomy=post_tag&tag_ID={tag}&message=5&error=1"), "term-tag-err"),
        ("taxonomy=category".to_string(), "term-no-id"),
        ("taxonomy=category&tag_ID=99999".to_string(), "term-missing"),
    ] {
        compare(&app, db, &Req::get("wp-admin/term.php", &q, &cookies), what);
    }
    // An editor manages categories; a subscriber may not.
    let role_user = |role: &str| -> u64 {
        sql_col(&app, &format!("SELECT user_id FROM wp_usermeta WHERE meta_key = 'wp_capabilities' AND meta_value LIKE '%{role}%' ORDER BY user_id LIMIT 1"))[0].parse().unwrap()
    };
    seed_users(&app, 4);
    let ed = login_cookies(&app, role_user("editor"));
    compare(&app, db, &Req::get("wp-admin/edit-tags.php", "taxonomy=category", &ed), "cats-editor");
    let sub = login_cookies(&app, role_user("subscriber"));
    compare(&app, db, &Req::get("wp-admin/edit-tags.php", "taxonomy=category", &sub), "cats-subscriber");
}

#[test]
fn edit_tags_add_delete_flow() {
    let Some(p) = pair("rf_test_admin_termpost", 1) else { return };
    let a = seed_terms(&p.rs, 5);
    let b = seed_terms(&p.ph, 5);
    assert_eq!(a, b);
    let terms = "SELECT CONCAT(t.term_id, ':', t.name, ':', t.slug, ':', tt.taxonomy, ':', tt.parent, ':', tt.description) FROM wp_terms t JOIN wp_term_taxonomy tt USING (term_id) ORDER BY t.term_id";
    let run = |r: &Req, what: &str| {
        let rs = rust(&p.rs, r);
        let Some(ph) = php(&p.php_db, r) else { return };
        assert_eq!((rs.status, rs.redirect.clone()), (ph.status, ph.redirect.clone()), "{what}");
        assert_eq!(sql_col(&p.rs, terms), sql_col(&p.ph, terms), "{what}: terms");
    };
    let n = nonce(&p.rs, &p.cookies, 1, "add-tag");
    let body = format!("action=add-tag&screen=edit-category&taxonomy=category&post_type=post&_wpnonce_add-tag={n}&_wp_http_referer=%2Fwp-admin%2Fedit-tags.php%3Ftaxonomy%3Dcategory&tag-name=Jazz+%26+Blues&slug=&parent={}&description=Some+text", a[0]);
    run(&Req::post("wp-admin/edit-tags.php", "", &body, &p.cookies), "add-tag");
    // Duplicate name under the same parent fails (message 4).
    run(&Req::post("wp-admin/edit-tags.php", "", &body, &p.cookies), "add-tag-dup");
    let n = nonce(&p.rs, &p.cookies, 1, &format!("delete-tag_{}", a[1]));
    let q = format!("action=delete&taxonomy=category&tag_ID={}&_wpnonce={n}", a[1]);
    run(&Req::get("wp-admin/edit-tags.php", &q, &p.cookies), "delete");
    let n = nonce(&p.rs, &p.cookies, 1, "bulk-tags");
    let body = format!("taxonomy=category&post_type=post&_wpnonce={n}&action=delete&delete_tags%5B%5D={}&delete_tags%5B%5D={}&paged=2", a[2], a[3]);
    run(&Req::post("wp-admin/edit-tags.php", "taxonomy=category", &body, &p.cookies), "bulk-delete");
    run(&Req::get("wp-admin/edit-tags.php", "action=delete&taxonomy=category&tag_ID=4&_wpnonce=bad", &p.cookies), "bad-nonce");

    // editedtag (term.php form POST).
    let n = nonce(&p.rs, &p.cookies, 1, &format!("update-tag_{}", a[4]));
    let body = format!("action=editedtag&tag_ID={id}&taxonomy=category&_wpnonce={n}&_wp_http_referer=%2Fwp-admin%2Fterm.php%3Ftaxonomy%3Dcategory%26tag_ID%3D{id}&name=Edited+%3Cb%3E&slug=edited&parent=0&description=New+desc", id = a[4]);
    run(&Req::post("wp-admin/edit-tags.php", "", &body, &p.cookies), "editedtag");
    // admin-ajax add-tag (hierarchical and flat), duplicate, inline-save-tax.
    let ajax = |body: &str, what: &str| {
        let r = Req::post("wp-admin/admin-ajax.php", "", body, &p.cookies);
        let rs = rust(&p.rs, &r);
        let Some(ph) = php(&p.php_db, &r) else { return };
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
        assert_eq!(sql_col(&p.rs, terms), sql_col(&p.ph, terms), "{what}: terms");
    };
    let n = nonce(&p.rs, &p.cookies, 1, "add-tag");
    ajax(&format!("action=add-tag&screen=edit-category&taxonomy=category&post_type=post&_wpnonce_add-tag={n}&tag-name=Child+Ajax&slug=&parent={}&description=", a[0]), "ajax-add-cat");
    ajax(&format!("action=add-tag&screen=edit-category&taxonomy=category&post_type=post&_wpnonce_add-tag={n}&tag-name=Child+Ajax&slug=&parent={}&description=", a[0]), "ajax-add-cat-dup");
    ajax(&format!("action=add-tag&screen=edit-post_tag&taxonomy=post_tag&post_type=post&_wpnonce_add-tag={n}&tag-name=Flat&slug=flat-x&description=d"), "ajax-add-tag");
    ajax("action=add-tag&screen=edit-post_tag&taxonomy=post_tag&_wpnonce_add-tag=bad&tag-name=X", "ajax-add-badnonce");
    let n = nonce(&p.rs, &p.cookies, 1, "taxinlineeditnonce");
    ajax(&format!("action=inline-save-tax&_inline_edit={n}&taxonomy=category&post_type=post&tax_ID={}&name=Renamed&slug=renamed", a[4]), "ajax-inline");
    ajax(&format!("action=inline-save-tax&_inline_edit={n}&taxonomy=category&tax_ID={}&name=Renamed&slug=renamed", a[0]), "ajax-inline-dup");
    ajax(&format!("action=inline-save-tax&_inline_edit={n}&taxonomy=category&tax_ID=0&name=x"), "ajax-inline-noid");
}
