//! Request-level differential tests. For every URL, real WordPress parses the request and
//! runs the main query; its query state (flags, query vars, queried object, counts) is
//! exported and replayed into a `SimpleQuery` on the Rust side. Then
//! `redirect_canonical()`, pagination / navigation links, `rel_canonical()`, shortlinks,
//! adjacent post links and comment page links are compared byte for byte.

mod common;

use common::*;
use rf_core::{Ctx, Map, Value, json};
use rf_rewrite::query::{QueriedObject, SimpleQuery};
use std::cell::Cell;
use std::rc::Rc;

const PHP_REQUESTS: &str = r#"
remove_action( 'parse_request', 'rest_api_loaded' );
remove_action( 'template_redirect', 'redirect_canonical' );
add_filter( 'wp_headers', function ( $h ) { $GLOBALS['rf_captured_headers'] = $h; return $h; }, PHP_INT_MAX );
$_SERVER['HTTP_HOST'] = '127.0.0.1:8081';
$urls = json_decode( $URLS, true );
$base_qv = $GLOBALS['wp']->public_query_vars;
$out = array();
foreach ( $urls as $u ) {
    $parts = parse_url( $u );
    $path = isset( $parts['path'] ) ? $parts['path'] : '/';
    $qs = isset( $parts['query'] ) ? $parts['query'] : '';
    $_GET = array(); parse_str( $qs, $_GET ); $_POST = array(); $_REQUEST = $_GET;
    $_SERVER['REQUEST_URI'] = $u;
    $dec = rawurldecode( $path );
    if ( 0 === strpos( $dec, $PREFIX . '/index.php/' ) ) { $_SERVER['PATH_INFO'] = substr( $dec, 10 + strlen( $PREFIX ) ); $_SERVER['PHP_SELF'] = $dec; }
    else { unset( $_SERVER['PATH_INFO'] ); $_SERVER['PHP_SELF'] = $PREFIX . '/index.php'; }
    $rf_wpobj = new WP(); $rf_wpobj->public_query_vars = $base_qv; $GLOBALS['wp'] = $rf_wpobj;
    $rf_wpobj->parse_request(); $rf_wpobj->query_posts();
    $export = function () {
    $q = $GLOBALS['wp_query'];
    $flags = array();
    foreach ( array( 'is_404', 'is_singular', 'is_single', 'is_page', 'is_attachment', 'is_home', 'is_front_page', 'is_posts_page', 'is_archive', 'is_category', 'is_tag', 'is_tax', 'is_author', 'is_date', 'is_year', 'is_month', 'is_day', 'is_search', 'is_feed', 'is_comment_feed', 'is_paged', 'is_trackback', 'is_preview', 'is_robots', 'is_favicon', 'is_embed', 'is_post_type_archive' ) as $f ) {
        $flags[ $f ] = 'is_posts_page' === $f ? (bool) $q->is_posts_page : (bool) $q->$f();
    }
    $flags['is_sitemap'] = (bool) $q->is_sitemap;
    $o = $q->get_queried_object();
    $qo = null;
    if ( $o instanceof WP_Post ) { $qo = array( 'post', $o->ID ); }
    elseif ( $o instanceof WP_Term ) { $qo = array( 'term', $o->term_id, $o->taxonomy ); }
    elseif ( $o instanceof WP_User ) { $qo = array( 'user', $o->ID ); }
    elseif ( $o instanceof WP_Post_Type ) { $qo = array( 'post_type', $o->name ); }
    $tc = 0;
    if ( $q->tax_query ) { foreach ( $q->tax_query->queried_terms as $t ) { if ( isset( $t['terms'] ) && is_countable( $t['terms'] ) ) { $tc += count( $t['terms'] ); } } }
    return array(
        'flags' => $flags, 'qv' => (object) $q->query_vars, 'query' => (object) $q->query, 'qo' => $qo,
        'qoid' => (int) $q->get_queried_object_id(), 'post' => $q->post ? $q->post->ID : 0, 'post_count' => (int) $q->post_count,
        'max_num_pages' => (int) $q->max_num_pages, 'max_num_comment_pages' => (int) $q->max_num_comment_pages, 'terms_count' => $tc,
    );
    };
    $pre = $export();
    $rf_wpobj->handle_404(); $rf_wpobj->register_globals();
    $state = $export();
    $q = $GLOBALS['wp_query'];
    $GLOBALS['rf_captured_headers'] = null;
    $rf_wpobj->send_headers();
    $headers = $GLOBALS['rf_captured_headers'];
    ob_start(); rel_canonical(); $rel = ob_get_clean();
    $res = array(
        'pagenum2' => get_pagenum_link( 2 ),
        'pagenum1' => get_pagenum_link( 1, false ),
        'next_posts' => get_next_posts_link(),
        'prev_posts' => get_previous_posts_link(),
        'paginate' => paginate_links(),
        'paginate_list' => paginate_links( array( 'type' => 'list', 'show_all' => true, 'add_fragment' => '#x' ) ),
        'posts_nav' => get_the_posts_navigation(),
        'posts_pag' => get_the_posts_pagination(),
        'posts_nav_link' => get_posts_nav_link(),
        'post_nav' => get_the_post_navigation(),
        'rel' => $rel,
        'shortlink' => wp_get_shortlink( 0, 'query' ),
        'canonical_url' => wp_get_canonical_url(),
        'prev_rel' => get_adjacent_post_rel_link( '%title', false, '', true ),
        'next_rel' => get_adjacent_post_rel_link( '%title', false, '', false ),
        'prev_link_cat' => get_previous_post_link( '&laquo; %link', '%title', true ),
        'next_link_ex' => get_next_post_link( '%link &raquo;', '%title (%date)', false, '2' ),
        'boundary' => ( $b = get_boundary_post() ) ? wp_list_pluck( $b, 'ID' ) : $b,
        'cpage_link' => get_post() ? get_comments_pagenum_link( 2 ) : null,
        'next_comments' => get_next_comments_link( '', 3 ),
        'prev_comments' => get_previous_comments_link( '', 2 ),
        'comments_pag' => get_post() ? paginate_comments_links( array( 'echo' => false, 'total' => 3, 'current' => 2 ) ) : null,
        'comments_nav' => get_the_comments_navigation(),
        'comments_pagination' => get_the_comments_pagination( array( 'mid_size' => 1, 'type' => 'array' ) ),
        'boundary_same' => ( $b = get_boundary_post( true, '', false ) ) ? wp_list_pluck( $b, 'ID' ) : $b,
        'boundary_ex' => ( $b = get_boundary_post( false, '3,4', true, 'post_tag' ) ) ? wp_list_pluck( $b, 'ID' ) : $b,
        'prev_ex_arr' => get_previous_post_link( '%link', '%title', true, array( 3 ), 'category' ),
        'next_tag' => get_next_post_link( '%link', '%title', true, '', 'post_tag' ),
        'post_nav_args' => get_the_post_navigation( array( 'prev_text' => 'P: %title', 'next_text' => 'N: %title', 'in_same_term' => true, 'class' => 'x y', 'aria_label' => 'Posts!' ) ),
        'posts_nav_args' => get_the_posts_navigation( array( 'prev_text' => 'Older', 'next_text' => 'Newer', 'screen_reader_text' => 'SR' ) ),
        'guess' => is_404() ? redirect_guess_404_permalink() : null,
        'canonical' => redirect_canonical( 'http://127.0.0.1:8081' . $u, false ),
    );
    $res['is404'] = $q->is_404();
    $res['headers'] = (object) $headers;
    $out[] = array( 'state' => $state, 'pre' => $pre, 'res' => $res );
}
echo "\n", json_encode( $out );
"#;

