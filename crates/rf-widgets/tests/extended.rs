//! Extended differential tests (reviewer pass): a richer site (dated posts, hierarchical
//! categories, tags, comments, child pages, links), every core widget in two sidebars
//! (two instances each where widgets keep per-request static state), many query
//! contexts (home, archives, singular, search, paged), anonymous and admin users,
//! HTML5 navigation widgets on and off, plain and pretty permalinks, a static front
//! page, and nav menus with current/ancestor classes.

mod common;
use common::*;
use rf_core::{Ctx, Value, json};
use rf_widgets::{api, nav_menu, nav_menu_template};

/// Seeds the site; echoes the created IDs as JSON.
const SEED: &str = r#"
$ids = array();
$parent = wp_insert_term( 'Parent Cat', 'category', array( 'description' => 'The <b>parent</b>' ) );
$child  = wp_insert_term( 'Child Cat', 'category', array( 'parent' => $parent['term_id'] ) );
$grand  = wp_insert_term( 'Grand & Child', 'category', array( 'parent' => $child['term_id'] ) );
$other  = wp_insert_term( 'Other', 'category' );
$ids['parent'] = $parent['term_id']; $ids['child'] = $child['term_id']; $ids['grand'] = $grand['term_id']; $ids['other'] = $other['term_id'];
$dates = array( '2025-11-03 10:00:00', '2025-12-24 18:30:00', '2026-01-15 08:00:00', '2026-03-01 12:00:00', '2026-03-17 09:15:00', '2026-03-17 21:45:00' );
$cats  = array( array( $parent['term_id'] ), array( $child['term_id'] ), array( $grand['term_id'], $other['term_id'] ), array( 1 ), array( $other['term_id'] ), array( $child['term_id'] ) );
$tags  = array( array( 'alpha', 'beta' ), array( 'beta' ), array( 'gamma <x>', 'beta' ), array(), array( 'alpha' ), array( 'delta' ) );
$ids['posts'] = array();
foreach ( $dates as $i => $d ) {
	$p = wp_insert_post( array( 'post_title' => 'Post ' . $i . ( 2 === $i ? ' & "quotes"' : '' ), 'post_content' => 'Content ' . $i, 'post_status' => 'publish', 'post_date' => $d, 'post_category' => $cats[ $i ], 'tags_input' => $tags[ $i ] ) );
	$ids['posts'][] = $p;
}
$ids['untitled'] = wp_insert_post( array( 'post_title' => '', 'post_content' => 'No title', 'post_status' => 'publish', 'post_date' => '2026-02-02 02:02:02' ) );
$ids['private'] = wp_insert_post( array( 'post_title' => 'Private one', 'post_status' => 'private', 'post_date' => '2026-02-03 02:02:02' ) );
stick_post( $ids['posts'][1] );
foreach ( array( array( $ids['posts'][0], 'Alice', 'https://alice.example', 1 ), array( $ids['posts'][4], 'Bob <b>', '', 1 ), array( $ids['posts'][4], 'Carol', 'http://carol.example', 0 ), array( 1, 'Dave', '', 1 ), array( $ids['posts'][2], 'Eve', '', 'spam' ) ) as $k => $c ) {
	wp_insert_comment( array( 'comment_post_ID' => $c[0], 'comment_author' => $c[1], 'comment_author_url' => $c[2], 'comment_approved' => $c[3], 'comment_content' => 'Comment ' . $k, 'comment_date' => '2026-03-1' . $k . ' 10:00:00', 'comment_date_gmt' => '2026-03-1' . $k . ' 10:00:00' ) );
}
$ids['about'] = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'About', 'post_status' => 'publish', 'menu_order' => 2 ) );
$ids['team']  = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Team', 'post_status' => 'publish', 'post_parent' => $ids['about'], 'menu_order' => 1 ) );
$ids['jobs']  = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Jobs', 'post_status' => 'publish', 'post_parent' => $ids['team'] ) );
$ids['blog']  = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Blog', 'post_status' => 'publish', 'menu_order' => 5 ) );
require_once ABSPATH . 'wp-admin/includes/bookmark.php';
update_option( 'link_manager_enabled', 1 );
$lc = wp_insert_term( 'Friends', 'link_category' );
wp_insert_link( array( 'link_name' => 'Example <Site>', 'link_url' => 'https://example.org', 'link_description' => 'An example', 'link_rating' => 7, 'link_image' => '', 'link_target' => '_blank', 'link_rel' => 'friend', 'link_category' => array( $lc['term_id'] ) ) );
wp_insert_link( array( 'link_name' => 'Zed', 'link_url' => 'https://zed.example', 'link_category' => array( $lc['term_id'] ), 'link_visible' => 'Y' ) );
wp_insert_link( array( 'link_name' => 'Hidden', 'link_url' => 'https://hidden.example', 'link_visible' => 'N' ) );
$ids['linkcat'] = $lc['term_id'];

$menu = wp_create_nav_menu( 'Site' );
$ids['menu'] = $menu;
$home = wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Home', 'menu-item-url' => home_url( '/' ), 'menu-item-status' => 'publish' ) );
$m_about = wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => $ids['about'], 'menu-item-status' => 'publish' ) );
$m_team = wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => $ids['team'], 'menu-item-parent-id' => $m_about, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => $ids['jobs'], 'menu-item-parent-id' => $m_team, 'menu-item-status' => 'publish', 'menu-item-attr-title' => 'Work with us' ) );
$m_parent = wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => $parent['term_id'], 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => $child['term_id'], 'menu-item-parent-id' => $m_parent, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'post_tag', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => get_term_by( 'slug', 'beta', 'post_tag' )->term_id, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => $ids['blog'], 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'post', 'menu-item-type' => 'post_type_archive', 'menu-item-status' => 'publish', 'menu-item-title' => 'All posts' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Search hello', 'menu-item-url' => home_url( '/?s=hello' ), 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Anchor', 'menu-item-url' => '#top', 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Post 3 by URL', 'menu-item-url' => get_permalink( $ids['posts'][3] ), 'menu-item-status' => 'publish' ) );
$gone = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Gone', 'post_status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => $gone, 'menu-item-status' => 'publish' ) );
wp_trash_post( $gone );
set_theme_mod( 'nav_menu_locations', array( 'primary' => $menu ) );

