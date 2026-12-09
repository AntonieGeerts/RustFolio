//! Differential tests: core/navigation (+ link, submenu, page-list, home-link,
//! overlay-close) vs PHP on the same DB copy.

mod common;
use common::*;

fn cases(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

const SEED: &str = r#"
$child = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Child Page', 'post_name' => 'child-page', 'post_status' => 'publish', 'post_parent' => 2, 'menu_order' => 1, 'post_content' => '' ) );
wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Grand <em>Child</em>', 'post_name' => 'grand-child', 'post_status' => 'publish', 'post_parent' => $child, 'post_content' => '' ) );
wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'About', 'post_name' => 'about', 'post_status' => 'publish', 'menu_order' => 2, 'post_content' => '' ) );
wp_insert_post( array( 'post_type' => 'page', 'post_title' => '', 'post_name' => 'untitled', 'post_status' => 'publish', 'menu_order' => 3, 'post_content' => '' ) );
$cat = wp_insert_term( 'News & Views', 'category', array( 'slug' => 'news' ) );
wp_insert_post( array(
	'post_type'    => 'wp_template_part',
	'post_name'    => 'my-overlay',
	'post_title'   => 'My overlay',
	'post_status'  => 'publish',
	'post_content' => '<!-- wp:navigation-overlay-close {"displayMode":"both","text":"Shut"} /--><!-- wp:navigation {"ref":4,"overlayMenu":"never"} /--><!-- wp:image {"sizeSlug":"large"} --><figure class="wp-block-image size-large"><img src="http://127.0.0.1:8081/x.png" alt=""/></figure><!-- /wp:image -->',
	'tax_input'    => array( 'wp_theme' => array( 'twentytwentyfive' ), 'wp_template_part_area' => array( 'navigation-overlay' ) ),
) );
"#;

const INLINE: &str = r##"<!-- wp:navigation-link {"label":"Sample","type":"page","id":2,"url":"http://127.0.0.1:8081/?page_id=2","kind":"post-type"} /--><!-- wp:navigation-link {"label":"Ext <b>bold</b>","url":"https://example.com/a b?x=%20y","opensInNewTab":true,"rel":"nofollow","title":"T \"q\"","description":"A desc"} /--><!-- wp:navigation-submenu {"label":"Sub","url":"#sub"} --><!-- wp:navigation-link {"label":"Child","url":"/child"} /--><!-- wp:navigation-link {"label":"Draft","type":"page","id":3,"url":"/?page_id=3","kind":"post-type"} /--><!-- /wp:navigation-submenu --><!-- wp:home-link {"label":"Start"} /-->"##;

fn nav(attrs: &str, inner: &str) -> String {
    if inner.is_empty() {
        format!("<!-- wp:navigation {attrs} /-->")
    } else {
        format!("<!-- wp:navigation {attrs} -->{inner}<!-- /wp:navigation -->")
    }
}

fn navigation_cases() -> Vec<String> {
    let mut c = cases(&[
        "<!-- wp:navigation {\"ref\":4} /-->",
        "<!-- wp:navigation /-->",
        "<!-- wp:navigation {\"ref\":999} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"always\",\"hasIcon\":false} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlayMenu\":\"never\",\"layout\":{\"type\":\"flex\",\"orientation\":\"vertical\",\"justifyContent\":\"right\",\"flexWrap\":\"nowrap\"}} /-->",
        "<!-- wp:navigation {\"ref\":4,\"icon\":\"menu\",\"textColor\":\"contrast\",\"backgroundColor\":\"base\",\"overlayBackgroundColor\":\"accent-1\",\"overlayTextColor\":\"accent-2\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"customTextColor\":\"#123456\",\"customBackgroundColor\":\"#abcdef\",\"customOverlayBackgroundColor\":\"#000\",\"customOverlayTextColor\":\"#fff\",\"style\":{\"typography\":{\"fontSize\":\"18px\",\"textTransform\":\"uppercase\"},\"spacing\":{\"blockGap\":\"2rem\"}}} /-->",
        "<!-- wp:navigation {\"ref\":4,\"fontSize\":\"large\",\"className\":\"is-style-x my-nav\",\"align\":\"wide\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlay\":\"my-overlay\",\"overlayMenu\":\"always\"} /-->",
        "<!-- wp:navigation {\"ref\":4,\"overlay\":\"does-not-exist\",\"overlayMenu\":\"mobile\"} /-->",
    ]);
    c.push(nav("", INLINE));
    c.push(nav("{\"openSubmenusOnClick\":true}", INLINE));
    c.push(nav("{\"showSubmenuIcon\":false,\"overlayMenu\":\"never\"}", INLINE));
    c.push(nav("{\"submenuVisibility\":\"always\",\"overlayMenu\":\"never\"}", INLINE));
    c.push(nav("{\"submenuVisibility\":\"click\",\"textColor\":\"contrast\",\"overlayTextColor\":\"base\",\"overlayBackgroundColor\":\"contrast\"}", INLINE));
    c.push(nav("{\"overlayMenu\":\"never\"}", "<!-- wp:page-list /-->"));
    c.push(nav("{\"openSubmenusOnClick\":true,\"overlayMenu\":\"never\"}", "<!-- wp:page-list /-->"));
    c.push(nav("{\"overlayMenu\":\"never\"}", "<!-- wp:navigation-submenu {\"label\":\"Pages\",\"url\":\"#\"} --><!-- wp:page-list /--><!-- /wp:navigation-submenu -->"));
    c.push(nav("{\"overlayMenu\":\"never\"}", "<!-- wp:search {\"showLabel\":false,\"buttonUseIcon\":true} /--><!-- wp:site-title /--><!-- wp:social-links --><ul class=\"wp-block-social-links\"><!-- wp:social-link {\"url\":\"https://wordpress.org\",\"service\":\"wordpress\"} /--></ul><!-- /wp:social-links -->"));
    c.push(nav("{\"overlayMenu\":\"never\"}", "<!-- wp:navigation-link {\"label\":\"Cat\",\"type\":\"category\",\"id\":1,\"url\":\"/?cat=1\",\"kind\":\"taxonomy\"} /--><!-- wp:navigation-link {\"label\":\"\",\"url\":\"/empty\"} /--><!-- wp:navigation-link {\"label\":\"No url\"} /-->"));
    c.push(nav("{\"maxNestingLevel\":1,\"overlayMenu\":\"never\"}", "<!-- wp:navigation-submenu {\"label\":\"Deep\",\"type\":\"page\",\"id\":2,\"kind\":\"post-type\",\"url\":\"/?page_id=2\"} --><!-- wp:navigation-submenu {\"label\":\"Deeper\"} --><!-- wp:navigation-link {\"label\":\"Leaf\",\"url\":\"/leaf\"} /--><!-- /wp:navigation-submenu --><!-- /wp:navigation-submenu -->"));
    c.push(nav("", ""));
    c.push(nav("{\"ref\":4}", ""));
    c
}

