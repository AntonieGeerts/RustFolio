//! Differential tests: nav-menu.php / nav-menu-template.php (`wp_nav_menu()`, menu item
//! classes by context, `Walker_Nav_Menu`, menu/location API, menu writes) vs PHP.

mod common;
use common::*;
use rf_core::{Ctx, Value, json};
use rf_widgets::{nav_menu, nav_menu_template};

const SEED: &str = r#"
$menu = wp_create_nav_menu( 'Main' );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Home', 'menu-item-url' => home_url( '/' ), 'menu-item-status' => 'publish' ) );
$p = wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => 2, 'menu-item-status' => 'publish' ) );
$c = wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Child <em>link</em>', 'menu-item-url' => 'https://example.com/child', 'menu-item-parent-id' => $p, 'menu-item-status' => 'publish', 'menu-item-target' => '_blank', 'menu-item-attr-title' => 'Go', 'menu-item-classes' => 'special x', 'menu-item-xfn' => 'friend', 'menu-item-description' => 'Desc' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Grandchild', 'menu-item-url' => '/?p=1', 'menu-item-parent-id' => $c, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => 1, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'post', 'menu-item-type' => 'post_type', 'menu-item-object-id' => 1, 'menu-item-status' => 'publish', 'menu-item-title' => 'Hello override' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Privacy', 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => 3, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Draft item', 'menu-item-url' => '/x', 'menu-item-status' => 'draft' ) );
$empty = wp_create_nav_menu( 'Empty <b>menu</b>' );
$second = wp_create_nav_menu( 'Second' );
wp_update_nav_menu_item( $second, 0, array( 'menu-item-title' => 'Only', 'menu-item-url' => 'http://127.0.0.1:8081/?page_id=2', 'menu-item-status' => 'publish' ) );
set_theme_mod( 'nav_menu_locations', array( 'primary' => $second, 'gone' => $menu ) );
echo $menu;
"#;

const PHP_PRELUDE: &str = "register_nav_menus( array( 'primary' => 'Primary Menu', 'footer' => 'Footer <b>Menu</b>' ) );";

fn rust_prelude(ctx: &Ctx) {
    nav_menu::register_nav_menus(ctx, &[("primary", "Primary Menu"), ("footer", "Footer <b>Menu</b>")]);
}

fn ret(ctx: &Ctx, v: Value) {
    match v {
        Value::Bool(false) => ctx.echo("|false"),
        v => ctx.echo(&format!("|{}", rf_core::php::to_php_string(&v))),
    }
}

fn menu_cases() -> Vec<Case> {
    let calls: Vec<(&str, Value)> = vec![
        ("array( 'menu' => 'Main' )", json!({"menu": "Main"})),
        ("array( 'menu' => 'main' )", json!({"menu": "main"})),
        (
            "array( 'menu' => 'Main', 'container' => 'nav', 'container_class' => 'c', 'container_id' => 'cid', 'container_aria_label' => 'Primary', 'menu_class' => 'm', 'menu_id' => 'mid', 'before' => '<i>', 'after' => '</i>', 'link_before' => '[', 'link_after' => ']' )",
            json!({"menu": "Main", "container": "nav", "container_class": "c", "container_id": "cid", "container_aria_label": "Primary", "menu_class": "m", "menu_id": "mid", "before": "<i>", "after": "</i>", "link_before": "[", "link_after": "]"}),
        ),
        ("array( 'menu' => 'Main', 'depth' => 1 )", json!({"menu": "Main", "depth": 1})),
        ("array( 'menu' => 'Main', 'depth' => 2, 'item_spacing' => 'discard', 'container' => false )", json!({"menu": "Main", "depth": 2, "item_spacing": "discard", "container": false})),
        ("array( 'menu' => 'Main', 'depth' => -1, 'item_spacing' => 'bogus', 'container' => 'span' )", json!({"menu": "Main", "depth": -1, "item_spacing": "bogus", "container": "span"})),
        ("array( 'menu' => 'Main', 'items_wrap' => '<ol class=\"%2$s\">%3$s</ol>' )", json!({"menu": "Main", "items_wrap": "<ol class=\"%2$s\">%3$s</ol>"})),
        ("array( 'theme_location' => 'primary' )", json!({"theme_location": "primary"})),
        ("array( 'theme_location' => 'footer' )", json!({"theme_location": "footer"})),
        ("array( 'theme_location' => 'footer', 'fallback_cb' => '' )", json!({"theme_location": "footer", "fallback_cb": ""})),
        ("array( 'theme_location' => 'footer', 'echo' => false, 'menu_class' => 'pm', 'container' => 'nav' )", json!({"theme_location": "footer", "echo": false, "menu_class": "pm", "container": "nav"})),
        ("array( 'menu' => 'Empty <b>menu</b>' )", json!({"menu": "Empty <b>menu</b>"})),
        ("array()", json!({})),
        ("array( 'menu' => 'Second', 'echo' => false )", json!({"menu": "Second", "echo": false})),
    ];
    calls
        .into_iter()
        .map(|(p, r)| case(&format!("$r = wp_nav_menu( {p} ); echo '|', false === $r ? 'false' : ( null === $r ? '' : $r );"), move |ctx| ret(ctx, nav_menu_template::wp_nav_menu(ctx, &r))))
        .collect()
}