update_option( 'widget_search', array( 2 => array( 'title' => 'Search' ), '_multiwidget' => 1 ) );
update_option( 'widget_pages', array( 2 => array( 'title' => '', 'sortby' => 'menu_order', 'exclude' => (string) $ids['blog'] ), 3 => array( 'title' => 'By ID', 'sortby' => 'ID', 'exclude' => '' ), '_multiwidget' => 1 ) );
update_option( 'widget_archives', array( 2 => array( 'title' => '', 'count' => 1, 'dropdown' => 0 ), 3 => array( 'title' => 'Drop', 'count' => 1, 'dropdown' => 1 ), '_multiwidget' => 1 ) );
update_option( 'widget_categories', array( 2 => array( 'title' => '', 'count' => 1, 'hierarchical' => 1, 'dropdown' => 0 ), 3 => array( 'title' => 'Drop 1', 'count' => 1, 'hierarchical' => 1, 'dropdown' => 1 ), 4 => array( 'title' => 'Drop 2', 'count' => 0, 'hierarchical' => 0, 'dropdown' => 1 ), 5 => array( 'title' => 'Flat', 'count' => 0, 'hierarchical' => 0, 'dropdown' => 0 ), '_multiwidget' => 1 ) );
update_option( 'widget_recent-posts', array( 2 => array( 'title' => '', 'number' => 4, 'show_date' => true ), 3 => array( 'title' => 'More', 'number' => 0, 'show_date' => false ), '_multiwidget' => 1 ) );
update_option( 'widget_recent-comments', array( 2 => array( 'title' => '', 'number' => 3 ), 3 => array( 'title' => 'All', 'number' => 10 ), '_multiwidget' => 1 ) );
update_option( 'widget_meta', array( 2 => array( 'title' => '' ), '_multiwidget' => 1 ) );
update_option( 'widget_calendar', array( 2 => array( 'title' => '' ), 3 => array( 'title' => 'Cal 2' ), '_multiwidget' => 1 ) );
update_option( 'widget_tag_cloud', array( 2 => array( 'title' => '', 'count' => 1, 'taxonomy' => 'post_tag' ), 3 => array( 'title' => 'Cats', 'count' => 0, 'taxonomy' => 'category' ), 4 => array( 'title' => 'None', 'taxonomy' => 'link_category' ), '_multiwidget' => 1 ) );
update_option( 'widget_links', array( 2 => array( 'images' => true, 'name' => true, 'description' => true, 'rating' => true, 'category' => false, 'orderby' => 'name', 'limit' => -1 ), 3 => array( 'images' => false, 'name' => true, 'description' => false, 'rating' => false, 'category' => $lc['term_id'], 'orderby' => 'rating', 'limit' => 1 ), '_multiwidget' => 1 ) );
update_option( 'widget_text', array( 2 => array( 'title' => 'T', 'text' => "Hello [caption]cap[/caption]\n\nSecond <a href=\"http://127.0.0.1:8081/x\">link</a>", 'filter' => true, 'visual' => true ), 3 => array( 'title' => '', 'text' => "a\nb", 'filter' => false ), '_multiwidget' => 1 ) );
update_option( 'widget_custom_html', array( 2 => array( 'title' => '', 'content' => '<p>[gallery ids="1"] raw</p>' ), '_multiwidget' => 1 ) );
update_option( 'widget_nav_menu', array( 2 => array( 'title' => 'Nav', 'nav_menu' => $menu ), 3 => array( 'title' => '', 'nav_menu' => 9999 ), '_multiwidget' => 1 ) );
update_option( 'widget_block', array( 2 => array( 'content' => '<!-- wp:legacy-widget {"idBase":"calendar"} /-->' ), 3 => array( 'content' => '<!-- wp:widget-group {"title":"G"} --><!-- wp:paragraph --><p>In group [caption]c[/caption]</p><!-- /wp:paragraph --><!-- /wp:widget-group -->' ), '_multiwidget' => 1 ) );
update_option( 'sidebars_widgets', array(
	'wp_inactive_widgets' => array(),
	'sidebar-1' => array( 'search-2', 'pages-2', 'pages-3', 'archives-2', 'archives-3', 'categories-2', 'categories-3', 'categories-4', 'categories-5', 'recent-posts-2', 'recent-posts-3', 'recent-comments-2', 'recent-comments-3', 'meta-2' ),
	'sidebar-2' => array( 'calendar-2', 'calendar-3', 'tag_cloud-2', 'tag_cloud-3', 'tag_cloud-4', 'links-2', 'links-3', 'text-2', 'text-3', 'custom_html-2', 'nav_menu-2', 'nav_menu-3', 'block-2', 'block-3' ),
	'array_version' => 3,
) );
echo json_encode( $ids );
"#;

const PHP_PRELUDE: &str = r#"
register_sidebar( array( 'name' => 'One', 'id' => 'sidebar-1', 'before_widget' => '<section id="%1$s" class="widget %2$s">', 'after_widget' => '</section>', 'before_title' => '<h2>', 'after_title' => '</h2>' ) );
register_sidebar( array( 'name' => 'Two', 'id' => 'sidebar-2' ) );
register_nav_menus( array( 'primary' => 'Primary' ) );
"#;

fn rust_prelude(ctx: &Ctx) {
    api::register_sidebar(ctx, &json!({"name": "One", "id": "sidebar-1", "before_widget": "<section id=\"%1$s\" class=\"widget %2$s\">", "after_widget": "</section>", "before_title": "<h2>", "after_title": "</h2>"}));
    api::register_sidebar(ctx, &json!({"name": "Two", "id": "sidebar-2"}));
    nav_menu::register_nav_menus(ctx, &[("primary", "Primary")]);
}

type RustPrelude = Box<dyn Fn(&Ctx)>;

/// Extra prelude variants: (php, rust).
fn variant(name: &str) -> (String, RustPrelude) {
    match name {
        "html5" => (
            format!("{PHP_PRELUDE} add_theme_support( 'html5', array( 'navigation-widgets' ) );"),
            Box::new(|ctx: &Ctx| {
                rust_prelude(ctx);
                rf_theme::add_theme_support(ctx, "html5", vec![json!(["navigation-widgets"])]);
            }),
        ),
        "xhtml" => (
            format!("{PHP_PRELUDE} remove_theme_support( 'html5' );"),
            Box::new(|ctx: &Ctx| {
                rust_prelude(ctx);
                rf_theme::remove_theme_support(ctx, "html5");
            }),
        ),
        _ => (PHP_PRELUDE.to_string(), Box::new(rust_prelude)),
    }
}

fn sidebar_cases() -> Vec<Case> {
    let mut c: Vec<Case> = vec![];
    for sb in ["sidebar-1", "sidebar-2"] {
        c.push(case(&format!("dynamic_sidebar( '{sb}' );"), move |ctx| {
            api::dynamic_sidebar(ctx, &json!(sb));
        }));
    }
    // Rendering a sidebar twice exercises the per-request statics.
    c.push(case("dynamic_sidebar( 'sidebar-1' ); dynamic_sidebar( 2 );", |ctx| {
        api::dynamic_sidebar(ctx, &json!("sidebar-1"));
        api::dynamic_sidebar(ctx, &json!(2));
    }));
    c
}

