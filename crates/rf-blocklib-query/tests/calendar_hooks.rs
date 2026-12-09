//! The calendar block's `wp_calendar_block_has_published_posts` maintenance hooks
//! (`delete_post`, `transition_post_status`) against PHP: the same post operations run on
//! two fresh copies of `wp_ref` (one per side) and the option is compared after each step.

mod common;

use rf_core::{Ctx, Request, Value};
use serde_json::json;

/// The raw option value as stored (`null` when missing).
fn raw_option(db: &str) -> Value {
    let cfg = rf_core::testing::test_config(db);
    let conn = rf_core::Db::connect(&cfg).unwrap();
    let v = conn
        .get_var("SELECT option_value FROM wp_options WHERE option_name = 'wp_calendar_block_has_published_posts'", ())
        .unwrap();
    v.map(Value::String).unwrap_or(Value::Null)
}

#[test]
fn calendar_option_maintenance() {
    if !common::db_available() || !common::php_available() {
        eprintln!("SKIP: MySQL or PHP unavailable");
        return;
    }
    let (rs_db, php_db) = ("rf_test_blocklib_query_cal_rs", "rf_test_blocklib_query_cal_php");
    let mut b = rf_core::testing::test_builder(rs_db);
    rustfolio::boot::register_all_with(&mut b, rf_blocklib_query::register);
    let app = b.build();
    drop(rf_core::testing::test_builder(php_db));

    let ctx = || {
        let ctx = Ctx::new(app.clone(), Request::get("/"));
        rustfolio::bootstrap::bootstrap(&ctx, "index.php").expect("bootstrap");
        rf_models::users::wp_set_current_user(&ctx, 1);
        ctx
    };
    let php = |code: &str| common::php(php_db, 1, code);

    // 1. First calendar render computes and stores the option.
    let c = ctx();
    assert!(rf_blocklib_query::lists::block_core_calendar_has_published_posts(&c));
    php("block_core_calendar_has_published_posts();");
    assert_eq!(raw_option(rs_db), raw_option(php_db), "after first computation");

    // 2. Trash the only published post: transition publish → trash updates the option.
    let c = ctx();
    rf_models::posts::wp_trash_post(&c, 1).unwrap();
    php("wp_trash_post( 1 );");
    assert_eq!(raw_option(rs_db), raw_option(php_db), "after trashing the published post");
    assert_eq!(raw_option(rs_db), json!(""));

    // 3. A draft does not change anything; publishing it does.
    let c = ctx();
    let id = rf_models::posts::wp_insert_post(&c, &json!({"post_title": "Draft", "post_status": "draft", "post_content": "x"}), true)
        .unwrap()
        .unwrap();
    let php_id = php("echo wp_insert_post( array( 'post_title' => 'Draft', 'post_status' => 'draft', 'post_content' => 'x' ) );");
    assert_eq!(id.to_string(), php_id.trim());
    assert_eq!(raw_option(rs_db), raw_option(php_db), "after inserting a draft");
    let c = ctx();
    rf_models::posts::wp_publish_post(&c, id).unwrap();
    php(&format!("wp_publish_post( {id} );"));
    assert_eq!(raw_option(rs_db), raw_option(php_db), "after publishing");
    assert_eq!(raw_option(rs_db), json!("1"));

    // 4. Force-deleting a published post: `delete_post` runs before the row is deleted.
    let c = ctx();
    rf_models::posts::wp_delete_post(&c, id, true).unwrap();
    php(&format!("wp_delete_post( {id}, true );"));
    assert_eq!(raw_option(rs_db), raw_option(php_db), "after force-deleting");

    // 5. The block output for logged-in users when there are no published posts.
    let markup = "<!-- wp:calendar /-->";
    let c = ctx();
    rf_core::options::update_option(&c, "wp_calendar_block_has_published_posts", json!(false), None).unwrap();
    php("update_option( 'wp_calendar_block_has_published_posts', false );");
    let c = ctx();
    let rust = rf_blocks::do_blocks(&c, markup);
    let php_out = php(&format!("echo do_blocks( {} );", common::php_str(markup)));
    common::assert_same("calendar without published posts (logged in)", &rust, &php_out);
}
