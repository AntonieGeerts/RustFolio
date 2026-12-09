//! Reviewer's differential edge cases vs PHP on the same DB copy: unusual `ref` values,
//! legacy attributes, viewport layouts / state classes, typographic presets, filters
//! registered on both sides, pretty permalinks, logged-in rendering and other block themes
//! (Twenty Twenty-Four / Twenty Twenty-Three).

mod common;
use common::*;
use rf_core::{Ctx, Value, json};

fn cases(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

const SEED: &str = r#"
$child = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Child Page', 'post_name' => 'child-page', 'post_status' => 'publish', 'post_parent' => 2, 'menu_order' => 1, 'post_content' => '' ) );
wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Zero', 'post_name' => 'zero', 'post_status' => 'publish', 'menu_order' => 5, 'post_content' => '' ) );
$draft = wp_insert_post( array( 'post_type' => 'wp_navigation', 'post_title' => 'Draft menu', 'post_name' => 'draft-menu', 'post_status' => 'draft', 'post_content' => '<!-- wp:navigation-link {"label":"Drafted","url":"/drafted"} /-->', 'post_date' => '2000-01-01 00:00:00' ) );
$nested = wp_insert_post( array( 'post_type' => 'wp_navigation', 'post_title' => 'Nested', 'post_name' => 'nested', 'post_status' => 'publish', 'post_content' => '<!-- wp:navigation-link {"label":"A","url":"/a"} /--><!-- wp:navigation {"ref":4} /-->', 'post_date' => '2000-01-01 00:00:00' ) );
$empty = wp_insert_post( array( 'post_type' => 'wp_navigation', 'post_title' => 'Empty', 'post_name' => 'empty-menu', 'post_status' => 'publish', 'post_content' => "\n\n", 'post_date' => '2000-01-01 00:00:00' ) );
$cat = wp_insert_term( 'Topics', 'category', array( 'slug' => 'topics' ) );
wp_insert_post( array( 'post_type' => 'post', 'post_title' => 'Dated', 'post_name' => 'dated', 'post_status' => 'publish', 'post_date' => '2024-03-15 10:00:00', 'post_category' => array( $cat['term_id'] ), 'post_content' => 'x' ) );
echo json_encode( array( 'child' => $child, 'cat' => $cat['term_id'], 'draft' => $draft, 'nested' => $nested, 'empty' => $empty ) );
"#;

/// Navigation edge cases (ref semantics, legacy attributes, viewport/state styles, presets).
fn nav_edge_cases() -> Vec<String> {
    cases(&[
        // `ref` resolution follows get_post(): 0 / "" → global post, "abc" / negative → none.
        "<!-- wp:navigation {\"ref\":1,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":0,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":\"\",\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":\"abc\",\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":-4,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":\"4\",\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":4.0,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":null,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"navigationMenuId\":4,\"overlayMenu\":\"never\"} /-->",
        // Unpublished menu → fallback; menu containing a navigation → nothing.
        "<!-- wp:navigation {\"ref\":7,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":8} /-->",
        "<!-- wp:navigation {\"ref\":9,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"overlayMenu\":\"never\"} --><!-- wp:navigation-link {\"label\":\"x\",\"url\":\"/x\"} /--><!-- wp:group --><div class=\"wp-block-group\"><!-- wp:navigation /--></div><!-- /wp:group --><!-- /wp:navigation -->",
        // Legacy attributes.
        "<!-- wp:navigation {\"ref\":4,\"rgbTextColor\":\"#f00\",\"rgbBackgroundColor\":\"#0f0\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"rgbTextColor\":\"#f00\",\"textColor\":\"contrast\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"isResponsive\":true,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"never\",\"customFontSize\":17,\"__unstableLocation\":\"primary\"} /-->",
        // aria-label / unique names.
        "<!-- wp:navigation {\"ref\":4,\"ariaLabel\":\"Main\",\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"ariaLabel\":\"Main\",\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"ariaLabel\":\"0\",\"overlayMenu\":\"never\"} --><!-- wp:navigation-link {\"label\":\"x\",\"url\":\"/x\"} /--><!-- /wp:navigation -->",
        // Viewport layouts and state styles (render_block @11 support-class copy).
        "<!-- wp:navigation {\"ref\":4,\"layout\":{\"type\":\"flex\",\"justifyContent\":\"center\"},\"style\":{\"@mobile\":{\"layout\":{\"orientation\":\"vertical\",\"justifyContent\":\"right\"}},\"@tablet\":{\"layout\":{\"flexWrap\":\"nowrap\"}}}} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"never\",\"style\":{\"@mobile\":{\"color\":{\"text\":\"#ff0000\"}}}} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"never\",\"style\":{\"@mobile\":{\"layout\":{\"justifyContent\":\"space-between\"},\"color\":{\"background\":\"#000\"}}}} /-->",
        // Typographic presets backcompat (render_block_data).
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"never\",\"style\":{\"typography\":{\"textDecoration\":\"var:preset|text-decoration|strikethrough\",\"fontStyle\":\"var:preset|font-style|italic\",\"fontWeight\":\"var:preset|font-weight|700\",\"textTransform\":\"var:preset|text-transform|uppercase\"}}} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"never\",\"style\":{\"typography\":{\"textDecoration\":\"strikethrough\",\"fontWeight\":400}}} /-->",
        // Overlay template part ids.
        "<!-- wp:navigation {\"ref\":4,\"overlay\":\"twentytwentyfive//header\",\"overlayMenu\":\"always\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlay\":\"twentytwentyfour//header\",\"overlayMenu\":\"always\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlay\":\"\",\"overlayMenu\":\"mobile\",\"hasIcon\":false,\"icon\":\"menu\"} /-->",
        // Items: odd ids / kinds, labels that are PHP-empty, nofollow, urldecode.
        "<!-- wp:navigation {\"overlayMenu\":\"never\"} --><!-- wp:navigation-link {\"label\":\"0\",\"url\":\"/zero\"} /--><!-- wp:navigation-link {\"label\":\"Neg\",\"id\":-2,\"kind\":\"post-type\",\"type\":\"page\",\"url\":\"/neg\"} /--><!-- wp:navigation-link {\"label\":\"Zero id\",\"id\":0,\"kind\":\"post-type\",\"url\":\"/z\"} /--><!-- wp:navigation-link {\"label\":\"Str id\",\"id\":\"2\",\"type\":\"page\",\"url\":\"/s\"} /--><!-- wp:navigation-link {\"label\":\"Tax\",\"id\":1,\"kind\":\"taxonomy\",\"type\":\"category\",\"url\":\"/?cat=1\"} /--><!-- wp:navigation-link {\"label\":\"Custom\",\"kind\":\"custom\",\"url\":\"/c\",\"nofollow\":true} /--><!-- wp:navigation-link {\"label\":\"Enc\",\"url\":\"/?q=a%2520b&r=%E2%9C%93\"} /--><!-- wp:navigation-link {\"label\":\"Enc2\",\"url\":\"/?q=a%20b\"} /--><!-- wp:navigation-link {\"label\":\"Enc3\",\"url\":\"/x%2520?a[]=%2520\"} /--><!-- /wp:navigation -->",
        "<!-- wp:navigation {\"overlayMenu\":\"never\",\"submenuVisibility\":\"click\",\"customOverlayTextColor\":\"#123\",\"customOverlayBackgroundColor\":\"#456\"} --><!-- wp:navigation-submenu {\"label\":\"Top\",\"url\":\"/top\",\"type\":\"page\",\"id\":2,\"kind\":\"post-type\",\"description\":\"D\"} --><!-- wp:navigation-link {\"label\":\"Leaf\",\"url\":\"/leaf\",\"type\":\"page\",\"id\":2,\"kind\":\"post-type\"} /--><!-- /wp:navigation-submenu --><!-- wp:navigation-submenu {\"label\":\"Only empties\"} --><!-- wp:navigation-link {\"label\":\"\"} /--><!-- /wp:navigation-submenu --><!-- /wp:navigation -->",
        "<!-- wp:navigation {\"overlayMenu\":\"never\",\"openSubmenusOnClick\":false,\"showSubmenuIcon\":true,\"overlayTextColor\":\"base\"} --><!-- wp:navigation-submenu {\"label\":\"<b>Hover</b>\",\"url\":\"/h\",\"rel\":\"me\",\"title\":\"T\",\"opensInNewTab\":true} --><!-- wp:page-list /--><!-- /wp:navigation-submenu --><!-- /wp:navigation -->",
    ])
}