fn seeded(db: &str, extra_php: &str) -> Option<(std::sync::Arc<rf_core::App>, Value)> {
    let (app, out) = app_seeded(db, &format!("{SEED}\n{extra_php}"))?;
    let ids: Value = serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("seed output {out:?}: {e}"));
    Some((app, ids))
}

fn id(ids: &Value, k: &str) -> String {
    rf_core::php::to_php_string(&ids[k])
}

fn post_id(ids: &Value, i: usize) -> String {
    rf_core::php::to_php_string(&ids["posts"][i])
}

fn uris(ids: &Value) -> Vec<String> {
    vec![
        "/".into(),
        format!("/?cat={}", id(ids, "child")),
        format!("/?cat={}", id(ids, "grand")),
        format!("/?p={}", post_id(ids, 2)),
        format!("/?p={}", post_id(ids, 1)),
        format!("/?page_id={}", id(ids, "team")),
        format!("/?page_id={}", id(ids, "jobs")),
        "/?m=202603".into(),
        "/?m=20260317".into(),
        "/?m=2025".into(),
        "/?tag=beta".into(),
        "/?s=hello".into(),
        "/?post_type=post".into(),
        "/?paged=2".into(),
        "/?author=1".into(),
    ]
}

#[test]
fn sidebars_plain_permalinks() {
    let db = "rf_test_widgets_ext_plain";
    let Some((app, ids)) = seeded(db, "") else { return };
    for uri in uris(&ids) {
        for user in [0u64, 1] {
            let (php, rust) = variant("default");
            compare(&format!("sidebars {uri} user {user}"), &app, db, &uri, user, true, &php, rust, &sidebar_cases());
        }
    }
    for v in ["html5", "xhtml"] {
        for uri in ["/".to_string(), format!("/?cat={}", id(&ids, "child"))] {
            let (php, rust) = variant(v);
            compare(&format!("sidebars {v} {uri}"), &app, db, &uri, 0, true, &php, rust, &sidebar_cases());
        }
    }
}

const PRETTY: &str = "global $wp_rewrite; $wp_rewrite->set_permalink_structure( '/%year%/%monthnum%/%postname%/' ); update_option( 'category_base', 'topics' ); $wp_rewrite->set_category_base( 'topics' ); flush_rewrite_rules();";

#[test]
fn sidebars_pretty_permalinks() {
    let db = "rf_test_widgets_ext_pretty";
    let Some((app, ids)) = seeded(db, PRETTY) else { return };
    let uris = vec![
        "/".to_string(),
        "/topics/parent-cat/child-cat/".to_string(),
        "/2026/03/".to_string(),
        "/2026/03/17/".to_string(),
        "/2026/01/post-2-quotes/".to_string(),
        "/about/team/".to_string(),
        "/about/team/jobs/".to_string(),
        "/tag/beta/".to_string(),
        "/page/2/".to_string(),
        "/?s=hello".to_string(),
        format!("/?p={}", post_id(&ids, 0)),
    ];
    for uri in uris {
        for user in [0u64, 1] {
            let (php, rust) = variant("default");
            compare(&format!("pretty sidebars {uri} user {user}"), &app, db, &uri, user, true, &php, rust, &sidebar_cases());
            let (php, rust) = variant("default");
            compare(&format!("pretty menus {uri} user {user}"), &app, db, &uri, user, true, &php, rust, &menu_cases());
        }
    }
}

fn ret(ctx: &Ctx, v: Value) {
    match v {
        Value::Bool(false) => ctx.echo("|false"),
        v => ctx.echo(&format!("|{}", rf_core::php::to_php_string(&v))),
    }
}

fn menu_cases() -> Vec<Case> {
    let calls: Vec<(&str, Value)> = vec![
        ("array( 'theme_location' => 'primary' )", json!({"theme_location": "primary"})),
        ("array( 'theme_location' => 'primary', 'depth' => 1, 'echo' => false )", json!({"theme_location": "primary", "depth": 1, "echo": false})),
        ("array( 'theme_location' => 'primary', 'depth' => 2, 'container' => 'nav', 'container_aria_label' => 'Main' )", json!({"theme_location": "primary", "depth": 2, "container": "nav", "container_aria_label": "Main"})),
        ("array( 'menu' => 'Site', 'depth' => -1, 'item_spacing' => 'discard' )", json!({"menu": "Site", "depth": -1, "item_spacing": "discard"})),
        ("array( 'menu' => 'Site' )", json!({"menu": "Site"})),
        ("array( 'menu' => 'nope', 'theme_location' => 'nowhere' )", json!({"menu": "nope", "theme_location": "nowhere"})),
        ("array( 'menu' => 'nope', 'theme_location' => 'nowhere', 'fallback_cb' => 'wp_page_menu', 'menu_class' => 'pm', 'before' => '<b>', 'container' => 'nav' )", json!({"menu": "nope", "theme_location": "nowhere", "fallback_cb": "wp_page_menu", "menu_class": "pm", "before": "<b>", "container": "nav"})),
    ];
    calls
        .into_iter()
        .map(|(p, r)| case(&format!("$r = wp_nav_menu( {p} ); echo '|', false === $r ? 'false' : ( null === $r ? '' : $r );"), move |ctx| ret(ctx, nav_menu_template::wp_nav_menu(ctx, &r))))
        .collect()
}

#[test]
fn menus_plain_permalinks() {
    let db = "rf_test_widgets_ext_menus";
    let Some((app, ids)) = seeded(db, "") else { return };
    for uri in uris(&ids) {
        let (php, rust) = variant("default");
        compare(&format!("menus {uri}"), &app, db, &uri, 0, true, &php, rust, &menu_cases());
    }
}

#[test]
fn menus_static_front_page() {
    let db = "rf_test_widgets_ext_front";
    let Some((app, ids)) = seeded(db, "update_option( 'show_on_front', 'page' ); update_option( 'page_on_front', $ids['about'] ); update_option( 'page_for_posts', $ids['blog'] ); update_option( 'wp_page_for_privacy_policy', $ids['jobs'] );") else { return };
    let uris = vec!["/".to_string(), format!("/?page_id={}", id(&ids, "blog")), format!("/?p={}", post_id(&ids, 4)), format!("/?page_id={}", id(&ids, "jobs")), format!("/?cat={}", id(&ids, "parent"))];
    for uri in uris {
        for user in [0u64, 1] {
            let (php, rust) = variant("default");
            compare(&format!("front menus {uri} user {user}"), &app, db, &uri, user, true, &php, rust, &menu_cases());
            let (php, rust) = variant("default");
            compare(&format!("front sidebars {uri} user {user}"), &app, db, &uri, user, true, &php, rust, &sidebar_cases());
        }
    }
}

