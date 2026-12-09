//! Byte-for-byte parity of the query / post / term / listing blocks with the reference PHP
//! WordPress 7.1.5 on the same database copy (rich fixture content, see `common::FIXTURE`).
//! Nothing is normalized unless a test says so.

mod common;

use common::Fixture;
use std::sync::OnceLock;

fn fx() -> Option<&'static Fixture> {
    static FX: OnceLock<Option<Fixture>> = OnceLock::new();
    FX.get_or_init(|| Fixture::new("rf_test_blocklib_query")).as_ref()
}

macro_rules! need {
    () => {
        match fx() {
            Some(f) => f,
            None => return,
        }
    };
}

const POST_ITEM: &str = r###"<!-- wp:post-title {"isLink":true,"level":3} /-->
<!-- wp:post-date /-->
<!-- wp:post-date {"format":"Y-m-d H:i","isLink":true,"displayType":"modified"} /-->
<!-- wp:post-excerpt {"moreText":"Read on","excerptLength":5} /-->
<!-- wp:post-featured-image {"isLink":true,"sizeSlug":"medium","dimRatio":50,"overlayColor":"contrast","style":{"border":{"radius":"4px","width":"2px"}}} /-->
<!-- wp:post-terms {"term":"category","separator":" | ","prefix":"In: "} /-->
<!-- wp:post-terms {"term":"post_tag","suffix":"."} /-->
<!-- wp:post-author-name {"isLink":true} /-->
<!-- wp:read-more {"content":"More about it"} /-->"###;

fn query_markup(attrs: &str, item: &str) -> String {
    format!(
        r###"<!-- wp:query {attrs} -->
<div class="wp-block-query"><!-- wp:post-template -->
{item}
<!-- /wp:post-template -->

<!-- wp:query-pagination {{"paginationArrow":"arrow"}} -->
<!-- wp:query-pagination-previous /-->
<!-- wp:query-pagination-numbers /-->
<!-- wp:query-pagination-next {{"label":"Older"}} /-->
<!-- /wp:query-pagination -->

<!-- wp:query-no-results -->
<!-- wp:paragraph -->
<p>Nothing found.</p>
<!-- /wp:paragraph -->
<!-- /wp:query-no-results -->

<!-- wp:query-total /-->
<!-- wp:query-total {{"displayType":"range-display"}} /--></div>
<!-- /wp:query -->"###
    )
}

