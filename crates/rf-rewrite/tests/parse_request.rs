//! `WP::parse_request()` compared with real WordPress for hundreds of URLs under several
//! permalink structures (query vars with their order, matched rule / query, request).

mod common;

use common::*;
use rf_core::{Value, json};

fn urls() -> Vec<String> {
    let mut v: Vec<&str> = vec![
        "/", "/hello-world/", "/hello-world", "/hello-world/2/", "/hello-world/feed/", "/hello-world/feed/atom/",
        "/hello-world/trackback/", "/hello-world/embed/", "/hello-world/comment-page-2/", "/hello-world/page/2/",
        "/sample-page/", "/sample-page/comment-page-1/", "/sample-page/feed/", "/parent/", "/parent/child/",
        "/parent/child/feed/", "/parent/child/2/", "/parent/child/embed/", "/parent/nope/", "/second-post/photo/",
        "/second-post/attachment/photo/", "/second-post/photo/feed/", "/second-post/photo/embed/", "/category/news/",
        "/category/news/local/", "/category/news/page/2/", "/category/news/feed/", "/category/news/local/feed/atom/",
        "/category/news/embed/", "/category/uncategorized/", "/tag/featured/", "/tag/featured/feed/rss2/",
        "/tag/featured/page/3/", "/type/aside/", "/type/aside/feed/", "/author/admin/", "/author/admin/page/3/",
        "/author/admin/feed/", "/author/editor-jane/", "/2024/", "/2024/03/", "/2024/03/05/", "/2024/03/05/page/2/",
        "/2024/03/feed/", "/2024/13/", "/2024/03/32/", "/2024/03/05/second-post/", "/2024/03/05/second-post/2/",
        "/2024/03/05/second-post/photo/", "/2024/03/05/second-post/feed/", "/search/foo/", "/search/foo+bar/page/2/",
        "/search/a%20b/", "/search/foo/feed/rss2/", "/feed/", "/feed/atom/", "/feed/rdf/", "/rss/", "/comments/feed/",
        "/comments/feed/atom/", "/page/2/", "/page/2", "/embed/", "/trackback/", "/wp-sitemap.xml",
        "/wp-sitemap-posts-post-1.xml", "/wp-sitemap-taxonomies-category-1.xml", "/wp-sitemap-users-1.xml",
        "/wp-sitemap.xsl", "/wp-sitemap-index.xsl", "/robots.txt", "/favicon.ico", "/wp-json/", "/wp-json",
        "/wp-json/wp/v2/posts", "/wp-json/wp/v2/posts/1?context=edit", "/index.php/wp-json/wp/v2", "/nonexistent/",
        "/123/", "/123/2/", "/blog/", "/blog/page/2/", "/multi-page/", "/multi-page/3/", "/multi-page/9/",
        "/archives/10", "/archives/10/2", "/archives/10/feed", "/secret/", "/drafty/", "/loose/", "/photo/",
        "/%E2%82%AC/", "/hello%20world/", "/hello-world/%20/", "/HELLO-WORLD/", "/hello-world//", "//hello-world/",
        "/index.php", "/index.php/", "/index.php/hello-world/", "/index.php/category/news/", "/index.php/2024/03/",
        "/index.php?p=1", "/wp-admin/", "/wp-admin/edit.php", "/wp-login.php", "/register/", "/wp-register.php",
        "/xmlrpc.php", "/wp-app.php", "/wp-commentsrss2.php", "/wp-feed.php", "/wp-atom.php", "/wp-rss2.php",
        "/attachment/photo/", "/news/second-post/", "/news/local/second-post/", "/topics/news/", "/labels/featured/",
        "/admin/hello-world/", "/admin/10/20/30/second-post.html",
        "/?p=1", "/?p=10", "/?p=abc", "/?p=-1", "/?page_id=2", "/?page_id=12&page=2", "/?s=hello", "/?s=hello+world&paged=2",
        "/?cat=2", "/?cat=-2", "/?author=1", "/?author_name=admin", "/?m=202403", "/?m=2024030510", "/?post_type=page",
        "/?post_type=nope", "/?post_type[]=post&post_type[]=nope", "/?post_type=wp_block", "/?post_type=attachment",
        "/?taxonomy=post_format&term=aside", "/?taxonomy=wp_theme&term=x", "/?taxonomy=category&term=news",
        "/?name=hello-world", "/?pagename=parent/child", "/?pagename=parent%2Fchild", "/?attachment_id=14",
        "/?attachment=photo", "/?subpost=photo", "/?subpost_id=14", "/?feed=rss2", "/?feed=comments-rss2", "/?error=404",
        "/?year=2024&monthnum=3", "/?year=2024&monthnum=3&day=5", "/?w=10&year=2024", "/?pb=1", "/?withcomments=1",
        "/?withoutcomments=1", "/?preview=true&p=16", "/?cpage=2&p=1", "/?paged=2", "/?tag=featured",
        "/?tag=featured+other", "/?category_name=news/local", "/?sitemap=posts&sitemap-subtype=post&paged=1",
        "/?sitemap-stylesheet=index", "/?robots=1", "/?favicon=1", "/?rest_route=/wp/v2", "/?page=2&p=18",
        "/?embed=true&p=1", "/?order=ASC&orderby=title", "/?posts=5", "/?offset=5", "/?posts_per_page=1",
        "/?post_format=aside", "/?post_format=post-format-aside", "/?exact=1&sentence=1&s=x", "/?calendar=1",
        "/?more=1", "/?tb=1&p=1", "/?hour=10&minute=20&second=30", "/?search=x", "/?static=1", "/?term=news",
        "/?p[]=1", "/?s[]=a&s[]=b", "/?name[]=a", "/?category_name=news%20local", "/?tag=a%20b",
        "/sample-page%0A", "/hello-world/%0A", "/2024/%0A", "/parent/child%0A", "/category/news%0A/",
        "/?unknown=1&p=1", "/?page_id=19", "/?attachment_id=17", "/?p=15", "/?p=16", "/?p=14", "/?page_id=999",
        "/hello-world/?replytocom=1", "/hello-world/?p=10", "/category/news/?paged=3", "/2024/?monthnum=3",
        "/sample-page/?page_id=12", "/hello-world/?unapproved=1&moderation-hash=x", "/?=", "/?&&", "/?p",
    ];
    v.dedup();
    v.into_iter().map(String::from).collect()
}