/// `wp_map_sidebars_widgets()` / `retrieve_widgets()` / `wp_map_nav_menu_locations()` on
/// many inputs (pure mapping logic, incl. PHP's loop-variable reuse quirks).
#[test]
fn mapping_functions() {
    let db = "rf_test_widgets_ext_mapping";
    let Some((app, _)) = app_seeded(db, "") else { return };
    // (registered sidebar ids, existing sidebars_widgets, theme mod data or null)
    let scenarios: Vec<(Vec<&str>, Value, Value)> = vec![
        (vec!["sidebar-1"], json!({"main": ["a-2", "b-3"]}), Value::Null),
        (vec!["sidebar-1", "sidebar-2"], json!({"wp_inactive_widgets": ["x-2"], "orphaned_widgets_1": ["y-2"], "sidebar-1": ["a-2"], "footer": ["f-2"], "header-area": ["h-2"]}), Value::Null),
        (vec!["primary", "footer-1", "top-bar"], json!({"sidebar-1": ["a-2"], "sidebar-2": ["b-2", "c-2"], "sidebar-3": ["d-2"], "header": ["e-2"]}), Value::Null),
        (vec!["right", "left", "bottom"], json!({"main-sidebar": ["a-2"], "second": ["b-2"], "footer": ["c-2"], "extra": ["z-2"], "empty": []}), Value::Null),
        (vec!["sidebar-1", "footer-area"], json!({"sidebar-1": ["a-2"], "wp_inactive_widgets": ["b-2", "c-2"]}), json!({"time": 1, "data": {"sidebar-1": ["z-2"], "footer-area": ["b-2", "q-2"], "orphaned_widgets_9": ["o-2"], "gone": ["c-2"], "empty": []}})),
        (vec!["s1", "s2"], json!({"other": ["a-2", "a-2"]}), json!({"time": 1, "data": {"s2": ["a-2", "b-2"]}})),
        (vec![], json!({"sidebar-1": ["a-2"]}), Value::Null),
        (vec!["sidebar-1", "sidebar-2", "sidebar-3"], json!({"sidebar": ["a-2"], "sidebar-2": ["b-2"], "primary-left": ["c-2"]}), Value::Null),
        // PHP reuses `$slug` in the inner loop: after a match, later new sidebars are
        // compared with the matched slug.
        (vec!["sidebar-a", "sidebar-b"], json!({"right-x": ["a-2"], "right-y": ["b-2"]}), Value::Null),
        (vec!["sidebar-a", "sidebar-b", "left-c"], json!({"x-main": ["a-2"], "y-main": ["b-2"], "second": ["c-2"]}), Value::Null),
        // Old theme-mod widgets: the old list is iterated as it was when the outer loop started.
        (vec!["s1", "s2"], json!({"s1": ["a-2"], "wp_inactive_widgets": ["a-2", "b-2", "a-2"]}), json!({"time": 1, "data": {"s2": ["a-2", "b-2", "a-2"]}})),
    ];
    let mut cases: Vec<Case> = vec![];
    for (registered, existing, theme_mod) in scenarios {
        let php_reg: String = registered.iter().map(|id| format!("register_sidebar( array( 'id' => '{id}', 'name' => '{id}' ) );")).collect();
        let php_mod = if theme_mod.is_null() { "remove_theme_mod( 'sidebars_widgets' );".to_string() } else { format!("set_theme_mod( 'sidebars_widgets', json_decode( '{}', true ) );", theme_mod) };
        let php = format!(
            "$GLOBALS['wp_registered_sidebars'] = array(); {php_reg} {php_mod} echo json_encode( wp_map_sidebars_widgets( json_decode( '{existing}', true ) ) ); $GLOBALS['sidebars_widgets'] = json_decode( '{existing}', true ); echo json_encode( retrieve_widgets( 'customize' ) );"
        );
        let regs: Vec<String> = registered.iter().map(|s| s.to_string()).collect();
        cases.push(case(&php, move |ctx| {
            rf_widgets::state::with_mut(ctx, |st| st.registered_sidebars.clear());
            for id in &regs {
                api::register_sidebar(ctx, &json!({"id": id, "name": id}));
            }
            if theme_mod.is_null() {
                let _ = rf_theme::remove_theme_mod(ctx, "sidebars_widgets");
            } else {
                let _ = rf_theme::set_theme_mod(ctx, "sidebars_widgets", theme_mod.clone());
            }
            ctx.echo(&php_json(&api::wp_map_sidebars_widgets(ctx, &existing)));
            api::set_sidebars_widgets_global(ctx, existing.clone());
            ctx.echo(&php_json(&api::retrieve_widgets(ctx, &json!("customize"))));
        }));
    }
    // wp_map_nav_menu_locations( $new, $old ).
    let loc_scenarios: Vec<(Vec<&str>, Value, Value)> = vec![
        (vec!["primary"], json!({}), json!({"header-menu": 5})),
        (vec!["primary", "footer"], json!({"primary": 3, "gone": 4}), json!({"menu-1": 7, "menu-2": 8, "social": 9})),
        (vec!["top", "bottom", "social-links"], json!({}), json!({"main": 1, "footer": 2, "social": 3, "zzz": 4})),
        (vec!["header", "navigation"], json!({}), json!({"primary": 1, "top": 2})),
        (vec!["primary-a", "primary-b"], json!({}), json!({"menu-1": 1, "main": 2})),
        (vec!["footer-a", "footer-b", "social"], json!({"social": 4}), json!({"bottom": 1, "secondary": 2, "social": 3})),
    ];
    for (registered, new, old) in loc_scenarios {
        let php_reg: String = registered.iter().map(|l| format!("'{l}' => '{l}',")).collect();
        let php = format!("global $_wp_registered_nav_menus; $_wp_registered_nav_menus = array( {php_reg} ); echo json_encode( wp_map_nav_menu_locations( json_decode( '{new}', true ), json_decode( '{old}', true ) ) );");
        let regs: Vec<String> = registered.iter().map(|s| s.to_string()).collect();
        cases.push(case(&php, move |ctx| {
            rf_widgets::state::with_mut(ctx, |st| st.registered_nav_menus = None);
            let pairs: Vec<(&str, &str)> = regs.iter().map(|l| (l.as_str(), l.as_str())).collect();
            nav_menu::register_nav_menus(ctx, &pairs);
            let r = nav_menu::wp_map_nav_menu_locations(ctx, rf_widgets::util::to_map(&new), rf_widgets::util::to_map(&old));
            ctx.echo(&php_json(&Value::Object(r)));
        }));
    }
    // wp_assign_widget_to_sidebar(): only the first occurrence per sidebar is removed.
    for (widget, sidebar) in [("a-2", "s2"), ("a-2", ""), ("b-2", "s1"), ("c-2", "new")] {
        let php = format!(
            "$GLOBALS['_wp_sidebars_widgets'] = null; update_option( 'sidebars_widgets', array( 's1' => array( 'a-2', 'b-2', 'a-2' ), 's2' => array( 'a-2', 'c-2' ), 'wp_inactive_widgets' => array( 'a-2' ), 'array_version' => 3 ) ); wp_assign_widget_to_sidebar( '{widget}', '{sidebar}' ); echo json_encode( get_option( 'sidebars_widgets' ) );"
        );
        cases.push(case(&php, move |ctx| {
            rf_widgets::state::with_mut(ctx, |st| st.wp_sidebars_widgets = Value::Null);
            let _ = rf_core::options::update_option(ctx, "sidebars_widgets", json!({"s1": ["a-2", "b-2", "a-2"], "s2": ["a-2", "c-2"], "wp_inactive_widgets": ["a-2"], "array_version": 3}), None);
            api::wp_assign_widget_to_sidebar(ctx, widget, sidebar);
            ctx.echo(&php_json(&rf_core::options::get_option(ctx, "sidebars_widgets")));
        }));
    }
    // wp_parse_widget_id().
    for wid in ["text-2", "text", "a-b-10", "x-", "-5", "multi\nline-3", "trail-4\n"] {
        cases.push(case(&format!("echo json_encode( wp_parse_widget_id( \"{wid}\" ) );"), move |ctx| {
            let (base, number) = api::wp_parse_widget_id(wid);
            let mut m = rf_core::Map::new();
            m.insert("id_base".into(), json!(base));
            if let Some(n) = number {
                m.insert("number".into(), json!(n));
            }
            ctx.echo(&php_json(&Value::Object(m)));
        }));
    }
    compare("mapping", &app, db, "/", 1, false, "", |_| {}, &cases);
}

