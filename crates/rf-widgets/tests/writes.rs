//! Differential write tests: the same sequence of widget / sidebar / menu writes runs in
//! Rust on one copy of `wp_ref` and in PHP on another; the resulting database state is then
//! dumped by PHP from both copies and compared.

mod common;
use common::*;
use rf_core::json;
use rf_widgets::{api, nav_menu};

const SEED: &str = r#"
$menu = wp_create_nav_menu( 'Main' );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => 2, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Cat', 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => 1, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Custom', 'menu-item-url' => '/c', 'menu-item-status' => 'publish' ) );
update_option( 'nav_menu_options', array( 'auto_add' => array( $menu ) ) );
update_option( 'widget_search', array( 2 => array( 'title' => 'S2' ), 3 => array( 'title' => 'S3' ), '_multiwidget' => 1 ) );
update_option( 'widget_archives', array( 2 => array( 'title' => 'A2', 'count' => 0, 'dropdown' => 0 ), 3 => array( 'title' => 'A3', 'count' => 1, 'dropdown' => 0 ), '_multiwidget' => 1 ) );
update_option( 'widget_text', array( 2 => array( 'title' => 'T', 'text' => 'x', 'filter' => true, 'visual' => true ), '_multiwidget' => 1 ) );
update_option( 'sidebars_widgets', array( 'wp_inactive_widgets' => array(), 'sidebar-1' => array( 'search-2', 'archives-2', 'archives-3', 'gone-widget-9' ), 'sidebar-2' => array( 'text-2', 'search-3' ), 'array_version' => 3 ) );
$doomed = wp_insert_term( 'Doomed', 'category' );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => $doomed['term_id'], 'menu-item-status' => 'publish' ) );
echo $doomed['term_id'];
set_theme_mod( 'sidebars_widgets', array( 'time' => 1, 'data' => array( 'wp_inactive_widgets' => array(), 'sidebar-1' => array( 'search-2' ), 'footer-area' => array( 'archives-3' ), 'header' => array( 'text-2' ) ) ) );
"#;

const PHP_STEPS: &str = r#"
register_sidebar( array( 'name' => 'One', 'id' => 'sidebar-1' ) );
register_sidebar( array( 'name' => 'Two', 'id' => 'sidebar-2' ) );
register_sidebar( array( 'name' => 'Footer', 'id' => 'footer-1' ) );
$u = $GLOBALS['wp_registered_widget_updates']['search'];
$_POST = array( 'widget-search' => array( 2 => array( 'title' => ' <b>New</b> title ' ) ) );
call_user_func_array( $u['callback'], $u['params'] );
$u = $GLOBALS['wp_registered_widget_updates']['text'];
$_POST = array( 'widget-text' => array( 7 => array( 'title' => 'Seven', 'text' => "a\nb", 'filter' => 'on' ) ) );
call_user_func_array( $u['callback'], $u['params'] );
$u = $GLOBALS['wp_registered_widget_updates']['archives'];
$_POST = array( 'delete_widget' => '1', 'the-widget-id' => 'archives-3' );
call_user_func_array( $u['callback'], $u['params'] );
$_POST = array();
wp_assign_widget_to_sidebar( 'text-7', 'sidebar-1' );
wp_assign_widget_to_sidebar( 'search-3', 'footer-1' );
wp_assign_widget_to_sidebar( 'search-2', '' );
$GLOBALS['sidebars_widgets'] = wp_get_sidebars_widgets();
retrieve_widgets( true );
wp_delete_post( 2, true );
wp_delete_term( get_term_by( 'slug', 'doomed', 'category' )->term_id, 'category' );
$new = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Fresh page', 'post_status' => 'publish', 'post_content' => '' ) );
$child = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Child page', 'post_status' => 'publish', 'post_parent' => $new, 'post_content' => '' ) );
wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Draft page', 'post_status' => 'draft', 'post_content' => '' ) );
"#;

