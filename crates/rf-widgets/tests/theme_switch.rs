//! Differential theme-switch test: `switch_theme()` stores `$sidebars_widgets` /
//! `$wp_registered_sidebars` (the rf-theme slots this crate fills) and the menu locations;
//! on the next request `check_theme_switched()` fires `after_switch_theme`, which runs
//! `_wp_sidebars_changed()` (retrieve_widgets / wp_map_sidebars_widgets incl. the old
//! theme's widgets) and `_wp_menus_changed()`. The same steps run in Rust and in PHP on two
//! copies of `wp_ref`; the database state is then dumped by PHP from both.

mod common;
use common::*;
use rf_core::json;
use rf_widgets::{api, nav_menu};

const SEED: &str = r#"
$menu = wp_create_nav_menu( 'Main' );
$foot = wp_create_nav_menu( 'Foot' );
update_option( 'widget_search', array( 2 => array( 'title' => 'S2' ), 3 => array( 'title' => 'S3' ), '_multiwidget' => 1 ) );
update_option( 'widget_text', array( 2 => array( 'title' => 'T', 'text' => 'x' ), '_multiwidget' => 1 ) );
update_option( 'sidebars_widgets', array( 'wp_inactive_widgets' => array(), 'sidebar-1' => array( 'search-2', 'block-2' ), 'sidebar-2' => array( 'text-2', 'block-5' ), 'footer-area' => array( 'search-3' ), 'array_version' => 3 ) );
set_theme_mod( 'nav_menu_locations', array( 'primary' => $menu, 'footer' => $foot ) );
"#;

/// What a classic theme would register before the switch (both sides).
const PHP_REGISTER: &str = "register_sidebar( array( 'name' => 'Main Sidebar', 'id' => 'sidebar-1' ) ); register_sidebar( array( 'name' => 'Second', 'id' => 'sidebar-2', 'before_widget' => '<div id=\"%1$s\">' ) ); register_sidebar( array( 'name' => 'Footer', 'id' => 'footer-area' ) ); register_nav_menus( array( 'primary' => 'Primary', 'footer' => 'Footer' ) );";

fn rust_register(ctx: &rf_core::Ctx) {
    api::register_sidebar(ctx, &json!({"name": "Main Sidebar", "id": "sidebar-1"}));
    api::register_sidebar(ctx, &json!({"name": "Second", "id": "sidebar-2", "before_widget": "<div id=\"%1$s\">"}));
    api::register_sidebar(ctx, &json!({"name": "Footer", "id": "footer-area"}));
    nav_menu::register_nav_menus(ctx, &[("primary", "Primary"), ("footer", "Footer")]);
}

const DUMP: &str = r#"
global $wpdb;
foreach ( array( 'template', 'stylesheet', 'current_theme', 'theme_switched', 'theme_switch_menu_locations', 'sidebars_widgets', 'widget_search', 'widget_text' ) as $o ) {
	echo $o, ' ', json_encode( get_option( $o ) ), "\n";
}
foreach ( $wpdb->get_results( "SELECT option_name, option_value, autoload FROM $wpdb->options WHERE option_name LIKE 'theme_mods_%' ORDER BY option_name" ) as $row ) {
	$v = maybe_unserialize( $row->option_value );
	if ( isset( $v['sidebars_widgets']['time'] ) ) {
		$v['sidebars_widgets']['time'] = 'TIME';
	}
	echo $row->option_name, ' ', $row->autoload, ' ', json_encode( $v ), "\n";
}
"#;

#[test]
fn switch_theme_maps_widgets_and_menus() {
    let db_r = "rf_test_widgets_switch_r";
    let db_p = "rf_test_widgets_switch_p";
    let Some((app, _)) = app_seeded(db_r, SEED) else { return };
    let Some(_) = app_seeded(db_p, SEED) else { return };

    // 1. Switch from the "classic" setup to Twenty Twenty-Four.
    php_eval(db_p, 1, &format!("{PHP_REGISTER} wp_get_sidebars_widgets(); switch_theme( 'twentytwentyfour' );"));
    {
        let ctx = front_ctx(&app, "/", 1);
        rust_register(&ctx);
        api::wp_get_sidebars_widgets(&ctx);
        rf_theme::switch_theme(&ctx, "twentytwentyfour").expect("switch");
    }
    // 2. The next request: check_theme_switched() on init fires after_switch_theme.
    let echo_state = "echo json_encode( wp_get_sidebars_widgets() ), json_encode( array_keys( $GLOBALS['wp_registered_sidebars'] ) ), json_encode( get_theme_mod( 'nav_menu_locations' ) );";
    let php_after = php_eval(db_p, 1, echo_state);
    let rust_after = {
        let ctx = front_ctx(&app, "/", 1);
        let sidebars: Vec<String> = api::registered_sidebars(&ctx).into_iter().map(|(k, _)| k).collect();
        format!(
            "{}{}{}",
            rf_core::util::php_json_encode(&api::wp_get_sidebars_widgets(&ctx), Default::default()),
            rf_core::util::php_json_encode(&json!(sidebars), Default::default()),
            rf_core::util::php_json_encode(&rf_theme::get_theme_mod(&ctx, "nav_menu_locations", rf_core::Value::Bool(false)), Default::default())
        )
    };
    assert_eq!(rust_after, php_after, "state after the first switch");
    let dump_r = php_eval(db_r, 1, DUMP);
    let dump_p = php_eval(db_p, 1, DUMP);
    assert!(dump_p.contains("twentytwentyfour"), "php dump: {dump_p}");
    assert_eq!(dump_r, dump_p, "DB state after switching to twentytwentyfour");

    // 3. Switch back: the old theme's stored widgets are restored by wp_map_sidebars_widgets().
    php_eval(db_p, 1, &format!("{PHP_REGISTER} wp_get_sidebars_widgets(); switch_theme( 'twentytwentyfive' );"));
    {
        let ctx = front_ctx(&app, "/", 1);
        rust_register(&ctx);
        api::wp_get_sidebars_widgets(&ctx);
        rf_theme::switch_theme(&ctx, "twentytwentyfive").expect("switch back");
    }
    let php_after = php_eval(db_p, 1, &format!("{PHP_REGISTER} {echo_state}"));
    let rust_after = {
        let ctx = front_ctx(&app, "/", 1);
        rust_register(&ctx);
        let sidebars: Vec<String> = api::registered_sidebars(&ctx).into_iter().map(|(k, _)| k).collect();
        format!(
            "{}{}{}",
            rf_core::util::php_json_encode(&api::wp_get_sidebars_widgets(&ctx), Default::default()),
            rf_core::util::php_json_encode(&json!(sidebars), Default::default()),
            rf_core::util::php_json_encode(&rf_theme::get_theme_mod(&ctx, "nav_menu_locations", rf_core::Value::Bool(false)), Default::default())
        )
    };
    assert_eq!(rust_after, php_after, "state after switching back");
    let dump_r = php_eval(db_r, 1, DUMP);
    let dump_p = php_eval(db_p, 1, DUMP);
    assert_eq!(dump_r, dump_p, "DB state after switching back");
}