/// `json_encode()` of a PHP array value (lists stay lists, maps with gaps stay objects).
fn php_json(v: &Value) -> String {
    rf_core::util::php_json_encode(v, rf_core::util::JsonFlags::default())
}

const ADMIN_IDS: &[&str] = &[
    "search-2", "pages-2", "pages-3", "archives-2", "archives-3", "categories-2", "categories-3", "categories-4", "categories-5", "recent-posts-2", "recent-posts-3", "recent-comments-2",
    "recent-comments-3", "meta-2", "calendar-2", "calendar-3", "tag_cloud-2", "tag_cloud-3", "tag_cloud-4", "links-2", "links-3", "text-2", "text-3", "custom_html-2", "nav_menu-2",
    "nav_menu-3", "block-2", "block-3", "media_audio-1", "media_image-1", "media_gallery-1", "media_video-1", "rss-1", "nope-1",
];

/// The widgets screen building blocks in an `is_admin()` request: every widget's control
/// form, the sidebars' widget controls, the available-widgets list, the admin hooks the
/// widget classes add (scripts, templates, help) and menu items as the admin sees them.
#[test]
fn admin_screen_parts() {
    let db = "rf_test_widgets_ext_admin";
    let Some((app, ids)) = seeded(db, "") else { return };
    let prelude = format!(
        "{PHP_PRELUDE} require_once ABSPATH . 'wp-admin/includes/widgets.php'; require_once ABSPATH . 'wp-admin/includes/template.php'; require_once ABSPATH . 'wp-admin/includes/class-wp-screen.php'; require_once ABSPATH . 'wp-admin/includes/screen.php'; set_current_screen( 'widgets' ); $GLOBALS['sidebars_widgets'] = wp_get_sidebars_widgets();"
    );
    let mut cases: Vec<Case> = vec![];
    for wid in ADMIN_IDS {
        cases.push(case(&format!("$r = wp_render_widget_control( '{wid}' ); echo null === $r ? 'NULL' : $r;"), move |ctx| {
            ctx.echo(&rf_widgets::api::wp_render_widget_control(ctx, wid).unwrap_or_else(|| "NULL".into()));
        }));
    }
    cases.push(case("echo json_encode( array_map( function( $i ) { return array( $i->ID, $i->title, $i->type_label, $i->url, isset( $i->_invalid ) ? $i->_invalid : null, $i->classes ); }, wp_get_nav_menu_items( 'Site', array( 'post_status' => 'any' ) ) ), JSON_UNESCAPED_SLASHES );", |ctx| {
        let items = nav_menu::wp_get_nav_menu_items(ctx, &json!("Site"), &json!({"post_status": "any"})).unwrap_or_default();
        let rows: Vec<Value> = items.iter().map(|i| json!([i["ID"], i["title"], i["type_label"], i["url"], i.get("_invalid").cloned().unwrap_or(Value::Null), i["classes"]])).collect();
        ctx.echo(&rf_core::util::php_json_encode(&Value::Array(rows), rf_core::util::JsonFlags { unescaped_slashes: true, ..Default::default() }));
    }));
    cases.push(case("do_action( 'admin_head-widgets.php' ); do_action( 'admin_print_scripts-widgets.php' ); do_action( 'admin_enqueue_scripts', 'widgets.php' ); $skip = array( 'editor', 'quicktags', 'wplink', 'jquery-ui-autocomplete', 'media-upload', 'code-editor', 'htmlhint', 'csslint', 'buttons', 'editor-buttons', 'wp-emoji-styles' ); echo json_encode( array_values( array_diff( wp_scripts()->queue, $skip ) ) ), json_encode( array_values( array_diff( wp_styles()->queue, $skip ) ) ); foreach ( get_current_screen()->get_help_tabs() as $t ) { echo $t['id'], $t['title'], $t['content']; }", |ctx| {
        rf_core::hooks::do_action(ctx, "admin_head-widgets.php", &[]);
        rf_core::hooks::do_action(ctx, "admin_print_scripts-widgets.php", &[]);
        rf_core::hooks::do_action(ctx, "admin_enqueue_scripts", &[json!("widgets.php")]);
        // wp_enqueue_editor() / wp_enqueue_code_editor() are slots (rf-admin-content /
        // rf-admin-site), and wp-admin/includes/admin-filters.php is not loaded on the PHP side.
        let skip = ["editor", "quicktags", "wplink", "jquery-ui-autocomplete", "media-upload", "code-editor", "htmlhint", "csslint", "buttons", "editor-buttons", "wp-emoji-styles"];
        let keep = |q: Vec<String>| q.into_iter().filter(|h| !skip.contains(&h.as_str())).collect::<Vec<_>>();
        let sq = keep(rf_assets::scripts::with_scripts(ctx, vec![], |s| s.deps.queue.clone()));
        let stq = keep(rf_assets::styles::with_styles(ctx, vec![], |s| s.deps.queue.clone()));
        ctx.echo(&php_json(&json!(sq)));
        ctx.echo(&php_json(&json!(stq)));
        if let Some(screen) = rf_admin::screen::get_current_screen(ctx) {
            for t in screen.borrow().get_help_tabs() {
                ctx.echo(&format!("{}{}{}", t.id, t.title, t.content));
            }
        }
    }));
    for (handle, key) in [("text-widgets", "after"), ("custom-html-widgets", "after"), ("media-widgets", "after"), ("media-audio-widget", "after"), ("media-image-widget", "after"), ("media-gallery-widget", "after"), ("media-video-widget", "after"), ("media-widgets", "data")] {
        // The custom HTML widget's init settings come from wp_enqueue_code_editor() (a slot).
        cases.push(case(&format!("echo preg_replace( '/customHtmlWidgets\\.init\\( .*? \\);/', 'INIT', json_encode( wp_scripts()->get_data( '{handle}', '{key}' ), JSON_UNESCAPED_SLASHES ) );"), move |ctx| {
            let v = rf_assets::scripts::with_scripts(ctx, Value::Bool(false), |s| s.get_data(handle, key).cloned().unwrap_or(Value::Bool(false)));
            let out = rf_core::util::php_json_encode(&v, rf_core::util::JsonFlags { unescaped_slashes: true, ..Default::default() });
            ctx.echo(&regex::Regex::new(r"customHtmlWidgets\.init\( .*? \);").unwrap().replace_all(&out, "INIT"));
        }));
    }
    cases.push(case("do_action( 'admin_footer-widgets.php' );", |ctx| rf_core::hooks::do_action(ctx, "admin_footer-widgets.php", &[])));
    cases.push(case("wp_list_widget_controls( 'sidebar-1', 'One' );", |ctx| rf_widgets::admin::wp_list_widget_controls(ctx, "sidebar-1", "One")));
    cases.push(case("wp_list_widget_controls( 'sidebar-2', 'Two' );", |ctx| rf_widgets::admin::wp_list_widget_controls(ctx, "sidebar-2", "Two")));
    cases.push(case("wp_list_widget_controls( 'wp_inactive_widgets' );", |ctx| rf_widgets::admin::wp_list_widget_controls(ctx, "wp_inactive_widgets", "")));
    cases.push(case("wp_list_widgets();", rf_widgets::admin::wp_list_widgets));
    let _ = ids;
    compare_admin("admin parts", &app, db, 1, &prelude, |ctx| {
        rust_prelude(ctx);
        rf_admin::screen::set_current_screen(ctx, "widgets").expect("screen");
        api::set_sidebars_widgets_global(ctx, api::wp_get_sidebars_widgets(ctx));
    }, &cases);
}