const DUMP: &str = r#"
foreach ( array( 'widget_search', 'widget_text', 'widget_archives', 'sidebars_widgets', 'nav_menu_options' ) as $o ) {
	echo $o, ' ', json_encode( get_option( $o ), JSON_UNESCAPED_SLASHES ), "\n";
}
echo 'theme mod ', json_encode( get_theme_mod( 'sidebars_widgets', 'none' ) ), "\n";
foreach ( wp_get_nav_menus() as $m ) {
	echo 'MENU ', $m->name, ' ', $m->count, "\n";
	foreach ( (array) wp_get_nav_menu_items( $m->term_id, array( 'post_status' => 'any' ) ) as $i ) {
		echo '  ', json_encode( array( $i->ID, $i->menu_item_parent, $i->object_id, $i->object, $i->type, $i->title, $i->url, $i->menu_order, $i->post_status, $i->_invalid ?? null ), JSON_UNESCAPED_SLASHES ), "\n";
	}
}
"#;

#[test]
fn widget_and_menu_writes() {
    let db_r = "rf_test_widgets_writes_r";
    let db_p = "rf_test_widgets_writes_p";
    let Some((app, doomed)) = app_seeded(db_r, SEED) else { return };
    let doomed: u64 = doomed.trim().parse().expect("term id");
    let Some(_) = app_seeded(db_p, SEED) else { return };
    php_eval(db_p, 1, PHP_STEPS);

    let ctx = front_ctx(&app, "/", 1);
    api::register_sidebar(&ctx, &json!({"name": "One", "id": "sidebar-1"}));
    api::register_sidebar(&ctx, &json!({"name": "Two", "id": "sidebar-2"}));
    api::register_sidebar(&ctx, &json!({"name": "Footer", "id": "footer-1"}));
    assert!(api::call_widget_update(&ctx, "search", &json!({"widget-search": {"2": {"title": " <b>New</b> title "}}})));
    assert!(api::call_widget_update(&ctx, "text", &json!({"widget-text": {"7": {"title": "Seven", "text": "a\nb", "filter": "on"}}})));
    assert!(api::call_widget_update(&ctx, "archives", &json!({"delete_widget": "1", "the-widget-id": "archives-3"})));
    api::wp_assign_widget_to_sidebar(&ctx, "text-7", "sidebar-1");
    api::wp_assign_widget_to_sidebar(&ctx, "search-3", "footer-1");
    api::wp_assign_widget_to_sidebar(&ctx, "search-2", "");
    api::set_sidebars_widgets_global(&ctx, api::wp_get_sidebars_widgets(&ctx));
    api::retrieve_widgets(&ctx, &json!(true));
    rf_models::posts::delete::wp_delete_post(&ctx, 2, true).expect("delete page");
    let _ = rf_models::terms::wp_delete_term(&ctx, doomed, "category", &json!({}));
    let new = rf_models::posts::insert::wp_insert_post(&ctx, &json!({"post_type": "page", "post_title": "Fresh page", "post_status": "publish", "post_content": ""}), true).expect("db").expect("insert");
    rf_models::posts::insert::wp_insert_post(&ctx, &json!({"post_type": "page", "post_title": "Child page", "post_status": "publish", "post_parent": new, "post_content": ""}), true).expect("db").expect("insert");
    rf_models::posts::insert::wp_insert_post(&ctx, &json!({"post_type": "page", "post_title": "Draft page", "post_status": "draft", "post_content": ""}), true).expect("db").expect("insert");
    let _ = nav_menu::wp_get_nav_menus(&ctx, &json!({}));

    let dump_r = php_eval(db_r, 1, DUMP);
    let dump_p = php_eval(db_p, 1, DUMP);
    assert!(dump_p.contains("Fresh page"), "php dump: {dump_p}");
    if dump_r != dump_p {
        panic!("DB state differs\n--- rust-written ---\n{dump_r}\n--- php-written ---\n{dump_p}");
    }
}