#[test]
fn navigation_edge_cases() {
    let db = "rf_test_blsite_rv_nav";
    let Some((app, out)) = app_seeded_out(db, &[], SEED) else { return };
    let ids: serde_json::Value = serde_json::from_str(&out[out.rfind('{').expect("ids")..]).expect("json");
    assert_eq!((ids["draft"].as_u64(), ids["nested"].as_u64(), ids["empty"].as_u64()), (Some(7), Some(8), Some(9)), "seeded ids");
    let c = nav_edge_cases();
    compare_request("nav edges /", &app, db, "/", 0, false, &c);
    compare_request("nav edges / (wp)", &app, db, "/", 0, true, &c);
    compare_request("nav edges page logged-in", &app, db, "/?page_id=2", 1, true, &c);
}

/// Filters registered identically on both sides.
#[test]
fn navigation_filters() {
    let db = "rf_test_blsite_rv_filters";
    let Some(app) = app_seeded(db, &[], SEED) else { return };
    let c = cases(&[
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"never\"} /-->",
        "<!-- wp:navigation {\"overlayMenu\":\"never\"} --><!-- wp:search {\"label\":\"S\"} /--><!-- wp:navigation-link {\"label\":\"Draft\",\"type\":\"page\",\"id\":3,\"url\":\"/?page_id=3\",\"kind\":\"post-type\"} /--><!-- wp:social-links --><ul class=\"wp-block-social-links\"><!-- wp:social-link {\"url\":\"https://example.org\",\"service\":\"rustfolio\"} /--><!-- wp:social-link {\"url\":\"https://example.org\",\"service\":\"github\"} /--></ul><!-- /wp:social-links --><!-- /wp:navigation -->",
        "<!-- wp:navigation {\"ref\":99999,\"overlayMenu\":\"never\"} /-->",
    ]);
    let php_prelude = r#"
add_filter( 'block_core_navigation_listable_blocks', function ( $b ) { $b[] = 'core/search'; return $b; } );
add_filter( 'render_block_core_navigation_link_allowed_post_status', function ( $s ) { $s[] = 'draft'; return $s; } );
add_filter( 'block_core_social_link_get_services', function ( $s ) { $s['rustfolio'] = array( 'name' => 'RustFolio', 'icon' => '<svg id="rf"></svg>' ); $s['github']['name'] = 'GH'; return $s; } );
add_filter( 'block_core_navigation_render_inner_blocks', function ( $blocks ) { return $blocks; } );
"#;
    let rust_prelude = |ctx: &Ctx| {
        use rf_core::hooks::add_filter;
        add_filter(ctx, "block_core_navigation_listable_blocks", "t1", 10, |_, mut v, _| {
            if let Value::Array(a) = &mut v {
                a.push(json!("core/search"));
            }
            v
        });
        add_filter(ctx, "render_block_core_navigation_link_allowed_post_status", "t2", 10, |_, mut v, _| {
            if let Value::Array(a) = &mut v {
                a.push(json!("draft"));
            }
            v
        });
        add_filter(ctx, "block_core_social_link_get_services", "t3", 10, |_, mut v, _| {
            if let Value::Object(m) = &mut v {
                m.insert("rustfolio".into(), json!({"name": "RustFolio", "icon": "<svg id=\"rf\"></svg>"}));
                if let Some(Value::Object(g)) = m.get_mut("github") {
                    g.insert("name".into(), json!("GH"));
                }
            }
            v
        });
        add_filter(ctx, "block_core_navigation_render_inner_blocks", "t4", 10, |_, v, _| v);
    };
    compare_request_with("nav filters", &app, db, "/", 0, false, rust_prelude, php_prelude, &c);

    // Fallback filtered to a falsy value / a custom block list.
    let c = cases(&["<!-- wp:navigation {\"overlayMenu\":\"never\"} /-->", "<!-- wp:navigation /-->"]);
    compare_request_with(
        "nav fallback filtered false",
        &app,
        db,
        "/",
        0,
        false,
        |ctx: &Ctx| rf_core::hooks::add_filter(ctx, "block_core_navigation_render_fallback", "t5", 10, |_, _, _| Value::Bool(false)),
        "add_filter( 'block_core_navigation_render_fallback', '__return_false' );",
        &c,
    );
    compare_request_with(
        "nav fallback filtered list",
        &app,
        db,
        "/",
        0,
        false,
        |ctx: &Ctx| {
            rf_core::hooks::add_filter(ctx, "block_core_navigation_render_fallback", "t6", 10, |_, _, _| {
                json!([{"blockName": "core/navigation-link", "attrs": {"label": "Filtered", "url": "/f"}, "innerBlocks": [], "innerHTML": "", "innerContent": []}])
            })
        },
        "add_filter( 'block_core_navigation_render_fallback', function () { return array( array( 'blockName' => 'core/navigation-link', 'attrs' => array( 'label' => 'Filtered', 'url' => '/f' ), 'innerBlocks' => array(), 'innerHTML' => '', 'innerContent' => array() ) ); } );",
        &c,
    );
}