const PHP_PARSE: &str = r#"
remove_action( 'parse_request', 'rest_api_loaded' );
$urls = json_decode( $URLS, true );
$out = array();
foreach ( $urls as $u ) {
    $parts = parse_url( $u );
    $path = isset( $parts['path'] ) ? $parts['path'] : '/';
    $qs = isset( $parts['query'] ) ? $parts['query'] : '';
    $_GET = array(); parse_str( $qs, $_GET ); $_POST = array();
    $_SERVER['REQUEST_URI'] = $u;
    $dec = rawurldecode( $path );
    if ( 0 === strpos( $dec, $PREFIX . '/index.php/' ) ) { $_SERVER['PATH_INFO'] = substr( $dec, 10 + strlen( $PREFIX ) ); $_SERVER['PHP_SELF'] = $dec; }
    else { unset( $_SERVER['PATH_INFO'] ); $_SERVER['PHP_SELF'] = $PREFIX . '/index.php'; }
    $w = new WP();
    $w->public_query_vars = $GLOBALS['wp']->public_query_vars;
    $w->parse_request();
    $out[] = array( 'qv' => (object) $w->query_vars, 'rule' => (string) $w->matched_rule, 'query' => (string) $w->matched_query, 'request' => (string) $w->request );
}
echo "\n", json_encode( $out );
"#;

fn run(db: &str, structure: &str, extra: &[String]) {
    run_prefixed(db, structure, extra, "");
}

/// [`run`] with home / siteurl in the subdirectory `prefix` (e.g. `/blog`): every URL is
/// requested below it.
fn run_prefixed(db: &str, structure: &str, extra: &[String], prefix: &str) {
    if !available() {
        return;
    }
    let mut sql = content_sql();
    sql.push(set_option("permalink_structure", structure));
    sql.push(set_option("rewrite_rules", ""));
    sql.extend(extra.iter().cloned());
    let app = app(db, &sql);
    let urls: Vec<String> = urls().into_iter().map(|u| format!("{prefix}{u}")).collect();
    let code = PHP_PARSE.replace("$PREFIX", &format!("'{prefix}'")).replace("$URLS", &format!("'{}'", serde_json::to_string(&urls).unwrap().replace('\'', "\\'")));
    let expected = php_json(db, &code);
    let expected = expected.as_array().expect("array").clone();
    assert_eq!(expected.len(), urls.len());
    let mut failures = Vec::new();
    for (u, exp) in urls.iter().zip(expected.iter()) {
        let ctx = ctx(&app, u);
        rf_rewrite::wp::parse_request(&ctx, &Value::Null).expect("parse_request");
        let w = rf_rewrite::state::wp(&ctx);
        let got = json!({
            "qv": Value::Object(w.query_vars.clone()),
            "rule": w.matched_rule,
            "query": w.matched_query,
            "request": w.request,
        });
        let a = serde_json::to_string(exp).unwrap();
        let b = serde_json::to_string(&got).unwrap();
        if a != b {
            failures.push(format!("{structure} {u}\n  php:  {a}\n  rust: {b}"));
        }
    }
    eprintln!("{structure}: {} URLs, {} mismatches", urls.len(), failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn parse_plain() {
    run("rf_test_rewrite_parse_plain", "", &[]);
}

#[test]
fn parse_postname() {
    run("rf_test_rewrite_parse_postname", "/%postname%/", &[]);
}

#[test]
fn parse_date() {
    run("rf_test_rewrite_parse_date", "/%year%/%monthnum%/%day%/%postname%/", &[]);
}

#[test]
fn parse_index() {
    run("rf_test_rewrite_parse_index", "/index.php/%postname%/", &[]);
}

#[test]
fn parse_category_bases() {
    run(
        "rf_test_rewrite_parse_catbase",
        "/%category%/%postname%/",
        &[set_option("category_base", "topics"), set_option("tag_base", "labels")],
    );
}

#[test]
fn parse_archives_static_front() {
    run(
        "rf_test_rewrite_parse_archives",
        "/archives/%post_id%",
        &[set_option("show_on_front", "page"), set_option("page_on_front", "12"), set_option("page_for_posts", "19")],
    );
}

#[test]
fn parse_author_time() {
    run("rf_test_rewrite_parse_author", "/%author%/%hour%/%minute%/%second%/%postname%.html", &[]);
}

#[test]
fn parse_subdirectory_install() {
    let home = "http://127.0.0.1:8081/blog";
    run_prefixed(
        "rf_test_rewrite_parse_subdir",
        "/%postname%/",
        &[set_option("home", home), set_option("siteurl", home)],
        "/blog",
    );
}

#[test]
fn parse_subdirectory_index() {
    let home = "http://127.0.0.1:8081/blog";
    run_prefixed(
        "rf_test_rewrite_parse_subdir_index",
        "/index.php/%year%/%postname%/",
        &[set_option("home", home), set_option("siteurl", home)],
        "/blog",
    );
}