#[test]
fn navigation_front() {
    let db = "rf_test_blsite_nav";
    let Some(app) = app_seeded(db, &[], SEED) else { return };
    let cases = navigation_cases();
    compare_request("navigation /", &app, db, "/", 0, false, &cases);
}

#[test]
fn navigation_on_page() {
    let db = "rf_test_blsite_navpage";
    let Some(app) = app_seeded(db, &[], SEED) else { return };
    let cases = navigation_cases();
    compare_request("navigation /?page_id=2", &app, db, "/?page_id=2", 0, true, &cases);
    let home = cases_home();
    compare_request("navigation home /", &app, db, "/", 0, true, &home);
}

fn cases_home() -> Vec<String> {
    cases(&[
        "<!-- wp:home-link /-->",
        "<!-- wp:home-link {\"label\":\"<i>Home</i>\",\"opensInNewTab\":true,\"description\":\"d\"} /-->",
        "<!-- wp:navigation {\"overlayMenu\":\"never\",\"textColor\":\"contrast\",\"style\":{\"color\":{\"background\":\"#eee\"}}} --><!-- wp:home-link /--><!-- wp:page-list /--><!-- /wp:navigation -->",
        "<!-- wp:page-list {\"parentPageID\":2} /-->",
        "<!-- wp:page-list {\"parentPageID\":12345} /-->",
        "<!-- wp:page-list {\"className\":\"x\"} /-->",
    ])
}

#[test]
fn standalone_items() {
    let db = "rf_test_blsite_items";
    let Some(app) = app_seeded(db, &[], SEED) else { return };
    let mut c = cases_home();
    c.extend(cases(&[
        "<!-- wp:navigation-link {\"label\":\"Solo\",\"url\":\"/solo\"} /-->",
        "<!-- wp:navigation-link {\"label\":\"Solo\",\"url\":\"javascript:alert(1)\"} /-->",
        "<!-- wp:navigation-link {\"label\":\"Q\",\"url\":\"http://127.0.0.1:8081/?s=a%20b&x[]=1\"} /-->",
        "<!-- wp:navigation-submenu {\"label\":\"S\",\"url\":\"/s\"} --><!-- wp:navigation-link {\"label\":\"C\",\"url\":\"/c\"} /--><!-- /wp:navigation-submenu -->",
        "<!-- wp:navigation-submenu {\"label\":\"Empty\"} /-->",
        "<!-- wp:navigation-overlay-close /-->",
        "<!-- wp:navigation-overlay-close {\"displayMode\":\"text\",\"text\":\"<b>Bye</b>\"} /-->",
        "<!-- wp:navigation-overlay-close {\"displayMode\":\"both\",\"className\":\"c\"} /-->",
        "<!-- wp:page-list-item {\"label\":\"x\"} /-->",
    ]));
    compare_request("standalone items", &app, db, "/", 0, false, &c);
    compare_request("standalone items on page", &app, db, "/?page_id=2", 0, true, &c);
}

#[test]
fn navigation_default_fallback_created() {
    let db = "rf_test_blsite_navfb";
    let Some(app) = app(db, &["DELETE FROM wp_posts WHERE ID = 4"]) else { return };
    let c = cases(&["<!-- wp:navigation /-->", "<!-- wp:navigation {\"overlayMenu\":\"never\"} /-->"]);
    // Rust renders first and creates the default fallback `wp_navigation` post; PHP then
    // finds it as the most recently published menu.
    compare_request("navigation fallback", &app, db, "/", 0, false, &c);
    let php = php_eval(db, 0, "$p = get_posts( array( 'post_type' => 'wp_navigation', 'post_status' => 'publish' ) ); echo count( $p ), '|', $p[0]->post_content, '|', $p[0]->post_title, '|', $p[0]->post_name;");
    assert_eq!(php, "1|<!-- wp:page-list /-->|Navigation|navigation");
}
