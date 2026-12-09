//! Differential tests (Rust vs PHP) beyond the admin sweep: the classic editor variants
//! (`post_updated_messages`, `wp_navigation`, post locks between users), non-admin users,
//! other themes / permalink structures / a static front page, post-new.php for every
//! editable post type, and the mutating flows of post.php (`editpost`, `editattachment`,
//! `post` → `write_post()`, `post-quickdraft-save`) and the post heartbeat filters, compared
//! through their database effects.
//!
//! Normalised: nonces / time fields / post lock timestamps (`lock_norm`), the auto-draft IDs
//! of post-new.php (each side creates its own), and `server_time` in heartbeat responses.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;
use common::*;
use indexmap::IndexMap;
use rf_core::App;
use std::sync::Arc;

fn reqs(urls: &[(&str, &str)], users: &[u64]) -> Vec<(String, String, u64)> {
    let mut v = Vec::new();
    for u in users {
        for (s, q) in urls {
            v.push((s.to_string(), q.to_string(), *u));
        }
    }
    v
}

fn check(bad: Vec<String>) {
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn classic_screen_variants() {
    let db = "rf_test_adminc_classic_var";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let urls = [
        ("wp-admin/post.php", "post=6&action=edit&message=1"),
        ("wp-admin/post.php", "post=6&action=edit&message=99"),
        ("wp-admin/post.php", "post=4&action=edit&message=6"),
        ("wp-admin/post.php", "post=4&action=edit&message=9"),
        ("wp-admin/post.php", "post=4&action=edit&message=5&revision=1"),
        ("wp-admin/post.php", "post=84&action=edit&message=10"),
        ("wp-admin/post.php", "post=1&action=edit&message=1"),
        ("wp-admin/post.php", "post=16&action=edit"),
    ];
    check(compare_all(db, &app, &reqs(&urls, &[1]), &lock_norm));
}

#[test]
fn non_admin_screens() {
    let db = "rf_test_adminc_roles";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    // In this order, the post locks taken by one user are seen by the next ones.
    let urls = [
        ("wp-admin/post.php", "post=6&action=edit"),
        ("wp-admin/post.php", "post=4&action=edit"),
        ("wp-admin/post.php", "post=20&action=edit"),
        ("wp-admin/post.php", "post=48&action=edit"),
        ("wp-admin/post.php", "post=49&action=edit"),
        ("wp-admin/post.php", "post=3&action=edit"),
        ("wp-admin/edit.php", ""),
        ("wp-admin/edit.php", "post_type=page"),
        ("wp-admin/edit.php", "post_status=draft"),
        ("wp-admin/upload.php", "mode=list"),
        ("wp-admin/upload.php", ""),
        ("wp-admin/media-new.php", ""),
        ("wp-admin/comment.php", "action=editcomment&c=1"),
        ("wp-admin/post-new.php", "post_type=nope"),
    ];
    check(compare_all(db, &app, &reqs(&urls, &[2, 3, 4, 5, 7, 6]), &lock_norm));
}

fn variant_urls() -> Vec<(&'static str, &'static str)> {
    vec![
        ("wp-admin/post.php", "post=1&action=edit"),
        ("wp-admin/post.php", "post=3&action=edit"),
        ("wp-admin/post.php", "post=4&action=edit"),
        ("wp-admin/post.php", "post=6&action=edit"),
        ("wp-admin/post.php", "post=15&action=edit"),
        ("wp-admin/post.php", "post=75&action=edit"),
        ("wp-admin/edit.php", ""),
        ("wp-admin/edit.php", "post_type=page"),
        ("wp-admin/upload.php", "mode=list"),
    ]
}

#[test]
fn theme_and_permalink_variants() {
    if !php_available() {
        return;
    }
    let variants: [(&str, &[&str]); 2] = [
        (
            "rf_test_adminc_var_tt4",
            &[
                "UPDATE wp_options SET option_value='twentytwentyfour' WHERE option_name IN ('template','stylesheet')",
                "UPDATE wp_options SET option_value='' WHERE option_name='permalink_structure'",
                "DELETE FROM wp_options WHERE option_name='rewrite_rules'",
            ],
        ),
        (
            "rf_test_adminc_var_tt3",
            &[
                "UPDATE wp_options SET option_value='twentytwentythree' WHERE option_name IN ('template','stylesheet')",
                "UPDATE wp_options SET option_value='/%year%/%monthnum%/%day%/%postname%/' WHERE option_name='permalink_structure'",
                "DELETE FROM wp_options WHERE option_name='rewrite_rules'",
                "UPDATE wp_options SET option_value='page' WHERE option_name='show_on_front'",
                "SET @f := (SELECT MIN(ID) FROM wp_posts WHERE post_type='page' AND post_status='publish' AND ID <> 3); UPDATE wp_options SET option_value=@f WHERE option_name='page_on_front'",
                "SET @b := (SELECT MAX(ID) FROM wp_posts WHERE post_type='page' AND post_status='publish' AND ID <> 3); UPDATE wp_options SET option_value=@b WHERE option_name='page_for_posts'",
            ],
        ),
    ];
    let mut bad = Vec::new();
    for (db, sql) in variants {
        let Some(app) = app_cmp_with(db, sql) else { return };
        let urls = variant_urls();
        let front = sql_col(&app, "SELECT option_value FROM wp_options WHERE option_name IN ('page_on_front','page_for_posts') ORDER BY option_name");
        let extra: Vec<String> = front.iter().filter(|v| *v != "0").map(|id| format!("post={id}&action=edit")).collect();
        let mut all = reqs(&urls, &[1]);
        all.extend(extra.into_iter().map(|q| ("wp-admin/post.php".to_string(), q, 1)));
        bad.extend(compare_all(db, &app, &all, &lock_norm).into_iter().map(|b| format!("{db}: {b}")));
    }
    check(bad);
}

/// Replace the auto-draft ID created by post-new.php (different on each side).
fn autodraft_norm(s: &str) -> String {
    let id = regex::Regex::new(r"name='post_ID' value='(\d+)'").unwrap().captures(s).map(|c| c[1].to_string()).unwrap_or_else(|| "NOPE".into());
    let s = lock_norm(s);
    let re = regex::Regex::new(&format!(
        r#"(post_ID' value='|post=|"post", |"page", |"wp_block", |"wp_navigation", |"id":|"post":\{{"id":|preview-|post_id=|"postId":|nonce":"[0-9a-f]+","id":|addcomment\(|imgedit-response-|media-head-|post-preview" target="wp-preview-){id}\b"#
    ))
    .unwrap();
    let s = re.replace_all(&s, "${1}ID").into_owned();
    let s = regex::Regex::new(r#"target="wp-preview-\d+""#).unwrap().replace_all(&s, "target=\"wp-preview-ID\"").into_owned();
    let s = s.replace(&format!("wp_navigation%2F{id}&"), "wp_navigation%2FID&");
    let s = regex::Regex::new(r"(action=trash&amp;_wpnonce=)[0-9a-f]{10}").unwrap().replace_all(&s, "${1}N").into_owned();
    regex::Regex::new(r#"("nonce":"|"unlockNonce":"|id="_wpnonce" name="_wpnonce" value=")[0-9a-f]{10}"#).unwrap().replace_all(&s, "${1}N").into_owned()
}

#[test]
fn post_new_screens() {
    let db = "rf_test_adminc_postnew";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let urls = [
        ("wp-admin/post-new.php", "post_type=wp_navigation"),
        ("wp-admin/post-new.php", "post_type=wp_block"),
        ("wp-admin/post-new.php", "post_type=page"),
        ("wp-admin/post-new.php", ""),
    ];
    let mut all = reqs(&urls, &[1]);
    all.extend(reqs(&[("wp-admin/post-new.php", ""), ("wp-admin/post-new.php", "post_type=page")], &[4, 5]));
    check(compare_all(db, &app, &all, &autodraft_norm));
}

/// Two copies of the demo content with the same session for `user`.
struct CmpPair {
    rs: Arc<App>,
    ph: Arc<App>,
    php_db: String,
    cookies: IndexMap<String, String>,
}

fn pair_cmp(db: &str, user: u64) -> Option<CmpPair> {
    let rs = app_cmp(&format!("{db}_rs"))?;
    let php_db = format!("{db}_php");
    let ph = app_cmp(&php_db)?;
    let cookies = login_cookies(&rs, user);
    copy_sessions(&rs, &ph, user);
    Some(CmpPair { rs, ph, php_db, cookies })
}

impl CmpPair {
    fn same_sql(&self, what: &str, sql: &str) {
        assert_eq!(sql_col(&self.rs, sql), sql_col(&self.ph, sql), "{what}: {sql}");
    }

    fn post(&self, what: &str, script: &str, query: &str, body: &str) -> (Out, Out) {
        let r = Req::post(script, query, body, &self.cookies).with_referer("http://127.0.0.1:8081/wp-admin/post.php?post=6&action=edit");
        let rs = rust(&self.rs, &r);
        let ph = php(&self.php_db, &r).expect("php");
        assert_eq!(rs.status, ph.status, "{what}: status");
        assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
        (rs, ph)
    }
}

fn enc(s: &str) -> String {
    rf_core::util::rawurlencode(s)
}

const POST_COLS: &str = "CONCAT_WS('|', ID, post_author, post_title, post_name, post_status, post_type, post_parent, menu_order, comment_status, ping_status, post_password, post_excerpt, MD5(post_content), post_mime_type, to_ping)";

#[test]
fn edit_flows_classic() {
    let Some(p) = pair_cmp("rf_test_adminc_flows", 1) else { return };
    if !php_available() {
        return;
    }
    // editattachment: title / caption / description / alt text of an image.
    let n = nonce(&p.rs, &p.cookies, 1, "update-post_6");
    let body = format!(
        "_wpnonce={n}&action=editattachment&originalaction=editpost&post_ID=6&post_author=1&post_type=attachment&original_post_status=inherit&post_title={}&excerpt={}&content={}&_wp_attachment_image_alt={}&post_name=new-image-slug&comment_status=open&save=Update",
        enc("A <b>new</b> title"),
        enc("Caption & more"),
        enc("Line one\nLine two"),
        enc("Alt <i>text</i>")
    );
    p.post("editattachment", "wp-admin/post.php", "", &body);
    p.same_sql("editattachment", &format!("SELECT {POST_COLS} FROM wp_posts WHERE ID=6"));
    p.same_sql("editattachment", "SELECT CONCAT(meta_key,'=',meta_value) FROM wp_postmeta WHERE post_id=6 AND meta_key NOT IN ('_edit_lock') ORDER BY meta_id");

    // editattachment of an audio file with ID3 fields.
    let n = nonce(&p.rs, &p.cookies, 1, "update-post_15");
    let body = format!("_wpnonce={n}&action=editattachment&post_ID=15&post_type=attachment&post_title=Song&id3_artist={}&id3_album=Album&save=Update", enc("The <Artist>"));
    p.post("editattachment-audio", "wp-admin/post.php", "", &body);
    p.same_sql("editattachment-audio", &format!("SELECT {POST_COLS} FROM wp_posts WHERE ID=15"));
    p.same_sql("editattachment-audio", "SELECT CONCAT(meta_key,'=',meta_value) FROM wp_postmeta WHERE post_id=15 AND meta_key NOT IN ('_edit_lock') ORDER BY meta_id");

    // editpost of a post: visibility, tags (comma input) and categories, custom field,
    // sticky, a new slug, and a link to an attachment page fixed by _fix_attachment_links().
    let n = nonce(&p.rs, &p.cookies, 1, "update-post_1");
    let content = "Hello <a href=\"http://127.0.0.1:8081/?attachment_id=6\" rel=\"attachment wp-att-6\">image</a> world";
    let body = format!(
        "_wpnonce={n}&action=editpost&post_ID=1&post_type=post&post_author=1&original_post_status=publish&post_title=Edited&content={}&excerpt=Ex&post_name=edited-slug&visibility=public&sticky=sticky&tax_input%5Bpost_tag%5D={}&post_category%5B%5D=0&post_category%5B%5D=1&metakeyinput=my_field&metavalue=my+value&comment_status=open&ping_status=open&trackback_url=&save=Update",
        enc(content),
        enc("alpha, brand-new tag,2024")
    );
    p.post("editpost", "wp-admin/post.php", "", &body);
    p.same_sql("editpost", &format!("SELECT {POST_COLS} FROM wp_posts WHERE ID=1"));
    p.same_sql("editpost", "SELECT post_content FROM wp_posts WHERE ID=1");
    p.same_sql("editpost", "SELECT CONCAT(meta_key,'=',meta_value) FROM wp_postmeta WHERE post_id=1 AND meta_key NOT IN ('_edit_lock') ORDER BY meta_id");
    p.same_sql("editpost", "SELECT CONCAT(t.name,'/',tt.taxonomy) FROM wp_term_relationships tr JOIN wp_term_taxonomy tt USING (term_taxonomy_id) JOIN wp_terms t USING (term_id) WHERE tr.object_id=1 ORDER BY t.name");
    p.same_sql("editpost", "SELECT option_value FROM wp_options WHERE option_name='sticky_posts'");

    // editpost of a wp_navigation post (classic screen) going private.
    let n = nonce(&p.rs, &p.cookies, 1, "update-post_4");
    let body = format!("_wpnonce={n}&action=editpost&post_ID=4&post_type=wp_navigation&post_title=Nav&visibility=private&publish=Publish");
    p.post("editpost-nav", "wp-admin/post.php", "", &body);
    p.same_sql("editpost-nav", &format!("SELECT {POST_COLS} FROM wp_posts WHERE ID=4"));

    // action=post without post_ID: write_post() → wp_insert_post().
    let n = nonce(&p.rs, &p.cookies, 1, "add-post");
    let body = format!("_wpnonce={n}&action=post&post_type=post&post_title=Written&content=Body&post_status=draft&metakeyinput=wkey&metavalue=wval");
    p.post("write_post", "wp-admin/post.php", "", &body);
    p.same_sql("write_post", &format!("SELECT {POST_COLS} FROM wp_posts ORDER BY ID DESC LIMIT 1"));
    p.same_sql("write_post", "SELECT CONCAT(meta_key,'=',meta_value) FROM wp_postmeta WHERE post_id=(SELECT MAX(ID) FROM wp_posts) AND meta_key NOT IN ('_edit_lock') ORDER BY meta_id");
}

#[test]
fn quickdraft_flow() {
    let Some(p) = pair_cmp("rf_test_adminc_qd", 1) else { return };
    if !php_available() {
        return;
    }
    let insert = "INSERT INTO wp_posts (ID, post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_name, to_ping, pinged, post_modified, post_modified_gmt, post_content_filtered, post_type) VALUES (9000, 1, '2025-01-01 00:00:00', '0000-00-00 00:00:00', '', 'Auto Draft', '', 'auto-draft', 'open', 'open', '', '', '', '2025-01-01 00:00:00', '0000-00-00 00:00:00', '', 'post')";
    for app in [&p.rs, &p.ph] {
        let ctx = rf_core::Ctx::new(app.clone(), rf_core::Request::get("/"));
        ctx.db().query(insert, ()).expect("insert auto-draft");
    }
    // The draft's date is the save time.
    let norm = |s: &str| regex::Regex::new(r#"<time datetime="[^"]+">"#).unwrap().replace_all(&lock_norm(s), "<time>").into_owned();
    // Bad nonce: the error form.
    let (rs, ph) = p.post("quickdraft-nonce", "wp-admin/post.php", "", "action=post-quickdraft-save&post_ID=9000&_wpnonce=bad&post_title=x");
    assert_same("quickdraft-nonce", &norm(&rs.body), &norm(&ph.body));
    let n = nonce(&p.rs, &p.cookies, 1, "add-post");
    // Empty title and content.
    let (rs, ph) = p.post("quickdraft-empty", "wp-admin/post.php", "", &format!("action=post-quickdraft-save&post_ID=9000&_wpnonce={n}&post_title=+&content="));
    assert_same("quickdraft-empty", &norm(&rs.body), &norm(&ph.body));
    // A draft (content wrapped in a paragraph block).
    let (rs, ph) = p.post(
        "quickdraft",
        "wp-admin/post.php",
        "",
        &format!("action=post-quickdraft-save&post_ID=9000&post_type=post&_wpnonce={n}&post_title={}&content={}", enc("Quick idea"), enc("First line\r\nSecond line")),
    );
    assert_same("quickdraft", &norm(&rs.body), &norm(&ph.body));
    p.same_sql("quickdraft", &format!("SELECT {POST_COLS} FROM wp_posts WHERE ID=9000"));
    p.same_sql("quickdraft", "SELECT post_content FROM wp_posts WHERE ID=9000");
}

#[test]
fn post_heartbeat_filters() {
    let Some(p) = pair_cmp("rf_test_adminc_hb", 1) else { return };
    if !php_available() {
        return;
    }
    let hb = nonce(&p.rs, &p.cookies, 1, "heartbeat-nonce");
    let up = nonce(&p.rs, &p.cookies, 1, "update-post_48");
    let norm = |s: &str| {
        let s = normalize(s);
        let s = regex::Regex::new(r#""server_time":\d+"#).unwrap().replace_all(&s, "\"server_time\":T").into_owned();
        let s = regex::Regex::new(r"saved at \d+:\d+:\d+ [ap]m").unwrap().replace_all(&s, "saved at TIME").into_owned();
        regex::Regex::new(r#""new_lock":"\d+:1""#).unwrap().replace_all(&s, "\"new_lock\":\"L\"").into_owned()
    };
    for (what, data) in [
        ("locks", "data%5Bwp-refresh-post-lock%5D%5Bpost_id%5D=6&data%5Bwp-refresh-post-lock%5D%5Block%5D=1&data%5Bwp-check-locked-posts%5D%5B%5D=post-6&data%5Bwp-check-locked-posts%5D%5B%5D=post-7".to_string()),
        ("nonces", "data%5Bwp-refresh-post-nonces%5D%5Bpost_id%5D=6&data%5Bwp-refresh-metabox-loader-nonces%5D%5Bpost_id%5D=6".to_string()),
        ("nonces-zero", "data%5Bwp-refresh-post-nonces%5D%5Bpost_id%5D=0".to_string()),
        (
            "autosave",
            format!(
                "data%5Bwp_autosave%5D%5Bpost_id%5D=48&data%5Bwp_autosave%5D%5B_wpnonce%5D={up}&data%5Bwp_autosave%5D%5Bpost_type%5D=post&data%5Bwp_autosave%5D%5Bpost_title%5D=Autosaved&data%5Bwp_autosave%5D%5Bcontent%5D=Draft+body"
            ),
        ),
        ("autosave-bad-nonce", "data%5Bwp_autosave%5D%5Bpost_id%5D=48&data%5Bwp_autosave%5D%5B_wpnonce%5D=bad".to_string()),
    ] {
        let body = format!("action=heartbeat&_nonce={hb}&screen_id=post&has_focus=true&interval=60&{data}");
        let (rs, ph) = p.post(what, "wp-admin/admin-ajax.php", "", &body);
        assert_same(&format!("heartbeat-{what}"), &norm(&rs.body), &norm(&ph.body));
    }
    p.same_sql("autosave", "SELECT CONCAT_WS('|', post_title, post_content, post_type, post_status, post_name) FROM wp_posts WHERE post_parent=48 OR ID=48 ORDER BY ID");
}
