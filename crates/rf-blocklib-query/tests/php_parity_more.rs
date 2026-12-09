//! More PHP parity: another theme (Twenty Twenty-Four), pretty permalinks
//! (`/%year%/%monthnum%/%postname%/`), logged-in users, blocks without a post context,
//! recursion guards, the assets / interactivity side effects of the Query block, the
//! `core/post-terms` variations and RSS error paths. Nothing is normalized.

mod common;

use common::Fixture;
use std::sync::OnceLock;

/// Extra content and site setup on top of `common::FIXTURE`.
const SETUP: &str = r#"
switch_theme( 'twentytwentyfour' );
// Finish the switch now (after_switch_theme + rewrite flush): otherwise the first
// requests of the parallel tests would all run it concurrently against the shared DB.
check_theme_switched();
global $wp_rewrite;
$wp_rewrite->set_permalink_structure( '/%year%/%monthnum%/%postname%/' );
flush_rewrite_rules( false );
$carol = wp_insert_user( array( 'user_login' => 'carol', 'user_pass' => 'x', 'user_email' => 'carol@example.com', 'display_name' => 'Carol NoPosts', 'role' => 'author' ) );
$selfref = wp_insert_post( array( 'post_title' => 'Self reference', 'post_status' => 'publish', 'post_date' => '2024-04-01 10:00:00', 'post_author' => 1,
	'post_content' => "<!-- wp:paragraph -->\n<p>Before.</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:post-content /-->" ) );
$recursive = wp_insert_post( array( 'post_title' => 'AAA Recursive', 'post_status' => 'publish', 'post_date' => '2023-12-01 10:00:00', 'post_author' => 1,
	'post_content' => '<!-- wp:latest-posts {"postsToShow":1,"order":"asc","orderBy":"title","displayPostContent":true,"displayPostContentRadio":"full_post"} /-->' ) );
$paged = wp_insert_post( array( 'post_title' => 'Paged post', 'post_status' => 'publish', 'post_date' => '2023-11-01 10:00:00', 'post_author' => $bob,
	'post_content' => "<!-- wp:paragraph -->\n<p>Page one.</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:nextpage -->\n<!--nextpage-->\n<!-- /wp:nextpage -->\n\n<!-- wp:paragraph -->\n<p>Page two.</p>\n<!-- /wp:paragraph -->" ) );
$GLOBALS['rf_extra_ids'] = compact( 'carol', 'selfref', 'recursive', 'paged' );
"#;

fn fx() -> Option<&'static Fixture> {
    static FX: OnceLock<Option<Fixture>> = OnceLock::new();
    FX.get_or_init(|| Fixture::new_with("rf_test_blocklib_query_tt4", SETUP)).as_ref()
}

macro_rules! need {
    () => {
        match fx() {
            Some(f) => f,
            None => return,
        }
    };
}

const POST_ITEM: &str = r###"<!-- wp:post-title {"isLink":true} /-->
<!-- wp:post-date {"isLink":true} /-->
<!-- wp:post-excerpt {"excerptLength":8} /-->
<!-- wp:post-featured-image {"isLink":true,"aspectRatio":"auto","height":"120px","style":{"border":{"top":{"width":"2px","color":"#ff0000"}}},"borderColor":"contrast"} /-->
<!-- wp:post-terms {"term":"category"} /-->
<!-- wp:post-author {"showAvatar":true,"avatarSize":24,"isLink":true,"linkTarget":"_blank"} /-->
<!-- wp:avatar {"isLink":true} /-->
<!-- wp:read-more {"linkTarget":"_blank","justifyContent":"right"} /-->"###;

fn query_markup(attrs: &str, item: &str, pagination_attrs: &str) -> String {
    format!(
        r###"<!-- wp:query {attrs} -->
<div class="wp-block-query"><!-- wp:post-template {{"layout":{{"type":"grid","columnCount":2,"minimumColumnWidth":"12rem"}}}} -->
{item}
<!-- /wp:post-template -->

<!-- wp:query-pagination {pagination_attrs} -->
<!-- wp:query-pagination-previous {{"label":"Newer"}} /-->
<!-- wp:query-pagination-numbers {{"midSize":0}} /-->
<!-- wp:query-pagination-next /-->
<!-- /wp:query-pagination -->

<!-- wp:query-no-results -->
<!-- wp:paragraph -->
<p>Nothing.</p>
<!-- /wp:paragraph -->
<!-- /wp:query-no-results -->

<!-- wp:query-total {{"displayType":"range-display"}} /--></div>
<!-- /wp:query -->"###
    )
}

