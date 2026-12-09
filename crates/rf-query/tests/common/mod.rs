//! Shared helpers for the PHP-differential tests: a fresh copy of `wp_ref` populated by a
//! PHP fixture (run through the reference WordPress with `RF_WP_DB`), and a runner for PHP
//! snippets against the same database. Tests skip when MySQL or PHP is unavailable.
#![allow(dead_code)]

use rf_core::{App, Ctx, Request, Value};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

/// Fixture shared by the tests: users, categories, tags, posts, pages, an attachment and
/// comments. Prints the created IDs as JSON.
pub const FIXTURE: &str = r#"
$ids = [];
$bob = wp_insert_user(['user_login'=>'bob','user_pass'=>'x','user_nicename'=>'bob-b','display_name'=>'Bob B','nickname'=>'bobby','role'=>'author','user_email'=>'bob@example.com']);
$ids['bob'] = $bob;
$ca = wp_insert_term('Cat A','category',['slug'=>'cat-a','description'=>'All about A']);
$cb = wp_insert_term('Cat B','category',['slug'=>'cat-b','parent'=>$ca['term_id'],'description'=>'B desc']);
$cc = wp_insert_term('Empty Cat','category',['slug'=>'empty-cat']);
$t1 = wp_insert_term('Tag One','post_tag',['slug'=>'tag-one']);
$t2 = wp_insert_term('Tag Two','post_tag',['slug'=>'tag-two','description'=>'Second tag']);
$ids['cat_a']=$ca['term_id']; $ids['cat_b']=$cb['term_id']; $ids['cat_empty']=$cc['term_id']; $ids['tag_one']=$t1['term_id']; $ids['tag_two']=$t2['term_id'];
$mk = function($title,$date,$extra=[]) { return wp_insert_post(array_merge(['post_title'=>$title,'post_content'=>"Content of $title",'post_status'=>'publish','post_date'=>$date,'post_author'=>1],$extra)); };
$ids['p1'] = $mk('Alpha apple','2025-01-15 10:00:00',['post_content'=>'apple banana split','post_excerpt'=>'An excerpt']);
wp_set_post_terms($ids['p1'],[$ca['term_id']],'category'); wp_set_post_terms($ids['p1'],['tag-one'],'post_tag');
$ids['p2'] = $mk('Beta banana','2025-02-20 11:30:00',['post_author'=>$bob]);
wp_set_post_terms($ids['p2'],[$cb['term_id']],'category'); wp_set_post_terms($ids['p2'],['tag-one','tag-two'],'post_tag');
$ids['p3'] = $mk('Gamma cherry','2025-02-21 09:15:00');
wp_set_post_terms($ids['p3'],[$ca['term_id']],'category'); set_post_format($ids['p3'],'aside');
$ids['p4'] = $mk('Delta private','2024-12-31 23:00:00',['post_status'=>'private']);
$ids['p5'] = $mk('Draft thing','2025-01-01 00:00:00',['post_status'=>'draft']);
$ids['p6'] = $mk('Epsilon multi','2025-03-01 08:00:00',['post_content'=>"Page one<!--nextpage-->Page two<!--more-->rest",'post_author'=>$bob,'post_name'=>'epsilon-multi']);
$ids['p7'] = $mk('Protected one','2025-03-02 08:00:00',['post_password'=>'secret']);
stick_post($ids['p3']);
$ids['parent'] = $mk('Parent Page','2025-01-02 00:00:00',['post_type'=>'page','menu_order'=>2,'post_name'=>'parent-page']);
$ids['child'] = $mk('Child Page','2025-01-03 00:00:00',['post_type'=>'page','post_parent'=>$ids['parent'],'menu_order'=>1,'post_name'=>'child-page']);
$ids['grandchild'] = $mk('Grandchild Page','2025-01-04 00:00:00',['post_type'=>'page','post_parent'=>$ids['child'],'post_name'=>'grandchild']);
$ids['att'] = wp_insert_attachment(['post_title'=>'pic','post_mime_type'=>'image/jpeg','post_status'=>'inherit','post_date'=>'2025-01-16 00:00:00'],'pic.jpg',$ids['p1']);
$ids['c1'] = wp_insert_comment(['comment_post_ID'=>$ids['p6'],'comment_content'=>'First!','comment_approved'=>1,'comment_date'=>'2025-03-03 10:00:00','comment_date_gmt'=>'2025-03-03 10:00:00','comment_author'=>'Ann']);
$ids['c2'] = wp_insert_comment(['comment_post_ID'=>$ids['p1'],'comment_content'=>'Nice','comment_approved'=>1,'comment_date'=>'2025-03-04 10:00:00','comment_date_gmt'=>'2025-03-04 10:00:00','comment_author'=>'Ben']);
update_post_meta($ids['p1'],'price','10'); update_post_meta($ids['p2'],'price','9'); update_post_meta($ids['p3'],'price','100');
update_post_meta($ids['p1'],'color','red'); update_post_meta($ids['p2'],'color','blue');
$ids['future'] = $mk('Future post','2030-01-01 00:00:00',['post_status'=>'future']);
$ids['pending'] = $mk('Pending one','2025-01-05 00:00:00',['post_status'=>'pending','post_author'=>$bob]);
$ids['trash'] = $mk('Trashed one','2025-01-06 00:00:00',['post_status'=>'trash']);
$ids['closed'] = $mk('Closed comments','2024-11-10 12:00:00',['comment_status'=>'closed','ping_status'=>'closed','menu_order'=>3]);
echo json_encode($ids);
"#;