/// No published navigation and `wp_navigation_should_create_fallback` false: page-list
/// fallback without creating a post.
#[test]
fn navigation_no_fallback_creation() {
    let db = "rf_test_blsite_rv_nofb";
    let Some(app) = app(db, &["DELETE FROM wp_posts WHERE ID = 4"]) else { return };
    let c = cases(&["<!-- wp:navigation {\"overlayMenu\":\"never\"} /-->"]);
    compare_request_with(
        "nav no fallback creation",
        &app,
        db,
        "/",
        0,
        false,
        |ctx: &Ctx| rf_core::hooks::add_filter(ctx, "wp_navigation_should_create_fallback", "t7", 10, |_, _, _| Value::Bool(false)),
        "add_filter( 'wp_navigation_should_create_fallback', '__return_false' );",
        &c,
    );
    let php = php_eval(db, 0, "echo count( get_posts( array( 'post_type' => 'wp_navigation', 'post_status' => 'any' ) ) );");
    assert_eq!(php, "0");
}

fn pretty_cases(cat: u64) -> Vec<String> {
    let mut c = vec![format!("<!-- wp:navigation-link {{\"label\":\"Topics\",\"type\":\"category\",\"id\":{cat},\"url\":\"http://127.0.0.1:8081/category/topics/\",\"kind\":\"taxonomy\"}} /-->")];
    c.extend(cases(&[
        "<!-- wp:navigation {\"overlayMenu\":\"never\"} --><!-- wp:home-link /--><!-- wp:navigation-link {\"label\":\"Sample\",\"type\":\"page\",\"id\":2,\"url\":\"http://127.0.0.1:8081/sample-page/\",\"kind\":\"post-type\"} /--><!-- wp:navigation-link {\"label\":\"Topics\",\"type\":\"category\",\"id\":2,\"url\":\"http://127.0.0.1:8081/category/topics/\",\"kind\":\"taxonomy\"} /--><!-- wp:page-list /--><!-- /wp:navigation -->",
        "<!-- wp:page-list /-->",
        "<!-- wp:breadcrumbs /-->",
        "<!-- wp:breadcrumbs {\"prefersTaxonomy\":true} /-->",
        "<!-- wp:site-title /-->",
        "<!-- wp:loginout /-->",
        "<!-- wp:search {\"buttonPosition\":\"button-only\"} /-->",
    ]));
    c
}

