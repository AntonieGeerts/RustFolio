//! Differential tests: template-part (TT5 header/footer, customized parts, recursion),
//! pattern, block (synced patterns) and breadcrumbs vs PHP on the same DB copy.

mod common;
use common::*;

fn cases(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

const SEED: &str = r#"
$ids = array();
$tp = function ( $slug, $content, $area, $theme = 'twentytwentyfive' ) {
	return wp_insert_post( array(
		'post_type'    => 'wp_template_part',
		'post_name'    => $slug,
		'post_title'   => ucfirst( $slug ),
		'post_status'  => 'publish',
		'post_content' => $content,
		'tax_input'    => array( 'wp_theme' => array( $theme ), 'wp_template_part_area' => array( $area ) ),
	) );
};
$ids['custom'] = $tp( 'custom-part', '<!-- wp:paragraph --><p>Custom "part" -- isn\'t it? :) [gallery ids="0"]</p><!-- /wp:paragraph --><!-- wp:site-title {"level":0} /-->', 'footer' );
$ids['loop'] = $tp( 'loop', '<!-- wp:paragraph --><p>Loop</p><!-- /wp:paragraph --><!-- wp:template-part {"slug":"loop"} /-->', 'uncategorized' );
$ids['weird'] = $tp( 'weird-area', '<p>Weird ]]> area</p>', 'no-such-area' );
$ids['other'] = $tp( 'other-theme-part', '<p>Other</p>', 'header', 'twentytwentyfour' );
$wb = function ( $title, $content, $status = 'publish', $pw = '' ) {
	return wp_insert_post( array( 'post_type' => 'wp_block', 'post_title' => $title, 'post_status' => $status, 'post_password' => $pw, 'post_content' => $content ) );
};
$ids['synced'] = $wb( 'Synced', '<!-- wp:paragraph --><p>Synced "content"</p><!-- /wp:paragraph --><!-- wp:site-tagline /--><!-- wp:search {"buttonUseIcon":true} /-->' );
$ids['self'] = wp_insert_post( array( 'post_type' => 'wp_block', 'post_title' => 'Self', 'post_status' => 'publish', 'post_content' => '' ) );
wp_update_post( array( 'ID' => $ids['self'], 'post_content' => '<!-- wp:paragraph --><p>Self</p><!-- /wp:paragraph --><!-- wp:block {"ref":' . $ids['self'] . '} /-->' ) );
$ids['draft'] = $wb( 'Draft', '<p>draft</p>', 'draft' );
$ids['pw'] = $wb( 'Protected', '<p>pw</p>', 'publish', 'secret' );
$ids['embed'] = $wb( 'Embed', "<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->\n\nhttps://127.0.0.1:8081/not-an-embed\n" );
$parent = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Parent', 'post_name' => 'parent', 'post_status' => 'publish', 'post_parent' => 2 ) );
$ids['child'] = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Child <i>page</i>', 'post_name' => 'child', 'post_status' => 'publish', 'post_parent' => $parent ) );
$c1 = wp_insert_term( 'Parent Cat', 'category', array( 'slug' => 'parent-cat' ) );
$c2 = wp_insert_term( 'Child & Cat', 'category', array( 'slug' => 'child-cat', 'parent' => $c1['term_id'] ) );
$ids['cat'] = $c2['term_id'];
$ids['post'] = wp_insert_post( array( 'post_type' => 'post', 'post_title' => 'Categorized', 'post_name' => 'categorized', 'post_status' => 'publish', 'post_date' => '2024-03-15 10:00:00', 'post_category' => array( $c2['term_id'] ), 'post_content' => 'a<!--nextpage-->b' ) );
echo json_encode( $ids );
"#;

fn seeded(db: &str) -> Option<(std::sync::Arc<rf_core::App>, serde_json::Value)> {
    let (app, out) = app_seeded_out(db, &[], SEED)?;
    let start = out.rfind('{').expect("seed ids");
    Some((app, serde_json::from_str(&out[start..]).expect("seed json")))
}

#[test]
fn template_parts() {
    let db = "rf_test_blsite_tparts";
    let Some((app, _ids)) = seeded(db) else { return };
    let c = cases(&[
        "<!-- wp:template-part {\"slug\":\"header\",\"theme\":\"twentytwentyfive\",\"tagName\":\"header\"} /-->",
        "<!-- wp:template-part {\"slug\":\"footer\",\"theme\":\"twentytwentyfive\",\"tagName\":\"footer\"} /-->",
        "<!-- wp:template-part {\"slug\":\"header\"} /-->",
        "<!-- wp:template-part {\"slug\":\"vertical-header\",\"className\":\"x\"} /-->",
        "<!-- wp:template-part {\"slug\":\"footer-newsletter\",\"tagName\":\"section\"} /-->",
        "<!-- wp:template-part {\"slug\":\"header-large-title\",\"tagName\":\"script\\\"\"} /-->",
        "<!-- wp:template-part {\"slug\":\"custom-part\"} /-->",
        "<!-- wp:template-part {\"slug\":\"custom-part\",\"tagName\":\"aside\",\"align\":\"full\"} /-->",
        "<!-- wp:template-part {\"slug\":\"loop\"} /-->",
        "<!-- wp:template-part {\"slug\":\"weird-area\"} /-->",
        "<!-- wp:template-part {\"slug\":\"other-theme-part\",\"theme\":\"twentytwentyfour\"} /-->",
        "<!-- wp:template-part {\"slug\":\"does-not-exist\"} /-->",
        "<!-- wp:template-part {\"slug\":\"../parts/header\"} /-->",
        "<!-- wp:template-part /-->",
        "<!-- wp:pattern {\"slug\":\"twentytwentyfive/footer\"} /-->",
        "<!-- wp:pattern {\"slug\":\"twentytwentyfive/cta-heading-search\"} /-->",
        "<!-- wp:pattern {\"slug\":\"nope/none\"} /-->",
        "<!-- wp:pattern /-->",
    ]);
    compare_request("template parts /", &app, db, "/", 0, false, &c);
    compare_request("template parts front", &app, db, "/", 0, true, &c);
}

#[test]
fn synced_blocks() {
    let db = "rf_test_blsite_synced";
    let Some((app, ids)) = seeded(db) else { return };
    let id = |k: &str| ids[k].as_u64().unwrap();
    let c: Vec<String> = vec![
        format!("<!-- wp:block {{\"ref\":{}}} /-->", id("synced")),
        format!("<!-- wp:block {{\"ref\":{},\"content\":{{\"x\":{{\"values\":{{\"content\":\"y\"}}}}}}}} /-->", id("synced")),
        format!("<!-- wp:block {{\"ref\":{}}} /-->", id("self")),
        format!("<!-- wp:block {{\"ref\":{}}} /-->", id("draft")),
        format!("<!-- wp:block {{\"ref\":{}}} /-->", id("pw")),
        format!("<!-- wp:block {{\"ref\":{}}} /-->", id("embed")),
        "<!-- wp:block {\"ref\":1} /-->".to_string(),
        "<!-- wp:block {\"ref\":999999} /-->".to_string(),
        "<!-- wp:block /-->".to_string(),
        format!("<!-- wp:group --><div class=\"wp-block-group\"><!-- wp:block {{\"ref\":{}}} /--></div><!-- /wp:group -->", id("synced")),
    ];
    compare_request("synced /", &app, db, "/", 0, false, &c);
}

#[test]
fn breadcrumbs_queries() {
    let db = "rf_test_blsite_crumbs";
    let Some((app, ids)) = seeded(db) else { return };
    let id = |k: &str| ids[k].as_u64().unwrap();
    let c = cases(&[
        "<!-- wp:breadcrumbs /-->",
        "<!-- wp:breadcrumbs {\"showHomeItem\":false,\"separator\":\"\\\\ \\\" >\"} /-->",
        "<!-- wp:breadcrumbs {\"showCurrentItem\":false,\"showOnHomePage\":true} /-->",
        "<!-- wp:breadcrumbs {\"prefersTaxonomy\":true,\"className\":\"c\",\"style\":{\"typography\":{\"fontSize\":\"12px\"}}} /-->",
    ]);
    let uris = vec![
        "/".to_string(),
        "/?paged=2".to_string(),
        format!("/?p={}", id("post")),
        format!("/?p={}&page=2", id("post")),
        format!("/?page_id={}", id("child")),
        "/?page_id=2".to_string(),
        "/?p=1".to_string(),
        format!("/?cat={}", id("cat")),
        format!("/?cat={}&paged=2", id("cat")),
        "/?tag=nonexistent".to_string(),
        "/?s=hello+world+this+is+a+very+long+search+query+with+many+words".to_string(),
        "/?s=x&paged=3".to_string(),
        "/?m=2024".to_string(),
        "/?m=202403".to_string(),
        "/?m=20240315".to_string(),
        "/?year=2024&monthnum=3&day=15&paged=2".to_string(),
        "/?author=1".to_string(),
        "/?p=999999".to_string(),
        "/?post_type=wp_block".to_string(),
    ];
    for uri in uris {
        compare_request(&format!("breadcrumbs {uri}"), &app, db, &uri, 0, true, &c);
    }
}

#[test]
fn block_variations() {
    let db = "rf_test_blsite_variations";
    let Some((app, _ids)) = seeded(db) else { return };
    let ctx = front_ctx(&app, "/", 0);
    for name in ["core/template-part", "core/navigation-link"] {
        let rust = rf_blocks::get_block_type(&ctx, name).expect("block type").get_variations(&ctx);
        assert!(rust.len() >= 3, "{name}: expected variations, got {rust:?}");
        let rust = serde_json::to_string(&rust).unwrap();
        let php = php_eval(
            db,
            0,
            &format!("echo wp_json_encode( WP_Block_Type_Registry::get_instance()->get_registered( {} )->get_variations() );", php_str(name)),
        );
        let php: serde_json::Value = serde_json::from_str(&php).expect("php json");
        assert_same(name, &rust, &serde_json::to_string(&php).unwrap());
    }
}