/// `update()` of every widget for an administrator and for an author (no
/// `unfiltered_html`), as the widgets screen / REST API call it.
#[test]
fn widget_updates_by_role() {
    let db = "rf_test_widgets_ext_updates";
    let Some((app, _)) = seeded(db, "wp_insert_user( array( 'user_login' => 'writer', 'user_pass' => 'x', 'role' => 'author' ) );") else { return };
    let author: u64 = php_eval(db, 1, "echo get_user_by( 'login', 'writer' )->ID;").trim().parse().expect("author id");
    let list: Vec<(&str, &str, Value)> = vec![
        ("text", "array( 'title' => '<b>T</b>', 'text' => '<script>x</script><p onclick=\"y\">p</p>', 'filter' => 'content', 'visual' => '1' )", json!({"title": "<b>T</b>", "text": "<script>x</script><p onclick=\"y\">p</p>", "filter": "content", "visual": "1"})),
        ("text", "array( 'title' => 'x', 'text' => 'plain', 'filter' => 'on' )", json!({"title": "x", "text": "plain", "filter": "on"})),
        ("custom_html", "array( 'title' => '<i>h</i>', 'content' => '<script>x</script><iframe src=\"https://a.b\"></iframe>' )", json!({"title": "<i>h</i>", "content": "<script>x</script><iframe src=\"https://a.b\"></iframe>"})),
        ("block", "array( 'content' => '<!-- wp:paragraph --><p onclick=\"x\">a<script>b</script></p><!-- /wp:paragraph -->' )", json!({"content": "<!-- wp:paragraph --><p onclick=\"x\">a<script>b</script></p><!-- /wp:paragraph -->"})),
        ("links", "array( 'images' => '1', 'name' => '', 'description' => 'on', 'rating' => '', 'category' => '7', 'orderby' => 'bogus', 'limit' => '3' )", json!({"images": "1", "name": "", "description": "on", "rating": "", "category": "7", "orderby": "bogus", "limit": "3"})),
        ("links", "array( 'orderby' => 'rand', 'limit' => '' )", json!({"orderby": "rand", "limit": ""})),
        ("media_audio", "array( 'title' => 'A<b>', 'url' => 'https://example.com/a.mp3', 'mp3' => 'https://example.com/a.mp3', 'loop' => '1', 'preload' => 'auto', 'attachment_id' => '0' )", json!({"title": "A<b>", "url": "https://example.com/a.mp3", "mp3": "https://example.com/a.mp3", "loop": "1", "preload": "auto", "attachment_id": "0"})),
        ("media_video", "array( 'url' => 'https://www.youtube.com/watch?v=abc', 'preload' => 'bogus', 'autoplay' => 'true', 'content' => '<track src=\"x.vtt\" /><script>a</script>' )", json!({"url": "https://www.youtube.com/watch?v=abc", "preload": "bogus", "autoplay": "true", "content": "<track src=\"x.vtt\" /><script>a</script>"})),
        ("media_image", "array( 'url' => 'https://example.com/i.png', 'image_classes' => 'a  b<c', 'link_classes' => ' x ', 'link_rel' => 'nofollow <x>', 'link_target_blank' => 'on', 'image_title' => '<b>t</b>', 'caption' => '<em>c</em><script>s</script>', 'size' => 'medium', 'height' => '-5', 'width' => 'abc' )", json!({"url": "https://example.com/i.png", "image_classes": "a  b<c", "link_classes": " x ", "link_rel": "nofollow <x>", "link_target_blank": "on", "image_title": "<b>t</b>", "caption": "<em>c</em><script>s</script>", "size": "medium", "height": "-5", "width": "abc"})),
        ("media_gallery", "array( 'ids' => array( '3', 'x', 5 ), 'columns' => '12', 'size' => 'large', 'orderby_random' => '1', 'link_type' => 'none' )", json!({"ids": ["3", "x", 5], "columns": "12", "size": "large", "orderby_random": "1", "link_type": "none"})),
        // (A URL without "http" makes PHP's wp_widget_rss_process() loop forever.)
        ("rss", "array( 'url' => ' <b>http://127.0.0.1:9/feed</b> ', 'title' => '<b>x</b>', 'items' => '0', 'show_summary' => 'on', 'error' => 'e' )", json!({"url": " <b>http://127.0.0.1:9/feed</b> ", "title": "<b>x</b>", "items": "0", "show_summary": "on", "error": "e"})),
        ("nav_menu", "array( 'title' => '<b>n</b>', 'nav_menu' => 'abc' )", json!({"title": "<b>n</b>", "nav_menu": "abc"})),
        ("tag_cloud", "array( 'title' => 'c', 'taxonomy' => 'nope' )", json!({"title": "c", "taxonomy": "nope"})),
        ("categories", "array( 'count' => '', 'hierarchical' => 'x' )", json!({"count": "", "hierarchical": "x"})),
        ("recent-posts", "array( 'number' => 'abc' )", json!({"number": "abc"})),
    ];
    let cases: Vec<Case> = list
        .into_iter()
        .map(|(id_base, pn, rn)| {
            let id = id_base.to_string();
            case(&format!("$w = $GLOBALS['wp_widget_factory']->get_widget_object( '{id_base}' ); echo json_encode( $w->update( {pn}, array() ), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE );"), move |ctx| {
                let w = rf_widgets::widget::get_widget_object(ctx, &id).expect("widget");
                let r = w.imp.update(ctx, &w, &rn, &json!([]));
                ctx.echo(&serde_json::to_string(&r).unwrap());
            })
        })
        .collect();
    for user in [1, author] {
        compare_admin(&format!("updates user {user}"), &app, db, user, PHP_PRELUDE, rust_prelude, &cases);
    }
}