fn s(v: &Value) -> String {
    rf_core::php::to_php_string(v)
}

fn simple_query(ctx: &Ctx, st: &Value) -> SimpleQuery {
    let f = |k: &str| st["flags"][k].as_bool().unwrap_or(false);
    let qo = match st["qo"].as_array() {
        Some(a) if a[0] == "post" => rf_models::posts::get_post(ctx, a[1].as_u64().unwrap()).unwrap().map(QueriedObject::Post),
        Some(a) if a[0] == "term" => {
            rf_models::terms::get_term(ctx, a[1].as_u64().unwrap(), a[2].as_str().unwrap()).unwrap().map(QueriedObject::Term)
        }
        Some(a) if a[0] == "user" => rf_models::users::get_userdata(ctx, a[1].as_u64().unwrap()).unwrap().map(QueriedObject::User),
        Some(a) if a[0] == "post_type" => Some(QueriedObject::PostType(s(&a[1]))),
        _ => None,
    }
    .unwrap_or(QueriedObject::None);
    let post = match st["post"].as_u64() {
        Some(id) if id > 0 => rf_models::posts::get_post(ctx, id).unwrap(),
        _ => None,
    };
    let obj = |v: &Value| -> Map<String, Value> { v.as_object().cloned().unwrap_or_default() };
    SimpleQuery {
        is_404: Cell::new(f("is_404")),
        is_singular: f("is_singular"),
        is_single: f("is_single"),
        is_page: f("is_page"),
        is_attachment: f("is_attachment"),
        is_home: f("is_home"),
        is_front_page: f("is_front_page"),
        is_posts_page: f("is_posts_page"),
        is_archive: f("is_archive"),
        is_category: f("is_category"),
        is_tag: f("is_tag"),
        is_tax: f("is_tax"),
        is_author: f("is_author"),
        is_date: f("is_date"),
        is_year: f("is_year"),
        is_month: f("is_month"),
        is_day: f("is_day"),
        is_search: f("is_search"),
        is_feed: f("is_feed"),
        is_comment_feed: f("is_comment_feed"),
        is_paged: f("is_paged"),
        is_trackback: f("is_trackback"),
        is_preview: Cell::new(f("is_preview")),
        is_robots: f("is_robots"),
        is_favicon: f("is_favicon"),
        is_sitemap: f("is_sitemap"),
        is_embed: f("is_embed"),
        is_post_type_archive: f("is_post_type_archive"),
        query_vars: obj(&st["qv"]),
        query: obj(&st["query"]),
        queried_object: qo,
        queried_object_id: st["qoid"].as_u64().unwrap_or(0),
        post,
        post_count: st["post_count"].as_u64().unwrap_or(0),
        max_num_pages: st["max_num_pages"].as_u64().unwrap_or(0),
        max_num_comment_pages: st["max_num_comment_pages"].as_u64().unwrap_or(0),
        queried_terms_count: st["terms_count"].as_u64().unwrap_or(0) as usize,
        ..Default::default()
    }
}