fn api_cases() -> Vec<Case> {
    vec![
        case("echo json_encode( get_registered_nav_menus(), JSON_UNESCAPED_SLASHES ), json_encode( get_nav_menu_locations() );", |ctx| {
            ctx.echo(&serde_json::to_string(&nav_menu::get_registered_nav_menus(ctx)).unwrap());
            ctx.echo(&serde_json::to_string(&nav_menu::get_nav_menu_locations(ctx)).unwrap());
        }),
        case("echo var_export( has_nav_menu( 'primary' ), true ), var_export( has_nav_menu( 'footer' ), true ), wp_get_nav_menu_name( 'primary' ), '|', wp_get_nav_menu_name( 'footer' );", |ctx| {
            ctx.echo(if nav_menu::has_nav_menu(ctx, "primary") { "true" } else { "false" });
            ctx.echo(if nav_menu::has_nav_menu(ctx, "footer") { "true" } else { "false" });
            ctx.echo(&nav_menu::wp_get_nav_menu_name(ctx, "primary"));
            ctx.echo("|");
            ctx.echo(&nav_menu::wp_get_nav_menu_name(ctx, "footer"));
        }),
        case("foreach ( wp_get_nav_menus() as $m ) { echo $m->name, ':', $m->slug, ':', $m->count, ';'; }", |ctx| {
            for m in nav_menu::wp_get_nav_menus(ctx, &json!({})) {
                ctx.echo(&format!("{}:{}:{};", m.name, m.slug, m.count));
            }
        }),
        case("echo var_export( is_nav_menu( 'Main' ), true ), var_export( is_nav_menu( 'zzz' ), true ), var_export( is_nav_menu( 1 ), true );", |ctx| {
            for v in [json!("Main"), json!("zzz"), json!(1)] {
                ctx.echo(if nav_menu::is_nav_menu(ctx, &v) { "true" } else { "false" });
            }
        }),
        case(
            "foreach ( wp_get_nav_menu_items( 'Main' ) as $i ) { echo json_encode( array( $i->ID, $i->db_id, $i->menu_item_parent, $i->object_id, $i->object, $i->type, $i->type_label, $i->title, $i->url, $i->target, $i->attr_title, $i->description, $i->classes, $i->xfn, $i->menu_order, $i->post_status, isset( $i->_invalid ) ? $i->_invalid : null ), JSON_UNESCAPED_SLASHES ), \"\\n\"; }",
            |ctx| {
                for i in nav_menu::wp_get_nav_menu_items(ctx, &json!("Main"), &json!({})).unwrap_or_default() {
                    let keys = ["ID", "db_id", "menu_item_parent", "object_id", "object", "type", "type_label", "title", "url", "target", "attr_title", "description", "classes", "xfn", "menu_order", "post_status", "_invalid"];
                    let row: Vec<Value> = keys.iter().map(|k| i.get(*k).cloned().unwrap_or(Value::Null)).collect();
                    ctx.echo(&serde_json::to_string(&row).unwrap().replace("\\/", "/"));
                    ctx.echo("\n");
                }
            },
        ),
        case("$items = wp_get_nav_menu_items( 'Main', array( 'output' => ARRAY_A, 'output_key' => 'menu_order', 'nopaging' => true ) ); echo count( $items );", |ctx| {
            ctx.echo(&nav_menu::wp_get_nav_menu_items(ctx, &json!("Main"), &json!({"output": "ARRAY_A", "output_key": "menu_order", "nopaging": true})).map(|v| v.len()).unwrap_or(0).to_string());
        }),
    ]
}