const MEDIA_SEED: &str = r#"
$ids = array();
$img = wp_insert_attachment( array( 'post_title' => 'Photo <1>', 'post_excerpt' => 'Stored caption', 'post_mime_type' => 'image/jpeg', 'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2026/03/photo.jpg', 'post_status' => 'inherit' ), '2026/03/photo.jpg' );
update_post_meta( $img, '_wp_attachment_image_alt', 'Stored alt' );
wp_update_attachment_metadata( $img, array( 'width' => 1200, 'height' => 800, 'file' => '2026/03/photo.jpg', 'sizes' => array( 'thumbnail' => array( 'file' => 'photo-150x150.jpg', 'width' => 150, 'height' => 150, 'mime-type' => 'image/jpeg' ), 'medium' => array( 'file' => 'photo-300x200.jpg', 'width' => 300, 'height' => 200, 'mime-type' => 'image/jpeg' ), 'large' => array( 'file' => 'photo-1024x683.jpg', 'width' => 1024, 'height' => 683, 'mime-type' => 'image/jpeg' ) ), 'image_meta' => array() ) );
$img2 = wp_insert_attachment( array( 'post_title' => 'Second', 'post_mime_type' => 'image/png', 'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2026/03/second.png', 'post_status' => 'inherit' ), '2026/03/second.png' );
wp_update_attachment_metadata( $img2, array( 'width' => 100, 'height' => 100, 'file' => '2026/03/second.png', 'sizes' => array(), 'image_meta' => array() ) );
$snd = wp_insert_attachment( array( 'post_title' => 'Song', 'post_mime_type' => 'audio/mpeg', 'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2026/03/song.mp3', 'post_status' => 'inherit' ), '2026/03/song.mp3' );
$vid = wp_insert_attachment( array( 'post_title' => 'Clip', 'post_mime_type' => 'video/mp4', 'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2026/03/clip.mp4', 'post_status' => 'inherit' ), '2026/03/clip.mp4' );
wp_update_attachment_metadata( $vid, array( 'width' => 640, 'height' => 360 ) );
echo json_encode( array( 'img' => $img, 'img2' => $img2, 'snd' => $snd, 'vid' => $vid ) );
"#;

/// The media widgets with real attachments (sizes, captions, links, galleries, audio/video).
#[test]
fn media_widgets_with_attachments() {
    let db = "rf_test_widgets_ext_media";
    let Some((app, out)) = app_seeded(db, MEDIA_SEED) else { return };
    let ids: Value = serde_json::from_str(out.trim()).expect("ids");
    let n = |k: &str| ids[k].as_i64().unwrap_or(0);
    let (img, img2, snd, vid) = (n("img"), n("img2"), n("snd"), n("vid"));
    let list: Vec<(&str, Value)> = vec![
        ("WP_Widget_Media_Image", json!({"attachment_id": img, "size": "medium", "title": "Pic"})),
        ("WP_Widget_Media_Image", json!({"attachment_id": img, "size": "full", "link_type": "file", "caption": "My <b>cap</b>", "alt": ""})),
        ("WP_Widget_Media_Image", json!({"attachment_id": img, "size": "large", "link_type": "post", "link_target_blank": true, "link_rel": "nofollow", "link_classes": "lc", "image_classes": "ic", "image_title": "T"})),
        ("WP_Widget_Media_Image", json!({"attachment_id": img, "size": "custom", "width": 99, "height": 66, "link_type": "custom", "link_url": "https://example.com/?a=1&b=2"})),
        ("WP_Widget_Media_Image", json!({"attachment_id": img2, "size": "thumbnail"})),
        ("WP_Widget_Media_Image", json!({"attachment_id": snd, "size": "medium"})),
        ("WP_Widget_Media_Image", json!({"attachment_id": 0, "url": "", "title": "Empty"})),
        ("WP_Widget_Media_Gallery", json!({"ids": [img, img2], "columns": 2, "size": "thumbnail", "link_type": "file"})),
        ("WP_Widget_Media_Gallery", json!({"ids": [img2, img], "orderby_random": false, "link_type": "post", "title": "G"})),
        ("WP_Widget_Media_Gallery", json!({"ids": [snd]})),
        ("WP_Widget_Media_Audio", json!({"attachment_id": snd, "title": "A", "loop": true, "preload": "auto"})),
        ("WP_Widget_Media_Audio", json!({"attachment_id": 0, "url": "https://example.com/x.ogg"})),
        ("WP_Widget_Media_Audio", json!({"attachment_id": img})),
        ("WP_Widget_Media_Video", json!({"attachment_id": vid, "title": "V", "autoplay": true})),
        ("WP_Widget_Media_Video", json!({"attachment_id": 0, "url": "https://www.youtube.com/watch?v=abcdefghijk"})),
        ("WP_Widget_Media_Video", json!({"attachment_id": 0, "url": "https://vimeo.com/123456", "content": "<track srclang=\"en\" src=\"https://example.com/t.vtt\" kind=\"subtitles\" />"})),
        ("WP_Widget_Media_Video", json!({"attachment_id": 0, "url": "https://example.com/v.webm", "preload": "none", "loop": true})),
    ];
    let cases: Vec<Case> = list
        .into_iter()
        .map(|(class, inst)| {
            let php_inst = format!("json_decode( '{}', true )", inst.to_string().replace('\\', "\\\\").replace('\'', "\\'"));
            let class_s = class.to_string();
            case(&format!("the_widget( '{class}', {php_inst} );"), move |ctx| api::the_widget(ctx, &class_s, &inst, &json!({})))
        })
        .collect();
    for user in [0u64, 1] {
        compare(&format!("media widgets user {user}"), &app, db, "/", user, false, "", |_| {}, &cases);
    }
}

