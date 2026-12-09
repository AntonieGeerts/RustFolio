//! Comment pagination / navigation on a singular post with several comment pages, compared
//! with real WordPress (`$wp_query` set up as `comments_template()` leaves it:
//! `max_num_comment_pages` and the `cpage` query var), under plain and pretty permalinks
//! and both `default_comments_page` settings.

mod common;

use common::*;
use rf_core::{Value, json};
use rf_rewrite::nav;
use rf_rewrite::query::{QueriedObject, SimpleQuery};
use std::rc::Rc;

const PHP: &str = r#"
$post = get_post( 10 );
$GLOBALS['post'] = $post;
$q = $GLOBALS['wp_query'];
$q->is_singular = true; $q->is_single = true; $q->post = $post; $q->posts = array( $post ); $q->post_count = 1;
$q->queried_object = $post; $q->queried_object_id = 10;
$q->max_num_comment_pages = $MAX;
$q->set( 'cpage', $CPAGE );
$_SERVER['REQUEST_URI'] = '/second-post/';
$o = array(
    'pagenum_1' => get_comments_pagenum_link( 1 ),
    'pagenum_1_max' => get_comments_pagenum_link( 1, $MAX ),
    'pagenum_2' => get_comments_pagenum_link( 2 ),
    'pagenum_max' => get_comments_pagenum_link( $MAX, $MAX ),
    'next' => get_next_comments_link(),
    'next_label' => get_next_comments_link( 'Newer & <b>more</b>' ),
    'next_explicit' => get_next_comments_link( '', 0, 1 ),
    'prev' => get_previous_comments_link(),
    'prev_explicit' => get_previous_comments_link( 'Back &amp; forth', 3 ),
    'paginate' => paginate_comments_links( array( 'echo' => false ) ),
    'paginate_array' => paginate_comments_links( array( 'echo' => false, 'type' => 'array', 'prev_next' => false ) ),
    'paginate_list' => paginate_comments_links( array( 'echo' => false, 'type' => 'list', 'add_fragment' => '' ) ),
    'nav' => get_the_comments_navigation(),
    'nav_args' => get_the_comments_navigation( array( 'prev_text' => 'Old', 'next_text' => 'New', 'screen_reader_text' => 'Cmts', 'class' => 'cn' ) ),
    'pagination' => get_the_comments_pagination(),
    'pagination_args' => get_the_comments_pagination( array( 'type' => 'array', 'aria_label' => 'Pages', 'mid_size' => 0 ) ),
);
echo "\n", json_encode( $o );
"#;

fn run(db: &str, structure: &str, dcp: &str, max: u64, cpage: i64) {
    if !available() {
        return;
    }
    let mut sql = content_sql();
    sql.push(set_option("permalink_structure", structure));
    sql.push(set_option("rewrite_rules", ""));
    sql.push(set_option("page_comments", "1"));
    sql.push(set_option("default_comments_page", dcp));
    let app = app(db, &sql);
    let code = PHP.replace("$MAX", &max.to_string()).replace("$CPAGE", &cpage.to_string());
    let expected = php_json(db, &code);
    let ctx = ctx(&app, "/second-post/");
    let post = rf_models::posts::get_post(&ctx, 10).unwrap().unwrap();
    let mut qv = rf_core::Map::new();
    qv.insert("cpage".into(), json!(cpage));
    let q = SimpleQuery {
        is_singular: true,
        is_single: true,
        post: Some(post.clone()),
        post_count: 1,
        queried_object: QueriedObject::Post(post.clone()),
        queried_object_id: 10,
        max_num_comment_pages: max,
        query_vars: qv,
        ..Default::default()
    };
    rf_rewrite::query::set_main_query(&ctx, Rc::new(q));
    rf_rewrite::query::set_current_post(&ctx, Some(post));
    let o = |v: Option<String>| v.map(Value::String).unwrap_or(Value::Null);
    let got = json!({
        "pagenum_1": nav::get_comments_pagenum_link(&ctx, 1, 0),
        "pagenum_1_max": nav::get_comments_pagenum_link(&ctx, 1, max as i64),
        "pagenum_2": nav::get_comments_pagenum_link(&ctx, 2, 0),
        "pagenum_max": nav::get_comments_pagenum_link(&ctx, max as i64, max as i64),
        "next": o(nav::get_next_comments_link(&ctx, "", 0, None)),
        "next_label": o(nav::get_next_comments_link(&ctx, "Newer & <b>more</b>", 0, None)),
        "next_explicit": o(nav::get_next_comments_link(&ctx, "", 0, Some(1))),
        "prev": o(nav::get_previous_comments_link(&ctx, "", None)),
        "prev_explicit": o(nav::get_previous_comments_link(&ctx, "Back &amp; forth", Some(3))),
        "paginate": nav::paginate_comments_links(&ctx, &json!({"echo": false})),
        "paginate_array": nav::paginate_comments_links(&ctx, &json!({"echo": false, "type": "array", "prev_next": false})),
        "paginate_list": nav::paginate_comments_links(&ctx, &json!({"echo": false, "type": "list", "add_fragment": ""})),
        "nav": nav::get_the_comments_navigation(&ctx, &Value::Null),
        "nav_args": nav::get_the_comments_navigation(&ctx, &json!({"prev_text": "Old", "next_text": "New", "screen_reader_text": "Cmts", "class": "cn"})),
        "pagination": nav::get_the_comments_pagination(&ctx, &Value::Null),
        "pagination_args": nav::get_the_comments_pagination(&ctx, &json!({"type": "array", "aria_label": "Pages", "mid_size": 0})),
    });
    let mut failures = Vec::new();
    for (k, v) in expected.as_object().unwrap() {
        if v != &got[k] {
            failures.push(format!("{structure} {dcp} max={max} cpage={cpage} [{k}]\n  php:  {v}\n  rust: {}", got[k]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn comments_nav_plain_oldest() {
    run("rf_test_rewrite_cnav_plain_old", "", "oldest", 4, 2);
}

#[test]
fn comments_nav_plain_newest() {
    run("rf_test_rewrite_cnav_plain_new", "", "newest", 5, 5);
}

#[test]
fn comments_nav_pretty_oldest() {
    run("rf_test_rewrite_cnav_pretty_old", "/%postname%/", "oldest", 7, 4);
}

#[test]
fn comments_nav_pretty_newest() {
    run("rf_test_rewrite_cnav_pretty_new", "/%year%/%postname%", "newest", 3, 1);
}

#[test]
fn comments_nav_single_page() {
    run("rf_test_rewrite_cnav_single", "/%postname%/", "oldest", 1, 0);
}