fn opt(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

#[derive(Default)]
struct CapturedHeaders(Value);

fn rust_results(ctx: &Ctx, u: &str, st: &Value, pre: &Value) -> Value {
    use rf_rewrite::{canonical, links, nav};
    rf_rewrite::wp::parse_request(ctx, &Value::Null).unwrap();
    // WP::handle_404() on the pre-404 query state.
    let pre_q = simple_query(ctx, pre);
    rf_rewrite::wp::handle_404_with(ctx, &pre_q);
    let is404 = pre_q.is_404.get();
    let q = Rc::new(simple_query(ctx, st));
    rf_rewrite::query::set_main_query(ctx, q.clone());
    rf_rewrite::query::set_current_post(ctx, q.post.clone());
    let has_post = q.post.is_some();
    let get = ctx.req.get.as_object().cloned().unwrap_or_default();
    let mut m = Map::new();
    m.insert("is404".into(), json!(is404));
    rf_core::hooks::add_filter(ctx, "wp_headers", "capture", i32::MAX, |ctx: &Ctx, v: Value, _a: &[Value]| {
        ctx.st::<CapturedHeaders>().borrow_mut().0 = v.clone();
        v
    });
    let _ = rf_rewrite::wp::send_headers(ctx);
    m.insert("headers".into(), ctx.st::<CapturedHeaders>().borrow().0.clone());
    m.insert("pagenum2".into(), json!(nav::get_pagenum_link(ctx, 2, true)));
    m.insert("pagenum1".into(), json!(nav::get_pagenum_link(ctx, 1, false)));
    m.insert("next_posts".into(), opt(nav::get_next_posts_link(ctx, None, 0)));
    m.insert("prev_posts".into(), opt(nav::get_previous_posts_link(ctx, None)));
    m.insert("paginate".into(), nav::paginate_links(ctx, &Value::Null));
    m.insert(
        "paginate_list".into(),
        nav::paginate_links(ctx, &json!({"type": "list", "show_all": true, "add_fragment": "#x"})),
    );
    m.insert("posts_nav".into(), json!(nav::get_the_posts_navigation(ctx, &Value::Null)));
    m.insert("posts_pag".into(), json!(nav::get_the_posts_pagination(ctx, &Value::Null)));
    m.insert("posts_nav_link".into(), json!(nav::get_posts_nav_link(ctx, &Value::Null)));
    m.insert("post_nav".into(), json!(nav::get_the_post_navigation(ctx, &Value::Null)));
    m.insert("rel".into(), json!(links::rel_canonical(ctx)));
    m.insert("shortlink".into(), json!(links::wp_get_shortlink(ctx, 0, "query", true)));
    m.insert(
        "canonical_url".into(),
        links::wp_get_canonical_url(ctx, links::PostArg::Current).map(Value::String).unwrap_or(json!(false)),
    );
    m.insert("prev_rel".into(), opt(nav::get_adjacent_post_rel_link(ctx, "%title", false, &json!(""), true, "category")));
    m.insert("next_rel".into(), opt(nav::get_adjacent_post_rel_link(ctx, "%title", false, &json!(""), false, "category")));
    m.insert("prev_link_cat".into(), json!(nav::get_previous_post_link(ctx, "&laquo; %link", "%title", true, &json!(""), "category")));
    m.insert(
        "next_link_ex".into(),
        json!(nav::get_next_post_link(ctx, "%link &raquo;", "%title (%date)", false, &json!("2"), "category")),
    );
    m.insert(
        "boundary".into(),
        match nav::get_boundary_post(ctx, false, &json!(""), true, "category") {
            None => Value::Null,
            Some(v) => json!(v.iter().map(|p| p.id).collect::<Vec<_>>()),
        },
    );
    m.insert("cpage_link".into(), if has_post { json!(nav::get_comments_pagenum_link(ctx, 2, 0)) } else { Value::Null });
    m.insert("next_comments".into(), opt(nav::get_next_comments_link(ctx, "", 3, None)));
    m.insert("prev_comments".into(), opt(nav::get_previous_comments_link(ctx, "", Some(2))));
    m.insert("comments_nav".into(), json!(nav::get_the_comments_navigation(ctx, &Value::Null)));
    m.insert(
        "comments_pagination".into(),
        json!(nav::get_the_comments_pagination(ctx, &json!({"mid_size": 1, "type": "array"}))),
    );
    let ids = |v: Option<Vec<rf_models::Post>>| match v {
        None => Value::Null,
        Some(v) if v.is_empty() => json!([]),
        Some(v) => json!(v.iter().map(|p| p.id).collect::<Vec<_>>()),
    };
    m.insert("boundary_same".into(), ids(nav::get_boundary_post(ctx, true, &json!(""), false, "category")));
    m.insert("boundary_ex".into(), ids(nav::get_boundary_post(ctx, false, &json!("3,4"), true, "post_tag")));
    m.insert("prev_ex_arr".into(), json!(nav::get_previous_post_link(ctx, "%link", "%title", true, &json!([3]), "category")));
    m.insert("next_tag".into(), json!(nav::get_next_post_link(ctx, "%link", "%title", true, &json!(""), "post_tag")));
    m.insert(
        "post_nav_args".into(),
        json!(nav::get_the_post_navigation(
            ctx,
            &json!({"prev_text": "P: %title", "next_text": "N: %title", "in_same_term": true, "class": "x y", "aria_label": "Posts!"})
        )),
    );
    m.insert(
        "posts_nav_args".into(),
        json!(nav::get_the_posts_navigation(ctx, &json!({"prev_text": "Older", "next_text": "Newer", "screen_reader_text": "SR"}))),
    );
    m.insert(
        "comments_pag".into(),
        if has_post {
            nav::paginate_comments_links(ctx, &json!({"echo": false, "total": 3, "current": 2}))
        } else {
            Value::Null
        },
    );
    m.insert(
        "guess".into(),
        if q.is_404.get() {
            canonical::redirect_guess_404_permalink(ctx).map(Value::String).unwrap_or(json!(false))
        } else {
            Value::Null
        },
    );
    let full = format!("http://127.0.0.1:8081{u}");
    m.insert(
        "canonical".into(),
        opt(canonical::redirect_canonical_with(ctx, q.as_ref(), &get, Some(&full), false).unwrap()),
    );
    Value::Object(m)
}

fn urls() -> Vec<String> {
    [
        "/", "/?paged=2", "/page/2/", "/page/3/", "/page/99/", "/?p=1", "/?p=10", "/?p=1&page=2", "/?p=18&page=2",
        "/?page_id=2", "/?page_id=13", "/?page_id=12&page=2", "/?cat=2", "/?cat=3&paged=2", "/?tag=featured",
        "/?author=1", "/?author=2", "/?m=2024", "/?m=202403", "/?m=20240305", "/?year=2024", "/?year=2024&monthnum=3",
        "/?year=2024&monthnum=3&day=5", "/?year=2024&monthnum=2&day=31", "/?year=2024&monthnum=13", "/?s=hello",
        "/?s=post&paged=2", "/?feed=rss2", "/?feed=rss", "/?feed=atom&p=1", "/?p=1&feed=rss2", "/?attachment_id=14",
        "/?attachment_id=17", "/?name=second-post", "/?pagename=parent/child", "/?category_name=news",
        "/?p=999", "/?page_id=999", "/?p=16", "/?p=15", "/?cpage=2&p=1", "/?post_type=post", "/?post_type=page",
        "/hello-world/", "/hello-world", "/hello-world/2/", "/hello-world/feed/", "/hello-world/feed/rss/",
        "/hello-world/comment-page-2/", "/hello-world/embed/", "/second-post/", "/second-post/photo/",
        "/second-post/attachment/photo/", "/sample-page/", "/parent/child/", "/parent/child/2/", "/multi-page/2/",
        "/multi-page/9/", "/123/", "/category/news/", "/category/news/local/", "/category/news/page/2/",
        "/category/news/feed/", "/category/uncategorized/", "/tag/featured/", "/tag/featured/feed/atom/",
        "/author/admin/", "/author/editor-jane/", "/2024/", "/2024/03/", "/2024/03/05/", "/2024/02/31/", "/2024/13/",
        "/search/hello/", "/search/post/page/2/", "/feed/", "/feed/rss/", "/comments/feed/", "/wp-sitemap.xml",
        "/wp-sitemap-posts-post-1.xml", "/robots.txt", "/hello-wor/", "/second/", "/2024/03/05/second-post/",
        "/2024/03/05/second-post/photo/", "/2024/03/second-post/", "/archives/10", "/archives/10/", "/archives/18/2",
        "/index.php/hello-world/", "/index.php/category/news/", "/index.php", "/index.php?p=1", "/hello-world/?p=10",
        "/hello-world/!", "/hello-world/%20", "/hello-world/.", "/?p=1%20", "/?p=1!", "/?cat=2)", "/?feed=rss&cat=2",
        "/?page_id=2&preview=true", "/hello-world/?replytocom=5", "/hello-world/?utm=1&p=1", "/category/news/?cat=2",
        "/?category_name=news&cat=2", "/news/second-post/", "/news/local/second-post/", "/local/second-post/",
        "/uncategorized/second-post/", "/topics/news/", "/labels/featured/", "/wp-admin",
        "/dashboard", "/login", "/?static=1&p=1", "/?embed=true&p=1", "/?attachment=photo",
        "/?sitemap=taxonomies&sitemap-subtype=post_format", "/?sitemap=users&paged=2",
        "/?sitemap=posts&sitemap-subtype=page&paged=0", "/?sitemap=nope", "/wp-sitemap-taxonomies-category-1.xml/",
        "/?sitemap=posts&sitemap-subtype=attachment", "/?sitemap-stylesheet=sitemap",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn run(db: &str, structure: &str, extra: &[String]) {
    run_prefixed(db, structure, extra, "");
}

/// [`run`] with home / siteurl in the subdirectory `prefix` (every URL is requested below it).
fn run_prefixed(db: &str, structure: &str, extra: &[String], prefix: &str) {
    if !available() {
        return;
    }
    let mut sql = content_sql();
    sql.push(set_option("permalink_structure", structure));
    sql.push(set_option("rewrite_rules", ""));
    sql.push(set_option("posts_per_page", "1"));
    sql.extend(extra.iter().cloned());
    let app = app(db, &sql);
    let urls: Vec<String> = urls().into_iter().map(|u| format!("{prefix}{u}")).collect();
    let code = PHP_REQUESTS.replace("$PREFIX", &format!("'{prefix}'")).replace("$URLS", &format!("'{}'", serde_json::to_string(&urls).unwrap().replace('\'', "\\'")));
    let expected = php_json(db, &code);
    let expected = expected.as_array().expect("array").clone();
    let mut failures = Vec::new();
    let mut compared = 0;
    for (u, exp) in urls.iter().zip(expected.iter()) {
        let ctx = ctx(&app, u);
        let got = rust_results(&ctx, u, &exp["state"], &exp["pre"]);
        for (k, pv) in exp["res"].as_object().unwrap() {
            compared += 1;
            let rv = &got[k];
            let same = pv == rv || (pv.is_null() && rv == &json!(false)) || (pv == &json!(false) && rv.is_null());
            if !same {
                failures.push(format!("{structure} {u} [{k}]\n  php:  {pv}\n  rust: {rv}"));
            }
        }
    }
    let redirects = expected.iter().filter(|e| !e["res"]["canonical"].is_null()).count();
    eprintln!(
        "{structure}: {} URLs, {compared} values compared, {redirects} canonical redirects, {} mismatches",
        urls.len(),
        failures.len()
    );
    assert!(redirects > 10, "too few canonical redirects exercised");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn requests_plain() {
    run("rf_test_rewrite_req_plain", "", &[]);
}

#[test]
fn requests_postname() {
    run("rf_test_rewrite_req_postname", "/%postname%/", &[]);
}

#[test]
fn requests_date() {
    run("rf_test_rewrite_req_date", "/%year%/%monthnum%/%day%/%postname%/", &[]);
}

#[test]
fn requests_index() {
    run("rf_test_rewrite_req_index", "/index.php/%postname%/", &[]);
}

#[test]
fn requests_category_static_front() {
    run(
        "rf_test_rewrite_req_catfront",
        "/%category%/%postname%/",
        &[
            set_option("category_base", "topics"),
            set_option("tag_base", "labels"),
            set_option("show_on_front", "page"),
            set_option("page_on_front", "12"),
            set_option("page_for_posts", "19"),
            set_option("page_comments", "1"),
            set_option("default_comments_page", "oldest"),
        ],
    );
}

#[test]
fn requests_archives_noslash() {
    run("rf_test_rewrite_req_archives", "/archives/%post_id%", &[set_option("page_comments", "1")]);
}

#[test]
fn requests_subdirectory() {
    let home = "http://127.0.0.1:8081/blog";
    run_prefixed(
        "rf_test_rewrite_req_subdir",
        "/%postname%/",
        &[set_option("home", home), set_option("siteurl", home), set_option("page_comments", "1")],
        "/blog",
    );
}

#[test]
fn requests_subdirectory_plain() {
    let home = "http://127.0.0.1:8081/blog";
    run_prefixed(
        "rf_test_rewrite_req_subdir_plain",
        "",
        &[set_option("home", home), set_option("siteurl", home), set_option("default_comments_page", "newest")],
        "/blog",
    );
}