/// Pretty permalinks (`/%postname%/`): links, active items and breadcrumbs.
#[test]
fn pretty_permalinks() {
    let db = "rf_test_blsite_rv_pretty";
    let Some((app, out)) = app_seeded_out(
        db,
        &[
            "UPDATE wp_options SET option_value='/%postname%/' WHERE option_name='permalink_structure'",
            "UPDATE wp_options SET option_value='' WHERE option_name='rewrite_rules'",
        ],
        SEED,
    ) else {
        return;
    };
    let ids: serde_json::Value = serde_json::from_str(&out[out.rfind('{').expect("ids")..]).expect("json");
    let c = pretty_cases(ids["cat"].as_u64().expect("cat"));
    for uri in ["/", "/sample-page/", "/sample-page/child-page/", "/category/topics/", "/2024/03/", "/2024/03/15/", "/dated/", "/page/2/", "/?s=x", "/no-such-thing/"] {
        compare_request(&format!("pretty {uri}"), &app, db, uri, 0, true, &c);
    }
    compare_request("pretty logged-in", &app, db, "/sample-page/", 1, true, &c);
}

/// A static front page + posts page.
#[test]
fn static_front_page() {
    let db = "rf_test_blsite_rv_static";
    let Some(app) = app_seeded(
        db,
        &[],
        &format!(
            "{SEED}\n$blog = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Blog', 'post_name' => 'blog', 'post_status' => 'publish' ) ); update_option( 'show_on_front', 'page' ); update_option( 'page_on_front', 2 ); update_option( 'page_for_posts', $blog );"
        ),
    ) else {
        return;
    };
    let c = cases(&[
        "<!-- wp:navigation {\"overlayMenu\":\"never\"} --><!-- wp:home-link /--><!-- wp:page-list /--><!-- /wp:navigation -->",
        "<!-- wp:site-title /-->",
        "<!-- wp:breadcrumbs {\"showOnHomePage\":true} /-->",
        "<!-- wp:breadcrumbs /-->",
    ]);
    // Not covered: `/?page_id=2&page=2` (front page beyond its last page). PHP's handle_404()
    // set_404()s before the queried object is first computed (so it is null / ID 0); the Rust
    // main query has already cached page 2 as queried object (rf-query / front controller).
    for uri in ["/", "/?pagename=blog", "/?pagename=blog&paged=2", "/?p=1", "/?page_id=2&cpage=2"] {
        compare_request(&format!("static {uri}"), &app, db, uri, 0, true, &c);
    }
}