#[test]
fn pretty_custom_query_loop() {
    let f = need!();
    let m = query_markup(
        r###"{"queryId":11,"query":{"perPage":3,"pages":0,"offset":0,"postType":"post","order":"desc","orderBy":"date","inherit":false}}"###,
        POST_ITEM,
        r###"{"paginationArrow":"chevron","showLabel":false}"###,
    );
    f.check("custom loop home", "/", &m);
    f.check("custom loop page 2", "/?query-11-page=2", &m);
    f.check("custom loop on category archive page 2", "/category/news/?query-11-page=2", &m);
    f.check("custom loop with paged arg", "/page/2/?query-11-page=3", &m);
    f.check_as("custom loop as admin", "/?query-11-page=2", 1, &m);
    f.check_as("custom loop as author alice", "/", f.ids["alice"], &m);
}

#[test]
fn pretty_inherited_query_loop() {
    let f = need!();
    let m = query_markup(r###"{"queryId":12,"query":{"inherit":true,"pages":2}}"###, POST_ITEM, r###"{"paginationArrow":"arrow"}"###);
    for (what, path) in [
        ("home", "/"),
        ("home page 2", "/page/2/"),
        ("category", "/category/news/"),
        ("child category", "/category/news/local/"),
        ("tag", "/tag/red/"),
        ("author", "/author/alice/"),
        ("author without posts", "/author/carol/"),
        ("month", "/2024/02/"),
        ("year", "/2024/"),
        ("search", "/?s=post"),
        ("search pretty", "/search/post/"),
        ("empty search", "/?s=zzzz-none"),
    ] {
        f.check(what, path, &m);
    }
    f.check_as("home as admin", "/", 1, &m);
}

#[test]
fn pretty_widgets() {
    let f = need!();
    let m = r###"<!-- wp:archives {"showPostCounts":true} /-->
<!-- wp:archives {"displayAsDropdown":true,"type":"yearly"} /-->
<!-- wp:archives {"type":"weekly"} /-->
<!-- wp:archives {"type":"postbypost"} /-->
<!-- wp:calendar /-->
<!-- wp:calendar {"month":2,"year":2024} /-->
<!-- wp:calendar {"month":1,"year":2024,"textColor":"contrast","backgroundColor":"base","style":{"elements":{"link":{"color":{"text":"var:preset|color|accent-1"}}}}} /-->
<!-- wp:categories {"displayAsDropdown":true,"showHierarchy":true} /-->
<!-- wp:categories {"showHierarchy":true,"showPostCounts":true} /-->
<!-- wp:categories {"taxonomy":"post_tag","displayAsDropdown":true,"label":"<em>Tags</em>","showLabel":true} /-->
<!-- wp:tag-cloud {"smallestFontSize":"0.8rem","largestFontSize":"1.6rem","showTagCounts":true} /-->
<!-- wp:latest-posts {"postsToShow":4,"displayAuthor":true,"displayPostDate":true,"displayPostContent":true,"excerptLength":3,"layout":{"type":"grid","columnCount":3}} /-->"###;
    for (what, path) in [
        ("home", "/"),
        ("category archive", "/category/news/local/"),
        ("tag archive", "/tag/blue/"),
        ("month archive", "/2024/03/"),
        ("single", "/2024/01/first-post/"),
    ] {
        f.check(what, path, m);
    }
    f.check_as("home as admin", "/", 1, m);
}

const SINGLE: &str = r###"<!-- wp:post-title {"level":0} /-->
<!-- wp:post-title {"isLink":true,"style":{"elements":{"link":{"color":{"text":"#ff0000"}}}}} /-->
<!-- wp:post-date {"displayType":"modified","format":"Y"} /-->
<!-- wp:post-date {"format":"l, F jS"} /-->
<!-- wp:post-date {"format":"human-diff","isLink":true} /-->
<!-- wp:post-date {"metadata":{"bindings":{"datetime":{"source":"core/post-data","args":{"field":"date"}}}},"format":"Y-m-d"} /-->
<!-- wp:post-date {"datetime":"2020-02-29T10:00:00","textAlign":"left"} /-->
<!-- wp:post-author {"showAvatar":false,"showBio":true,"itemsJustification":"center","textAlign":"right"} /-->
<!-- wp:post-author-name {"isLink":true,"linkTarget":"_blank"} /-->
<!-- wp:post-author-biography {"textAlign":"center"} /-->
<!-- wp:post-terms {"term":"post_tag","prefix":"<b>Tags:</b> ","suffix":" <i>end</i>","separator":"<&>"} /-->
<!-- wp:post-terms {"term":"post_format"} /-->
<!-- wp:post-terms {"term":"nonexistent"} /-->
<!-- wp:post-navigation-link {"type":"previous","showTitle":true,"linkLabel":true,"label":"Prev"} /-->
<!-- wp:post-navigation-link {"showTitle":true,"label":"Then","arrow":"chevron"} /-->
<!-- wp:post-navigation-link {"showTitle":true} /-->
<!-- wp:post-navigation-link {"type":"bogus"} /-->
<!-- wp:post-time-to-read {"displayAsRange":true,"averageReadingSpeed":100} /-->
<!-- wp:post-time-to-read {"displayMode":"words","textAlign":"center"} /-->
<!-- wp:post-excerpt {"excerptLength":3,"moreText":"<b>More</b>"} /-->
<!-- wp:post-featured-image {"isLink":true,"linkTarget":"_blank","rel":"noopener","dimRatio":30,"gradient":"gradient-1","customOverlayColor":"#000000","scale":"cover","width":"200px"} /-->
<!-- wp:read-more /-->
<!-- wp:post-content {"tagName":"ARTICLE"} /-->"###;

#[test]
fn pretty_single_posts() {
    let f = need!();
    for (what, path, user) in [
        ("first post", "/2024/01/first-post/", 0),
        ("long post as admin", "/2024/01/second-post/", 1),
        ("protected post", "/2024/02/protected/", 0),
        ("image post", "/2024/03/with-image/", 0),
        ("image post as alice", "/2024/03/with-image/", f.ids["alice"]),
        ("paged post", "/2023/11/paged-post/", 0),
        ("paged post page 2", "/2023/11/paged-post/2/", 0),
        ("self reference", "/2024/04/self-reference/", 0),
        ("recursive latest posts", "/2023/12/aaa-recursive/", 0),
        ("page", "/about/", 0),
    ] {
        f.check_as(what, path, user, SINGLE);
    }
}

/// Blocks without a `postId` context: on an empty search and on the archive of an author
/// without posts there is no global post (`render_block()` adds no post context).
#[test]
fn blocks_without_post_context() {
    let f = need!();
    let m = r###"<!-- wp:post-title /-->
<!-- wp:post-content /-->
<!-- wp:post-date /-->
<!-- wp:post-excerpt /-->
<!-- wp:post-featured-image /-->
<!-- wp:post-terms {"term":"category"} /-->
<!-- wp:post-author {"showAvatar":true,"showBio":true,"byline":"Written by"} /-->
<!-- wp:post-author-name {"isLink":true} /-->
<!-- wp:post-author-biography /-->
<!-- wp:avatar {"isLink":true,"linkTarget":"_blank"} /-->
<!-- wp:read-more /-->
<!-- wp:post-time-to-read /-->
<!-- wp:query-title {"type":"archive"} /-->
<!-- wp:query-title {"type":"post-type"} /-->
<!-- wp:query-title {"type":"search","showSearchTerm":true} /-->
<!-- wp:term-name /-->
<!-- wp:term-count /-->
<!-- wp:term-description /-->
<!-- wp:post-navigation-link /-->"###;
    for (what, path) in [
        ("empty search", "/?s=zzzz-none"),
        ("author without posts", "/author/carol/"),
        ("author alice", "/author/alice/"),
        ("empty category", "/category/empty/"),
    ] {
        f.check(what, path, m);
    }
}

/// Post content recursion (`$seen_ids`) and the latest-posts `$rendering_stack` inside a
/// query loop.
#[test]
fn recursion_guards_in_loop() {
    let f = need!();
    let m = query_markup(
        r###"{"queryId":13,"query":{"perPage":3,"postType":"post","orderBy":"title","order":"asc","inherit":false}}"###,
        "<!-- wp:post-title /-->\n<!-- wp:post-content /-->",
        "{}",
    );
    f.check("content loop", "/", &m);
    let m2 = query_markup(
        r###"{"queryId":14,"query":{"perPage":2,"postType":"post","search":"Self","inherit":false}}"###,
        "<!-- wp:post-content /-->",
        "{}",
    );
    f.check("self reference loop", "/", &m2);
}

/// Nested queries and the enhanced pagination bookkeeping
/// (`block_core_query_disable_enhanced_pagination`).
#[test]
fn nested_enhanced_queries() {
    let f = need!();
    let inner = query_markup(
        r###"{"queryId":21,"query":{"perPage":1,"postType":"page","inherit":false},"enhancedPagination":true}"###,
        "<!-- wp:post-title /-->",
        "{}",
    );
    let outer = query_markup(
        r###"{"queryId":20,"query":{"perPage":2,"postType":"post","inherit":false},"enhancedPagination":true}"###,
        &format!("<!-- wp:post-title {{\"isLink\":true}} /-->\n{inner}"),
        "{}",
    );
    f.check("nested enhanced", "/", &outer);
    f.check("nested enhanced page 2", "/?query-20-page=2&query-21-page=1", &outer);
    let with_plugin_block = outer.replace("<!-- wp:post-title /-->", "<!-- wp:html -->\n<i>x</i>\n<!-- /wp:html -->");
    f.check("nested enhanced, inner dirty", "/", &with_plugin_block);
}

/// The asset and Interactivity API side effects of rendering: enqueued styles, script
/// modules and the `core/router` config (`clientNavigationDisabled`).
#[test]
fn query_assets_and_router_config() {
    let f = need!();
    let plain = query_markup(r###"{"queryId":31,"query":{"perPage":2,"postType":"post","inherit":false}}"###, "<!-- wp:post-title /-->", "{}");
    let enhanced = query_markup(
        r###"{"queryId":32,"query":{"perPage":2,"postType":"post","inherit":false},"enhancedPagination":true}"###,
        "<!-- wp:post-title /-->",
        "{}",
    );
    let dirty = query_markup(
        r###"{"queryId":33,"query":{"perPage":2,"postType":"post","inherit":false},"enhancedPagination":true}"###,
        "<!-- wp:post-title /-->\n<!-- wp:html -->\n<i>x</i>\n<!-- /wp:html -->",
        "{}",
    );
    for (what, markup) in [
        ("plain only", plain.clone()),
        ("enhanced only", enhanced.clone()),
        ("plain then enhanced", format!("{plain}\n{enhanced}")),
        ("enhanced then plain", format!("{enhanced}\n{plain}")),
        ("plain, enhanced, plain", format!("{plain}\n{enhanced}\n{plain}")),
        ("dirty", dirty.clone()),
        ("dirty then clean", format!("{dirty}\n{enhanced}")),
    ] {
        let ctx = f.ctx("/", 0);
        let html = rf_blocks::do_blocks(&ctx, &markup);
        let mut styles: Vec<String> = rf_assets::styles::wp_styles(&ctx).borrow().deps.queue.clone();
        styles.extend(ctx.st::<rf_blocks::BlockAssetsUsed>().borrow().styles.iter().cloned());
        let mut modules: Vec<String> = rf_assets::script_modules::wp_script_modules(&ctx).borrow().get_queue();
        modules.extend(ctx.st::<rf_blocks::BlockAssetsUsed>().borrow().script_modules.iter().cloned());
        for v in [&mut styles, &mut modules] {
            v.sort();
            v.dedup();
        }
        let router = rf_html::interactivity::wp_interactivity_config(&ctx, "core/router", None);
        let rust = serde_json::json!({"styles": styles, "modules": modules, "router": router});
        let php = common::php(
            &f.db,
            0,
            &format!(
                "$_SERVER['REQUEST_URI'] = '/'; wp();
                $html = do_blocks( {m} );
                $styles = array_values( array_unique( wp_styles()->queue ) ); sort( $styles );
                $modules = array_values( array_unique( wp_script_modules()->get_queue() ) ); sort( $modules );
                echo $html, \"\\n@@JSON@@\", json_encode( array( 'styles' => $styles, 'modules' => $modules, 'router' => wp_interactivity_config( 'core/router' ) ) );",
                m = common::php_str(&markup)
            ),
        );
        let (php_html, php_json) = php.split_once("\n@@JSON@@").expect("marker");
        common::assert_same(what, &html, php_html);
        let php_json: serde_json::Value = serde_json::from_str(php_json).unwrap();
        assert_eq!(rust, php_json, "{what}: assets / router config");
    }
}

/// `block_core_post_terms_build_variations()` through `WP_Block_Type::get_variations()`.
#[test]
fn post_terms_variations() {
    let f = need!();
    let ctx = f.ctx("/", 0);
    let bt = rf_blocks::get_block_type(&ctx, "core/post-terms").expect("core/post-terms");
    let rust = serde_json::Value::Array(bt.get_variations(&ctx));
    let php = common::php(&f.db, 0, "echo json_encode( WP_Block_Type_Registry::get_instance()->get_registered( 'core/post-terms' )->get_variations() );");
    let php: serde_json::Value = serde_json::from_str(php.trim()).unwrap();
    assert_eq!(rust, php);
}

#[test]
fn rss_errors_and_defaults() {
    let f = need!();
    let port = common::feed_server();
    let base = format!("http://127.0.0.1:{port}");
    let markup = format!(
        r#"<!-- wp:rss {{"feedURL":"{base}/missing.xml"}} /-->
<!-- wp:rss {{"feedURL":"{base}/feed.xml","itemsToShow":0,"displayDate":true,"blockLayout":"list","columns":4}} /-->
<!-- wp:rss {{"feedURL":"http://127.0.0.1:8081"}} /-->
<!-- wp:rss {{"feedURL":"{base}/page.html","displayAuthor":true}} /-->
<!-- wp:rss {{"feedURL":"{base}/nofeed.html"}} /-->
<!-- wp:rss {{"feedURL":"{base}/plain.txt"}} /-->
<!-- wp:rss {{"feedURL":"{base}/notafeed.xml"}} /-->
<!-- wp:rss {{"feedURL":"{base}/emptybody.xml"}} /-->
<!-- wp:rss {{"feedURL":"{base}/redirect","itemsToShow":1}} /-->"#
    );
    let rust = f.rust_with(
        "/",
        0,
        move |ctx| {
            rf_core::hooks::add_filter(ctx, "http_allowed_safe_ports", "test_port", 10, move |_, v, _| {
                let mut a = v.as_array().cloned().unwrap_or_default();
                a.push(serde_json::json!(port));
                serde_json::Value::Array(a)
            });
        },
        &markup,
    );
    let setup = format!("add_filter( 'http_allowed_safe_ports', function ( $p ) {{ $p[] = {port}; return $p; }} );");
    let php = f.php("/", 0, &setup, &markup);
    common::assert_same("rss errors", &rust, &php);
}

#[test]
fn term_template_inherit() {
    let f = need!();
    let tq = |q: &str| {
        format!(
            r###"<!-- wp:terms-query {{"termQuery":{q}}} -->
<div class="wp-block-terms-query"><!-- wp:term-template {{"style":{{"elements":{{"link":{{"color":{{"text":"#00ff00"}}}}}}}}}} -->
<!-- wp:term-name {{"isLink":true,"level":3}} /-->
<!-- wp:term-count {{"bracketType":"round"}} /-->
<!-- /wp:term-template --></div>
<!-- /wp:terms-query -->"###
        )
    };
    let nested = tq(r###"{"perPage":10,"taxonomy":"category","order":"asc","orderBy":"name","include":[],"hideEmpty":false,"showNested":true,"inherit":true}"###);
    let flat = tq(r###"{"perPage":10,"taxonomy":"category","order":"desc","orderBy":"count","include":[],"hideEmpty":true,"showNested":false,"inherit":true}"###);
    for (what, path) in [("tag archive", "/tag/red/"), ("category archive", "/category/news/"), ("home", "/")] {
        f.check(&format!("nested {what}"), path, &nested);
        f.check(&format!("flat {what}"), path, &flat);
    }
}