#[test]
fn nav_menu_rendering() {
    let db = "rf_test_widgets_navmenu";
    let Some((app, _)) = app_seeded(db, SEED) else { return };
    for uri in ["/", "/?page_id=2", "/?cat=1", "/?p=1", "/?page_id=3"] {
        compare(&format!("wp_nav_menu {uri}"), &app, db, uri, 0, true, PHP_PRELUDE, rust_prelude, &menu_cases());
    }
    compare("nav menu api", &app, db, "/", 1, false, PHP_PRELUDE, rust_prelude, &api_cases());
}

const DUMP: &str = r#"
foreach ( wp_get_nav_menus() as $m ) {
	echo 'MENU ', $m->term_id, ' ', $m->name, ' ', $m->slug, ' ', $m->count, ' ', $m->description, "\n";
	foreach ( (array) wp_get_nav_menu_items( $m->term_id, array( 'post_status' => 'any' ) ) as $i ) {
		echo '  ', json_encode( array( $i->ID, $i->menu_item_parent, $i->object_id, $i->object, $i->type, $i->title, $i->url, $i->target, $i->attr_title, $i->description, $i->classes, $i->xfn, $i->menu_order, $i->post_status, $i->post_name, $i->post_title, $i->post_excerpt, $i->post_content, $i->post_type, get_post_meta( $i->ID ) ), JSON_UNESCAPED_SLASHES ), "\n";
	}
}
echo json_encode( get_theme_mod( 'nav_menu_locations' ) );
"#;