fn theme_cases(theme: &str) -> Vec<String> {
    let mut c = vec![
        format!("<!-- wp:template-part {{\"slug\":\"header\",\"theme\":\"{theme}\",\"tagName\":\"header\"}} /-->"),
        format!("<!-- wp:template-part {{\"slug\":\"footer\",\"theme\":\"{theme}\",\"tagName\":\"footer\"}} /-->"),
        "<!-- wp:template-part {\"slug\":\"header\",\"theme\":\"twentytwentyfive\"} /-->".to_string(),
        "<!-- wp:navigation /-->".to_string(),
        "<!-- wp:search {\"label\":\"Search\",\"buttonText\":\"Search\"} /-->".to_string(),
        "<!-- wp:loginout {\"displayLoginAsForm\":true} /-->".to_string(),
        "<!-- wp:navigation {\"ref\":4,\"overlay\":\"header\",\"overlayMenu\":\"always\"} /-->".to_string(),
    ];
    // (post-meta / comments parts are made of query / comment blocks owned by other crates.)
    if theme == "twentytwentyfour" {
        c.push("<!-- wp:pattern {\"slug\":\"twentytwentyfour/footer\"} /-->".to_string());
    } else {
        c.push("<!-- wp:pattern {\"slug\":\"twentytwentythree/footer-default\"} /-->".to_string());
    }
    c
}

/// Other bundled block themes.
#[test]
fn other_themes() {
    for theme in ["twentytwentyfour", "twentytwentythree"] {
        let db = format!("rf_test_blsite_rv_{theme}");
        let set = format!("UPDATE wp_options SET option_value='{theme}' WHERE option_name IN ('template','stylesheet')");
        let Some(app) = app(&db, &[set.as_str()]) else { return };
        let c = theme_cases(theme);
        compare_request(&format!("{theme} /"), &app, &db, "/", 0, true, &c);
        compare_request(&format!("{theme} page logged-in"), &app, &db, "/?page_id=2", 1, true, &c);
    }
}