pub fn db_available() -> bool {
    let cfg = rf_core::testing::test_config(rf_core::testing::REFERENCE_DB);
    rf_core::Db::connect(&cfg)
        .and_then(|db| db.get_var("SELECT 1", ()))
        .is_ok()
}

pub fn php_available() -> bool {
    Path::new(WP_PHP).exists()
        && Command::new("php")
            .arg("-v")
            .output()
            .is_ok_and(|o| o.status.success())
}

/// Run PHP `code` in the reference WordPress against database `db` (as user `user`, 0 = none).
pub fn php(db: &str, user: u64, code: &str) -> String {
    let mut c = Command::new(WP_PHP);
    c.arg(code).env("RF_WP_DB", db);
    if user > 0 {
        c.env("WP_USER", user.to_string());
    }
    let out = c.output().expect("run wp-php");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        panic!(
            "wp-php failed: {}\n{}",
            String::from_utf8_lossy(&out.stderr),
            stdout
        );
    }
    stdout
}

/// Run PHP code that echoes JSON and decode it.
pub fn php_json(db: &str, user: u64, code: &str) -> Value {
    let out = php(db, user, code);
    serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("bad JSON from PHP ({e}): {out}"))
}

/// Embed a JSON value in PHP code as an array literal source.
pub fn php_arg(v: &Value) -> String {
    format!(
        "json_decode(<<<'RFJSON'\n{}\nRFJSON\n, true)",
        serde_json::to_string(v).unwrap()
    )
}

/// A test app on a fresh copy of `wp_ref` with the fixture loaded. `None` = skip.
pub fn setup(name: &str) -> Option<(Arc<App>, Value)> {
    if !db_available() || !php_available() {
        eprintln!("skipping: dev MySQL or PHP unavailable");
        return None;
    }
    let mut b = rf_core::testing::test_builder(name);
    let ids = php_json(name, 1, FIXTURE);
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_models::register(&mut b);
    rf_query::register(&mut b);
    Some((b.build(), ids))
}

pub fn ctx(app: &Arc<App>, path: &str, user: u64) -> Ctx {
    let mut r = Request::get(path);
    r.host = "127.0.0.1:8081".into();
    let ctx = Ctx::new(app.clone(), r);
    ctx.set_current_user_id(user);
    ctx
}

pub fn id(ids: &Value, k: &str) -> u64 {
    ids[k].as_u64().unwrap_or_else(|| panic!("fixture id {k}"))
}