#[test]
fn nav_menu_writes() {
    let db_r = "rf_test_widgets_navwrite_r";
    let db_p = "rf_test_widgets_navwrite_p";
    let Some((app, _)) = app_seeded(db_r, "") else { return };
    let Some(_) = app_seeded(db_p, "") else { return };
    let php_out = php_eval(
        db_p,
        1,
        r#"
$m = wp_create_nav_menu( 'Writes' );
$dup = wp_create_nav_menu( 'Writes' );
echo is_wp_error( $dup ) ? $dup->get_error_message() : 'no error', "\n";
$a = wp_update_nav_menu_item( $m, 0, array( 'menu-item-title' => 'Custom <b>A</b>', 'menu-item-url' => 'https://example.com/a?x=1&y=2', 'menu-item-status' => 'publish', 'menu-item-classes' => 'one two', 'menu-item-xfn' => 'me', 'menu-item-target' => '_blank', 'menu-item-attr-title' => 'T', 'menu-item-description' => 'D' ) );
$b = wp_update_nav_menu_item( $m, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => 2, 'menu-item-parent-id' => $a, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $m, 0, array( 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => 1, 'menu-item-position' => 7 ) );
wp_update_nav_menu_item( $m, $a, array( 'menu-item-title' => 'Renamed', 'menu-item-url' => 'https://example.com/b', 'menu-item-status' => 'publish' ) );
$bad = wp_update_nav_menu_item( 9999, 0, array() );
echo is_wp_error( $bad ) ? $bad->get_error_code() : 'ok', "\n";
$bad = wp_update_nav_menu_item( $m, 1, array() );
echo is_wp_error( $bad ) ? $bad->get_error_code() : 'ok', "\n";
wp_update_nav_menu_object( $m, array( 'menu-name' => 'Writes 2', 'description' => 'Desc' ) );
$gone = wp_create_nav_menu( 'Gone' );
wp_update_nav_menu_item( $gone, 0, array( 'menu-item-title' => 'X', 'menu-item-url' => '/x', 'menu-item-status' => 'publish' ) );
var_export( wp_delete_nav_menu( $gone ) );
echo "\n";
set_theme_mod( 'nav_menu_locations', array( 'primary' => $m ) );
"#,
    );
    let ctx = front_ctx(&app, "/", 1);
    let mut out = String::new();
    let m = nav_menu::wp_create_nav_menu(&ctx, "Writes").expect("menu");
    match nav_menu::wp_create_nav_menu(&ctx, "Writes") {
        Err(e) => out.push_str(&format!("{}\n", e.get_error_message())),
        Ok(_) => out.push_str("no error\n"),
    }
    let a = nav_menu::wp_update_nav_menu_item(&ctx, m, 0, &json!({"menu-item-title": "Custom <b>A</b>", "menu-item-url": "https://example.com/a?x=1&y=2", "menu-item-status": "publish", "menu-item-classes": "one two", "menu-item-xfn": "me", "menu-item-target": "_blank", "menu-item-attr-title": "T", "menu-item-description": "D"}), true).expect("a");
    nav_menu::wp_update_nav_menu_item(&ctx, m, 0, &json!({"menu-item-object": "page", "menu-item-type": "post_type", "menu-item-object-id": 2, "menu-item-parent-id": a, "menu-item-status": "publish"}), true).expect("b");
    nav_menu::wp_update_nav_menu_item(&ctx, m, 0, &json!({"menu-item-object": "category", "menu-item-type": "taxonomy", "menu-item-object-id": 1, "menu-item-position": 7}), true).expect("c");
    nav_menu::wp_update_nav_menu_item(&ctx, m, a, &json!({"menu-item-title": "Renamed", "menu-item-url": "https://example.com/b", "menu-item-status": "publish"}), true).expect("update");
    for (menu, item) in [(9999u64, 0u64), (m, 1)] {
        match nav_menu::wp_update_nav_menu_item(&ctx, menu, item, &json!({}), true) {
            Err(e) => out.push_str(&format!("{}\n", e.get_error_code())),
            Ok(_) => out.push_str("ok\n"),
        }
    }
    nav_menu::wp_update_nav_menu_object(&ctx, m, &json!({"menu-name": "Writes 2", "description": "Desc"})).expect("rename");
    let gone = nav_menu::wp_create_nav_menu(&ctx, "Gone").expect("gone");
    nav_menu::wp_update_nav_menu_item(&ctx, gone, 0, &json!({"menu-item-title": "X", "menu-item-url": "/x", "menu-item-status": "publish"}), true).expect("x");
    out.push_str(match nav_menu::wp_delete_nav_menu(&ctx, &json!(gone)) {
        Ok(true) => "true",
        Ok(false) => "false",
        Err(_) => "WP_Error",
    });
    out.push('\n');
    let _ = rf_theme::set_theme_mod(&ctx, "nav_menu_locations", json!({"primary": m}));
    assert_eq!(out, php_out, "write results");
    let dump_r = php_eval(db_r, 1, DUMP);
    let dump_p = php_eval(db_p, 1, DUMP);
    assert!(dump_p.contains("Writes 2"), "php dump: {dump_p}");
    if dump_r != dump_p {
        panic!("DB state differs\n--- rust-written ---\n{dump_r}\n--- php-written ---\n{dump_p}");
    }
}