/// `wp_maybe_load_widgets()` → `_admin_menu` → `wp_widgets_add_menu()` (block theme: appended
/// to `$submenu['themes.php']`; no `widgets` theme support without registered sidebars).
#[test]
fn admin_widgets_menu() {
    let db = "rf_test_widgets_ext_menu";
    let Some((app, _ids)) = seeded(db, "") else { return };
    let stub = "array( 5 => array( 'Themes', 'switch_themes', 'themes.php' ), 6 => array( 'Editor', 'edit_theme_options', 'site-editor.php' ), 10 => array( 'Menus', 'edit_theme_options', 'nav-menus.php' ) )";
    let dump = "$o = array(); foreach ( $GLOBALS['submenu'] as $p => $l ) { foreach ( $l as $k => $v ) { $o[] = array( $p, $k, $v ); } } echo json_encode( $o ), has_action( '_admin_menu', 'wp_widgets_add_menu' );";
    fn rust_dump(ctx: &Ctx) {
        let rows: Vec<Value> = rf_admin::state::read_state(ctx, |s| {
            s.submenu.iter().flat_map(|(p, l)| l.items.iter().map(move |(k, v)| json!([p, k, v.0]))).collect()
        });
        ctx.echo(&php_json(&Value::Array(rows)));
        if let Some(p) = rf_core::hooks::has_action_id(ctx, "_admin_menu", "wp_widgets_add_menu") {
            ctx.echo(&p.to_string());
        }
    }
    fn stub_rust(ctx: &Ctx, with_themes: bool) {
        rf_admin::state::with_state(ctx, |s| {
            s.submenu.clear();
            if with_themes {
                let l = s.submenu.entry("themes.php".into()).or_default();
                l.set(5, rf_admin::state::MenuItem::new(&["Themes", "switch_themes", "themes.php"]));
                l.set(6, rf_admin::state::MenuItem::new(&["Editor", "edit_theme_options", "site-editor.php"]));
                l.set(10, rf_admin::state::MenuItem::new(&["Menus", "edit_theme_options", "nav-menus.php"]));
            }
        });
    }
    let cases: Vec<Case> = vec![
        case(&format!("$GLOBALS['submenu'] = array( 'themes.php' => {stub} ); do_action( '_admin_menu' ); {dump}"), |ctx| {
            stub_rust(ctx, true);
            rf_core::hooks::do_action(ctx, "_admin_menu", &[]);
            rust_dump(ctx);
        }),
        case(&format!("$GLOBALS['submenu'] = array(); do_action( '_admin_menu' ); {dump}"), |ctx| {
            stub_rust(ctx, false);
            rf_core::hooks::do_action(ctx, "_admin_menu", &[]);
            rust_dump(ctx);
        }),
    ];
    for user in [0u64, 1] {
        compare_admin(&format!("widgets menu with sidebars user {user}"), &app, db, user, PHP_PRELUDE, rust_prelude, &cases);
        compare_admin(&format!("widgets menu without sidebars user {user}"), &app, db, user, "", |_| {}, &cases);
    }
}

/// `WP_Widget::_register()` with non-canonical numeric option keys (`'1.5'`, `'07'` stay
/// string keys; `is_numeric()` still registers them) and a `null` stored instance.
#[test]
fn odd_instance_keys() {
    let db = "rf_test_widgets_ext_keys";
    let Some((app, _ids)) = seeded(db, "update_option( 'widget_search', array( '1.5' => array( 'title' => 'Half' ), '07' => array( 'title' => 'Seven' ), 3 => null, 4 => array( 'title' => 'Four' ), '_multiwidget' => 1 ) );") else { return };
    let cases: Vec<Case> = vec![
        case("echo json_encode( array_values( array_filter( array_keys( $GLOBALS['wp_registered_widgets'] ), function( $k ) { return 0 === strpos( $k, 'search-' ); } ) ) );", |ctx| {
            let keys: Vec<String> = api::registered_widgets(ctx).into_iter().map(|(k, _)| k).filter(|k| k.starts_with("search-")).collect();
            ctx.echo(&php_json(&json!(keys)));
        }),
        case("$o = $GLOBALS['wp_widget_factory']->get_widget_object( 'search' ); foreach ( array( 3, 4, '1.5', '07', 9 ) as $n ) { echo $n, ':'; $o->display_callback( array( 'before_widget' => '[', 'after_widget' => ']', 'before_title' => '<', 'after_title' => '>' ), $n ); }", |ctx| {
            let o = rf_widgets::widget::get_widget_object(ctx, "search").expect("search widget");
            for n in [json!(3), json!(4), json!("1.5"), json!("07"), json!(9)] {
                ctx.echo(&format!("{}:", rf_core::php::to_php_string(&n)));
                rf_widgets::widget::display_callback(ctx, &o, &json!({"before_widget": "[", "after_widget": "]", "before_title": "<", "after_title": ">"}), &n);
            }
        }),
        case("dynamic_sidebar( 'sidebar-1' );", |ctx| {
            api::dynamic_sidebar(ctx, &json!("sidebar-1"));
        }),
    ];
    compare("odd instance keys", &app, db, "/", 0, false, PHP_PRELUDE, rust_prelude, &cases);
}