/// The classic-menu branch of `WP_Navigation_Fallback` through the
/// `SiteBlockSlots::classic_menu_to_blocks` slot (filled here with PHP's own
/// `WP_Classic_To_Block_Menu_Converter` output): menu selection (primary location → `primary`
/// slug → most recent) and the created `wp_navigation` post.
#[test]
fn navigation_classic_menu_fallback() {
    const MENUS: &str = r#"
wp_delete_post( 4, true );
$ids = array();
foreach ( array( 'Alpha' => 'alpha', 'Main menu' => 'primary', 'Zeta' => 'zeta' ) as $name => $slug ) {
	$id = wp_create_nav_menu( $name );
	wp_update_term( $id, 'nav_menu', array( 'slug' => $slug ) );
	wp_update_nav_menu_item( $id, 0, array( 'menu-item-title' => $name . ' home', 'menu-item-url' => 'http://127.0.0.1:8081/', 'menu-item-status' => 'publish' ) );
	wp_update_nav_menu_item( $id, 0, array( 'menu-item-object-id' => 2, 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-status' => 'publish' ) );
	$ids[ $slug ] = array( $id, WP_Classic_To_Block_Menu_Converter::convert( wp_get_nav_menu_object( $id ) ) );
}
echo json_encode( $ids );
"#;
    let db = "rf_test_blsite_rv_classic";
    let Some((app, out)) = app_seeded_with(db, &[], MENUS, |b, out| {
        let menus: serde_json::Value = serde_json::from_str(&out[out.find('{').expect("menus")..]).expect("json");
        let by_id: std::collections::HashMap<u64, String> =
            menus.as_object().unwrap().values().map(|v| (v[0].as_u64().unwrap(), v[1].as_str().unwrap().to_string())).collect();
        rf_blocklib_site::slots::slots_mut(b).classic_menu_to_blocks = Some(std::sync::Arc::new(move |_ctx: &Ctx, id: u64| by_id.get(&id).cloned()));
    }) else {
        return;
    };
    let menus: serde_json::Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
    let c = cases(&["<!-- wp:navigation {\"overlayMenu\":\"never\"} /-->", "<!-- wp:navigation /-->"]);
    // Rust renders first and creates the `wp_navigation` post from the `primary`-slug menu.
    compare_request("classic fallback", &app, db, "/", 0, false, &c);
    let php = php_eval(db, 0, "$p = get_posts( array( 'post_type' => 'wp_navigation', 'post_status' => 'any' ) ); echo count( $p ), '|', $p[0]->post_title, '|', $p[0]->post_name, '|', $p[0]->post_content;");
    assert_eq!(php, format!("1|Main menu|primary|{}", menus["primary"][1].as_str().unwrap()));

    // A menu assigned to the `primary` location wins over the `primary` slug.
    let zeta = menus["zeta"][0].as_u64().unwrap();
    php_eval(db, 1, &format!("foreach ( get_posts( array( 'post_type' => 'wp_navigation', 'post_status' => 'any' ) ) as $p ) {{ wp_delete_post( $p->ID, true ); }} set_theme_mod( 'nav_menu_locations', array( 'primary' => {zeta} ) );"));
    compare_request("classic fallback (location)", &app, db, "/", 0, false, &c);
    let php = php_eval(db, 0, "$p = get_posts( array( 'post_type' => 'wp_navigation', 'post_status' => 'any' ) ); echo count( $p ), '|', $p[0]->post_title, '|', $p[0]->post_name;");
    assert_eq!(php, "1|Zeta|zeta");
}

/// PHP-`empty()` / odd values: site title "0", synced-block refs, social labels.
#[test]
fn odd_values() {
    let db = "rf_test_blsite_rv_odd";
    let Some(app) = app(db, &["UPDATE wp_options SET option_value='0' WHERE option_name IN ('blogname','blogdescription')"]) else { return };
    let c = cases(&[
        "<!-- wp:site-title /-->",
        "<!-- wp:site-tagline /-->",
        "<!-- wp:block {\"ref\":\"abc\"} /-->",
        "<!-- wp:block {\"ref\":-1} /-->",
        "<!-- wp:block {\"ref\":\"1\"} /-->",
        "<!-- wp:block {\"ref\":0} /-->",
        "<!-- wp:social-link {\"url\":\"https://example.com\",\"service\":\"github\",\"label\":\"0\"} /-->",
        "<!-- wp:social-link {\"url\":\"0\",\"service\":\"github\"} /-->",
        "<!-- wp:home-link {\"label\":\"0\"} /-->",
        "<!-- wp:navigation-overlay-close {\"displayMode\":\"0\",\"text\":\"0\"} /-->",
        "<!-- wp:page-list {\"parentPageID\":\"2\"} /-->",
        "<!-- wp:page-list {\"parentPageID\":\"0\"} /-->",
        "<!-- wp:search {\"tagName\":false} /-->",
        "<!-- wp:search {\"label\":\"0\",\"buttonText\":\"0\",\"placeholder\":\"0\"} /-->",
        "<!-- wp:template-part {\"slug\":\"header\",\"theme\":\"\"} /-->",
        "<!-- wp:template-part {\"slug\":\"header\",\"tagName\":\"0\"} /-->",
        "<!-- wp:breadcrumbs {\"separator\":\"0\"} /-->",
    ]);
    compare_request("odd values /", &app, db, "/", 0, false, &c);
    compare_request("odd values ?p=1", &app, db, "/?p=1", 0, true, &c);
}