#[test]
fn custom_query_loop_pages() {
    let f = need!();
    let m = query_markup(r###"{"queryId":1,"query":{"perPage":3,"pages":0,"offset":0,"postType":"post","order":"desc","orderBy":"date","author":"","search":"","exclude":[],"sticky":"","inherit":false}}"###, POST_ITEM);
    f.check("custom query page 1", "/", &m);
    f.check("custom query page 2", "/?query-1-page=2", &m);
    f.check("custom query last page", "/?query-1-page=3", &m);
    f.check("custom query past end", "/?query-1-page=9", &m);
    f.check_as("custom query as admin (private)", "/", 1, &m);
}

#[test]
fn custom_query_variants() {
    let f = need!();
    let item = r###"<!-- wp:post-title /-->"###;
    for (what, q) in [
        ("sticky only", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","sticky":"only","inherit":false}}"###),
        ("sticky exclude", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","sticky":"exclude","inherit":false}}"###),
        ("sticky ignore", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","sticky":"ignore","inherit":false}}"###),
        ("offset + title asc", r###"{"queryId":2,"query":{"perPage":4,"offset":2,"postType":"post","order":"asc","orderBy":"title","inherit":false}}"###),
        ("author", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","author":"{alice}","inherit":false}}"###),
        ("search", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","search":"Third","inherit":false}}"###),
        ("tax old format", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","taxQuery":{"category":[{news}],"post_tag":[{blue}]},"inherit":false}}"###),
        ("tax new format", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","taxQuery":{"include":{"post_tag":[{red}]},"exclude":{"category":[{news}]}},"inherit":false}}"###),
        ("exclude", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","exclude":[{p8},{p3}],"inherit":false}}"###),
        ("pages limit", r###"{"queryId":2,"query":{"perPage":2,"pages":2,"postType":"post","inherit":false}}"###),
        ("pages", r###"{"queryId":2,"query":{"perPage":5,"postType":"page","orderBy":"title","order":"asc","inherit":false}}"###),
        ("no results", r###"{"queryId":2,"query":{"perPage":5,"postType":"post","search":"zzzz-none","inherit":false}}"###),
    ] {
        let m = query_markup(q, item);
        f.check(what, "/", &m);
    }
    let m = query_markup(r###"{"queryId":2,"query":{"perPage":2,"pages":2,"postType":"post","inherit":false}}"###, item);
    f.check("pages limit page 2", "/?query-2-page=2", &m);
}

#[test]
fn inherited_query_loop() {
    let f = need!();
    let m = query_markup(r###"{"queryId":3,"query":{"inherit":true}}"###, POST_ITEM);
    f.check("home", "/", &m);
    f.check("home paged", "/?paged=2", &m);
    f.check("category archive", "/?cat={news}", &m);
    f.check("tag archive", "/?tag=red", &m);
    f.check("author archive", "/?author={bob}", &m);
    f.check("search", "/?s=post", &m);
    f.check("empty search", "/?s=zzzz-none", &m);
    f.check("date archive", "/?m=202402", &m);
}

#[test]
fn query_title_blocks() {
    let f = need!();
    let m = r###"<!-- wp:query-title {"type":"archive"} /-->
<!-- wp:query-title {"type":"archive","showPrefix":false,"level":2,"textAlign":"center"} /-->
<!-- wp:query-title {"type":"search"} /-->
<!-- wp:query-title {"type":"search","showSearchTerm":false} /-->
<!-- wp:query-title {"type":"post-type"} /-->
<!-- wp:query-title {"type":"post-type","showPrefix":false} /-->
<!-- wp:term-name /-->
<!-- wp:term-description /-->
<!-- wp:term-count {"bracketType":"square"} /-->"###;
    for (what, path) in [
        ("home", "/"),
        ("category", "/?cat={news}"),
        ("child category", "/?cat={local}"),
        ("tag", "/?tag=blue"),
        ("author", "/?author={alice}"),
        ("search", "/?s=post"),
        ("month", "/?m=202401"),
        ("year", "/?year=2024"),
        ("single", "/?p={p1}"),
        ("page", "/?page_id={page}"),
    ] {
        f.check(what, &f.fill(path), m);
    }
}

const SINGLE: &str = r###"<!-- wp:post-title {"level":1,"textAlign":"center"} /-->
<!-- wp:post-title {"isLink":true,"linkTarget":"_blank","rel":"nofollow"} /-->
<!-- wp:post-date {"isLink":true} /-->
<!-- wp:post-author {"showAvatar":true,"showBio":true,"byline":"By","isLink":true} /-->
<!-- wp:post-author {"showAvatar":false,"avatarSize":24} /-->
<!-- wp:post-author-name /-->
<!-- wp:post-author-biography /-->
<!-- wp:avatar {"size":48,"isLink":true,"linkTarget":"_blank","style":{"border":{"radius":"50%","width":"1px","color":"#cccccc"}}} /-->
<!-- wp:avatar {"userId":{bob}} /-->
<!-- wp:post-time-to-read /-->
<!-- wp:post-time-to-read {"displayAsRange":false,"displayMode":"words"} /-->
<!-- wp:post-excerpt {"showMoreOnNewLine":false,"moreText":"More"} /-->
<!-- wp:post-featured-image {"aspectRatio":"16/9","width":"300px","scale":"contain","style":{"shadow":"var:preset|shadow|natural"}} /-->
<!-- wp:post-featured-image {"useFirstImageFromPost":true,"height":"100px"} /-->
<!-- wp:post-terms {"term":"category"} /-->
<!-- wp:post-navigation-link {"type":"previous","showTitle":true,"linkLabel":true,"arrow":"arrow"} /-->
<!-- wp:post-navigation-link {"label":"Next one","arrow":"chevron"} /-->
<!-- wp:post-navigation-link {"type":"previous","taxonomy":"category"} /-->
<!-- wp:post-content /-->"###;

#[test]
fn single_post_blocks() {
    let f = need!();
    for (what, path) in [
        ("first post", "/?p={p1}"),
        ("long post", "/?p={p2}"),
        ("sticky post", "/?p={p3}"),
        ("protected post", "/?p={p4}"),
        ("image post", "/?p={p6}"),
        ("third", "/?p={p8}"),
        ("untitled", "/?p={p9}"),
        ("page", "/?page_id={page}"),
    ] {
        f.check(what, &f.fill(path), SINGLE);
    }
    f.check_as("private post as admin", &f.fill("/?p={p5}"), 1, SINGLE);
}

#[test]
fn term_template_blocks() {
    let f = need!();
    let tq = |q: &str| {
        format!(
            r###"<!-- wp:terms-query {{"termQuery":{q}}} -->
<div class="wp-block-terms-query"><!-- wp:term-template -->
<!-- wp:term-name {{"isLink":true}} /-->
<!-- wp:term-count /-->
<!-- wp:term-description /-->
<!-- /wp:term-template --></div>
<!-- /wp:terms-query -->"###
        )
    };
    for (what, q) in [
        ("categories default", r###"{"perPage":10,"taxonomy":"category","order":"asc","orderBy":"name","include":[],"hideEmpty":true,"showNested":false,"inherit":false}"###),
        ("categories with empty", r###"{"perPage":10,"taxonomy":"category","order":"desc","orderBy":"name","include":[],"hideEmpty":false,"showNested":true,"inherit":false}"###),
        ("tags by count", r###"{"perPage":1,"taxonomy":"post_tag","order":"desc","orderBy":"count","include":[],"hideEmpty":true,"showNested":false,"inherit":false}"###),
        ("include", r###"{"perPage":10,"taxonomy":"category","order":"asc","orderBy":"name","include":[{local},{empty}],"hideEmpty":false,"showNested":false,"inherit":false}"###),
    ] {
        f.check(what, "/", &tq(q));
    }
    let inherit = tq(r###"{"perPage":10,"taxonomy":"category","order":"asc","orderBy":"name","include":[],"hideEmpty":false,"showNested":false,"inherit":true}"###);
    f.check("inherit on category archive", &f.fill("/?cat={news}"), &inherit);
}

#[test]
fn latest_posts_block() {
    let f = need!();
    let m = r###"<!-- wp:latest-posts /-->
<!-- wp:latest-posts {"postsToShow":3,"displayPostContent":true,"excerptLength":4,"displayAuthor":true,"displayPostDate":true,"displayFeaturedImage":true,"addLinkToFeaturedImage":true,"featuredImageAlign":"left","featuredImageSizeWidth":100,"postLayout":"grid","columns":2} /-->
<!-- wp:latest-posts {"categories":[{"id":{news}}],"displayPostContent":true,"displayPostContentRadio":"full_post","order":"asc","orderBy":"title"} /-->
<!-- wp:latest-posts {"categories":"{local}","selectedAuthor":{bob}} /-->"###;
    f.check("latest posts", "/", m);
    f.check("latest posts on single", &f.fill("/?p={p8}"), m);
}

#[test]
fn archives_calendar_categories_tag_cloud() {
    let f = need!();
    let m = r###"<!-- wp:archives /-->
<!-- wp:archives {"showPostCounts":true,"type":"yearly"} /-->
<!-- wp:archives {"displayAsDropdown":true,"showPostCounts":true} /-->
<!-- wp:archives {"displayAsDropdown":true,"showLabel":false,"type":"daily"} /-->
<!-- wp:calendar {"month":2,"year":2024} /-->
<!-- wp:calendar {"month":3,"year":2024,"style":{"color":{"background":"#eeeeee","text":"#111111"}}} /-->
<!-- wp:categories /-->
<!-- wp:categories {"showHierarchy":true,"showPostCounts":true,"showEmpty":true} /-->
<!-- wp:categories {"showOnlyTopLevel":true} /-->
<!-- wp:categories {"displayAsDropdown":true,"showPostCounts":true} /-->
<!-- wp:categories {"displayAsDropdown":true,"showLabel":false,"label":"Pick"} /-->
<!-- wp:categories {"taxonomy":"post_tag"} /-->
<!-- wp:tag-cloud /-->
<!-- wp:tag-cloud {"showTagCounts":true,"smallestFontSize":"10px","largestFontSize":"2em","numberOfTags":1} /-->
<!-- wp:tag-cloud {"taxonomy":"category"} /-->"###;
    f.check("widgets on home", "/", m);
    f.check("widgets on category", &f.fill("/?cat={local}"), m);
}

#[test]
fn enhanced_pagination_query() {
    let f = need!();
    let m = query_markup(
        r###"{"queryId":7,"query":{"perPage":2,"postType":"post","inherit":false},"enhancedPagination":true}"###,
        r###"<!-- wp:post-title {"isLink":true} /-->
<!-- wp:categories {"displayAsDropdown":false} /-->"###,
    );
    f.check("enhanced pagination", "/", &m);
    f.check("enhanced pagination page 2", "/?query-7-page=2", &m);
    // A non-supported block inside disables client-side navigation.
    let m2 = query_markup(
        r###"{"queryId":8,"query":{"perPage":2,"postType":"post","inherit":false},"enhancedPagination":true}"###,
        r###"<!-- wp:post-title /-->
<!-- wp:html -->
<b>custom</b>
<!-- /wp:html -->"###,
    );
    f.check("enhanced pagination disabled", "/", &m2);
}

#[test]
fn nested_query_and_post_content() {
    let f = need!();
    let m = query_markup(
        r###"{"queryId":9,"query":{"perPage":2,"postType":"post","inherit":false,"exclude":[{p3}]}}"###,
        r###"<!-- wp:post-title /-->
<!-- wp:post-content /-->"###,
    );
    f.check("post content in loop", "/", &m);
}

/// `core/avatar` with a `commentId` context (rendered as a `WP_Block` with that context on
/// both sides; the comment-template block belongs to another crate).
#[test]
fn comment_avatar() {
    let f = need!();
    for (what, attrs, cid) in [
        ("guest commenter with url", r#"{"isLink":true,"linkTarget":"_blank","size":40}"#, "{c1}"),
        ("guest commenter", r#"{"isLink":true}"#, "{c1}"),
        ("registered commenter without url", r#"{"isLink":true,"style":{"border":{"width":"3px","style":"dashed"}}}"#, "{c2}"),
        ("missing comment", "{}", "999999"),
    ] {
        let markup = f.fill(&format!("<!-- wp:avatar {attrs} /-->"));
        let cid: u64 = f.fill(cid).parse().unwrap();
        let ctx = f.ctx("/", 0);
        let parsed = rf_blocks::parser::parse_blocks(&markup).remove(0);
        let mut avail = rf_core::Map::new();
        avail.insert("commentId".into(), serde_json::json!(cid));
        let rust = rf_blocks::Block::new(&ctx, parsed, avail).render(&ctx);
        let php = common::php(
            &f.db,
            0,
            &format!(
                "wp(); $b = new WP_Block( parse_blocks( {} )[0], array( 'commentId' => {cid} ) ); echo $b->render();",
                common::php_str(&markup)
            ),
        );
        if std::env::var("RF_BQ_DUMP").is_ok() {
            eprintln!("===== {what}\n{rust}");
        }
        common::assert_same(what, &rust, &php);
    }
}

#[test]
fn rss_block_with_local_feed_server() {
    let f = need!();
    let port = common::feed_server();
    let base = format!("http://127.0.0.1:{port}");
    let markup = format!(
        r#"<!-- wp:rss {{"feedURL":"{base}/feed.xml"}} /-->
<!-- wp:rss {{"feedURL":"{base}/feed.xml","itemsToShow":2,"displayExcerpt":true,"excerptLength":5,"displayAuthor":true,"displayDate":true,"blockLayout":"grid","columns":3,"openInNewTab":true,"rel":"nofollow noopener"}} /-->
<!-- wp:rss {{"feedURL":"{base}/atom.xml","displayAuthor":true,"displayExcerpt":true}} /-->
<!-- wp:rss {{"feedURL":"{base}/empty.xml"}} /-->
<!-- wp:rss {{"feedURL":"http://127.0.0.1:8081/"}} /-->"#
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
    if std::env::var("RF_BQ_DUMP").is_ok() {
        eprintln!("===== rss\n{rust}");
    }
    assert!(rust.contains("Newest item"), "{rust}");
    common::assert_same("rss", &rust, &php);
}

/// `block_core_post_time_to_read_word_count()` against PHP for every count type.
#[test]
fn word_count_oracle() {
    let f = need!();
    let texts = [
        "Hello world",
        "<p>Some <b>bold</b> text</p><!-- a comment --> and more&nbsp;words",
        "Tabs\tand\nnew lines   and   spaces",
        "Ünïcödé wörds — dashes – and … ellipses",
        "Numbers 1,000 and 3.14 and 2024-01-01",
        "  ",
        "日本語のテキスト と English",
        "It's \"quoted\" (paren) [bracket] {brace}",
        "a&amp;b &lt;tag&gt; &#8220;x&#8221;",
    ];
    let types = ["words", "characters_excluding_spaces", "characters_including_spaces", "bogus"];
    let mut php_code = String::from("$out = array();");
    for t in &texts {
        for ty in &types {
            php_code.push_str(&format!(
                "$out[] = block_core_post_time_to_read_word_count( {}, {} );",
                common::php_str(t),
                common::php_str(ty)
            ));
        }
    }
    php_code.push_str("echo json_encode( $out );");
    let php: Vec<i64> = serde_json::from_str(common::php(&f.db, 0, &php_code).trim()).unwrap();
    let mut rust = Vec::new();
    for t in &texts {
        for ty in &types {
            rust.push(rf_blocklib_query::post_blocks::block_core_post_time_to_read_word_count(t, ty));
        }
    }
    assert_eq!(rust, php);
}

/// `build_query_vars_from_query_block()` and `get_query_pagination_arrow()` for a set of
/// block contexts, compared with PHP as JSON.
#[test]
fn query_vars_oracle() {
    let f = need!();
    let contexts = [
        r#"{"query":{"perPage":3,"pages":0,"offset":0,"postType":"post","order":"desc","orderBy":"date","author":"","search":"","exclude":[],"sticky":"","inherit":false}}"#,
        r#"{"query":{"perPage":"4","offset":"2","postType":"page","order":"ASC","orderBy":"title","author":"{alice},{bob}","search":"x","exclude":[{p1}],"sticky":"only","parents":[{page}],"inherit":false}}"#,
        r#"{"query":{"perPage":2,"postType":"post","sticky":"exclude","taxQuery":{"category":[{news},"{local}"],"post_tag":[]},"format":["aside","gallery"],"inherit":false}}"#,
        r#"{"query":{"postType":"post","sticky":"ignore","taxQuery":{"include":{"post_tag":[{red}]},"exclude":{"category":[{news}],"bogus_tax":[1]}},"format":["video"],"inherit":false}}"#,
        r#"{"query":{"postType":"post","orderBy":"rand","order":"bogus","excludeCurrent":true,"author":"0","inherit":false}}"#,
        r#"{"query":{"perPage":50,"offset":3,"postType":"post"},"paginationArrow":"chevron"}"#,
        r#"{"queryId":4,"paginationArrow":"arrow"}"#,
        r#"{"paginationArrow":"none"}"#,
    ];
    for (i, c) in contexts.iter().enumerate() {
        let c = f.fill(c);
        for page in [1i64, 3] {
            let ctx = f.ctx(&f.fill("/?p={p8}"), 0);
            let context: serde_json::Value = serde_json::from_str(&c).unwrap();
            let parsed = rf_blocks::parser::parse_blocks("<!-- wp:post-template /-->").remove(0);
            let block = rf_blocks::Block::new(&ctx, parsed, context.as_object().unwrap().clone());
            let rust = serde_json::json!({
                "vars": rf_blocklib_query::build_query_vars_from_query_block(&ctx, &block, page),
                "next": rf_blocklib_query::get_query_pagination_arrow(&block, true),
                "prev": rf_blocklib_query::get_query_pagination_arrow(&block, false),
            });
            let php = common::php(
                &f.db,
                0,
                &format!(
                    "$_SERVER['REQUEST_URI'] = '/?p={p8}'; $_GET = array( 'p' => '{p8}' ); wp(); the_post();
                    $b = new WP_Block( parse_blocks( '<!-- wp:post-template /-->' )[0], json_decode( {c}, true ) );
                    echo json_encode( array( 'vars' => build_query_vars_from_query_block( $b, {page} ), 'next' => get_query_pagination_arrow( $b, true ), 'prev' => get_query_pagination_arrow( $b, false ) ) );",
                    p8 = f.ids["p8"],
                    c = common::php_str(&c),
                ),
            );
            let php: serde_json::Value = serde_json::from_str(php.trim()).unwrap();
            assert_eq!(rust, php, "context #{i} page {page}");
        }
    }
}

/// `block_core_latest_posts_migrate_categories()` (pure).
#[test]
fn latest_posts_migrate_categories() {
    use rf_blocklib_query::lists::block_core_latest_posts_migrate_categories as migrate;
    use serde_json::json;
    assert_eq!(
        migrate(json!({"blockName":"core/latest-posts","attrs":{"categories":"7"}})),
        json!({"blockName":"core/latest-posts","attrs":{"categories":[{"id":7}]}})
    );
    let untouched = json!({"blockName":"core/latest-posts","attrs":{"categories":[{"id":3}]}});
    assert_eq!(migrate(untouched.clone()), untouched);
    let other = json!({"blockName":"core/paragraph","attrs":{"categories":"7"}});
    assert_eq!(migrate(other.clone()), other);
}
