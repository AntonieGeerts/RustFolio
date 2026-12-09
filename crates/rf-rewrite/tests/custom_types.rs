//! Custom post types, custom taxonomies, endpoints, extra permastructs, rewrite tags and
//! custom rules compared with real WordPress: the full generated rules array,
//! `WP::parse_request()` for URLs hitting them, and the link functions for their objects.

mod common;

use common::*;
use rf_core::{AppBuilder, App, Value, json};
use rf_rewrite::links::{self, PostArg, TermArg};
use std::sync::Arc;

/// The registrations, in PHP (run after `init`, which appends them in the same order the
/// Rust boot registrations are replayed).
const PHP_REG: &str = r#"
add_filter( 'pre_update_option_rewrite_rules', function ( $n, $o ) { return $o; }, 10, 2 );
register_post_type( 'book', array( 'public' => true, 'has_archive' => true, 'rewrite' => array( 'slug' => 'books' ), 'supports' => array( 'title', 'editor', 'comments' ) ) );
register_post_type( 'guide', array( 'public' => true, 'hierarchical' => true, 'has_archive' => 'guides', 'rewrite' => array( 'with_front' => false ) ) );
register_post_type( 'memo', array( 'public' => false, 'publicly_queryable' => true, 'rewrite' => array( 'slug' => 'memos', 'feeds' => true, 'pages' => false, 'ep_mask' => EP_PERMALINK ) ) );
register_post_type( 'secretcpt', array( 'public' => false, 'rewrite' => array( 'slug' => 'hidden' ), 'query_var' => 'hid' ) );
register_taxonomy( 'genre', array( 'book' ), array( 'hierarchical' => true, 'rewrite' => array( 'hierarchical' => true ) ) );
register_taxonomy( 'shelf', array( 'book', 'guide' ), array( 'rewrite' => array( 'slug' => 'shelf', 'with_front' => false, 'ep_mask' => EP_CATEGORIES ), 'query_var' => 'shelf_q' ) );
register_taxonomy( 'internal', array( 'book' ), array( 'public' => false, 'rewrite' => false ) );
add_rewrite_endpoint( 'json', EP_PERMALINK | EP_PAGES );
add_rewrite_endpoint( 'print', EP_ALL, 'printme' );
add_rewrite_rule( '^custom/([0-9]+)/?$', 'index.php?p=$matches[1]', 'top' );
add_rewrite_rule( '^bottom/(.+)$', 'index.php?pagename=$matches[1]', 'bottom' );
add_rewrite_rule( '^arr/([a-z]+)/?$', array( 'post_type' => 'book', 'name' => '$matches[1]' ), 'top' );
add_rewrite_tag( '%lang%', '([a-z]{2})' );
add_permastruct( 'langs', 'lang/%lang%', array( 'with_front' => false ) );
"#;

fn register_rust(b: &mut AppBuilder) {
    use rf_rewrite::state::*;
    use rf_rewrite::{EP_ALL, EP_CATEGORIES, EP_PAGES, EP_PERMALINK};
    let pt = |b: &mut AppBuilder, n: &str, a: Value| rf_models::post_types::register_post_type(b, n, a).expect("cpt");
    pt(b, "book", json!({"public": true, "has_archive": true, "rewrite": {"slug": "books"}, "supports": ["title", "editor", "comments"]}));
    pt(b, "guide", json!({"public": true, "hierarchical": true, "has_archive": "guides", "rewrite": {"with_front": false}}));
    pt(
        b,
        "memo",
        json!({"public": false, "publicly_queryable": true, "rewrite": {"slug": "memos", "feeds": true, "pages": false, "ep_mask": EP_PERMALINK}}),
    );
    pt(b, "secretcpt", json!({"public": false, "rewrite": {"slug": "hidden"}, "query_var": "hid"}));
    let tx = |b: &mut AppBuilder, n: &str, o: Value, a: Value| rf_models::taxonomies::register_taxonomy_boot(b, n, o, a).expect("tax");
    tx(b, "genre", json!(["book"]), json!({"hierarchical": true, "rewrite": {"hierarchical": true}}));
    tx(
        b,
        "shelf",
        json!(["book", "guide"]),
        json!({"rewrite": {"slug": "shelf", "with_front": false, "ep_mask": EP_CATEGORIES}, "query_var": "shelf_q"}),
    );
    tx(b, "internal", json!(["book"]), json!({"public": false, "rewrite": false}));
    add_rewrite_endpoint_boot(b, "json", EP_PERMALINK | EP_PAGES, None);
    add_rewrite_endpoint_boot(b, "print", EP_ALL, Some("printme"));
    add_rewrite_rule_boot(b, "^custom/([0-9]+)/?$", "index.php?p=$matches[1]", "top");
    add_rewrite_rule_boot(b, "^bottom/(.+)$", "index.php?pagename=$matches[1]", "bottom");
    add_rewrite_init(b, |ctx| {
        rf_rewrite::api::add_rewrite_rule_array(ctx, "^arr/([a-z]+)/?$", &[("post_type", "book"), ("name", "$matches[1]")], "top")
    });
    add_rewrite_tag_boot(b, "%lang%", "([a-z]{2})", "");
    add_permastruct_boot(b, "langs", "lang/%lang%", json!({"with_front": false}));
}

fn content() -> Vec<String> {
    let mut sql = content_sql();
    let post = |id: u64, name: &str, ptype: &str, parent: u64| {
        format!(
            "INSERT INTO wp_posts (ID, post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, \
             post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, post_modified, \
             post_modified_gmt, post_content_filtered, post_parent, guid, menu_order, post_type, post_mime_type, comment_count) \
             VALUES ({id}, 1, '2024-07-01 00:00:00', '2024-07-01 00:00:00', 'x', 'T{id}', '', 'publish', 'open', 'open', '', \
             '{name}', '', '', '2024-07-01 00:00:00', '2024-07-01 00:00:00', '', {parent}, 'http://127.0.0.1:8081/?p={id}', 0, '{ptype}', '', 0)"
        )
    };
    sql.push(post(30, "dune", "book", 0));
    sql.push(post(31, "handbook", "guide", 0));
    sql.push(post(32, "chapter-1", "guide", 31));
    sql.push(post(33, "note", "memo", 0));
    sql.push(post(34, "hush", "secretcpt", 0));
    sql.push(post(35, "cover", "attachment", 30));
    sql.push(
        "INSERT INTO wp_terms (term_id, name, slug, term_group) VALUES (10, 'SciFi', 'scifi', 0), (11, 'Space Opera', 'space-opera', 0), (12, 'Top', 'top', 0), (13, 'Int', 'int', 0)".into(),
    );
    sql.push(
        "INSERT INTO wp_term_taxonomy (term_taxonomy_id, term_id, taxonomy, description, parent, count) VALUES (10, 10, 'genre', '', 0, 0), (11, 11, 'genre', '', 10, 1), (12, 12, 'shelf', '', 0, 2), (13, 13, 'internal', '', 0, 1)".into(),
    );
    sql.push("INSERT INTO wp_term_relationships (object_id, term_taxonomy_id, term_order) VALUES (30, 11, 0), (30, 12, 0), (31, 12, 0), (30, 13, 0)".into());
    sql
}

fn app_for(db: &str, structure: &str) -> Arc<App> {
    let mut sql = content();
    sql.push(set_option("permalink_structure", structure));
    sql.push(set_option("rewrite_rules", ""));
    let mut b = rf_core::testing::test_builder(db);
    for q in &sql {
        b.db.as_ref().unwrap().query(q, ()).unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    rf_models::register(&mut b);
    rf_auth::register(&mut b);
    rf_rewrite::register(&mut b);
    register_rust(&mut b);
    b.build()
}

const URLS: &[&str] = &[
    "/books/", "/books", "/books/dune/", "/books/dune/2/", "/books/dune/feed/", "/books/dune/json/", "/books/dune/json/x/",
    "/books/dune/print/", "/books/dune/print/1/", "/books/feed/", "/books/feed/atom/", "/books/atom/", "/books/page/2/",
    "/books/dune/comment-page-2/", "/books/dune/embed/", "/books/dune/trackback/", "/books/dune/cover/",
    "/books/dune/attachment/cover/", "/books/dune/cover/json/", "/guides/", "/guides/page/2/", "/guides/feed/",
    "/guide/handbook/", "/guide/handbook/chapter-1/", "/guide/handbook/chapter-1/json/", "/guide/handbook/feed/",
    "/guide/handbook/chapter-1/2/", "/memos/note/", "/memos/note/feed/", "/memos/note/page/2/", "/memos/page/2/",
    "/memos/", "/hidden/hush/", "/genre/scifi/", "/genre/scifi/space-opera/", "/genre/scifi/feed/",
    "/genre/scifi/page/2/", "/genre/scifi/print/", "/genre/scifi/embed/", "/shelf/top/", "/shelf/top/page/2/",
    "/shelf/top/print/", "/shelf/top/feed/rss2/", "/lang/en/", "/lang/en/page/2/", "/lang/en/feed/", "/lang/eng/",
    "/custom/30/", "/bottom/x/y", "/arr/dune/", "/hello-world/json/", "/hello-world/print/", "/hello-world/print/a/b/",
    "/sample-page/json/", "/sample-page/print/", "/print/", "/2024/print/", "/category/news/print/", "/author/admin/print/",
    "/search/x/print/", "/feed/print/", "/archives/30", "/archives/30/json", "/?book=dune", "/?post_type=book",
    "/?post_type=book&name=dune", "/?post_type=secretcpt", "/?hid=hush", "/?genre=scifi", "/?genre=sci%20fi",
    "/?shelf_q=top", "/?shelf=top", "/?taxonomy=shelf&term=top", "/?taxonomy=internal&term=int", "/?printme=1",
    "/?print=1", "/?json=1", "/?json", "/?guide=handbook/chapter-1", "/?memo=note", "/?lang=en",
    "/?post_type[]=book&post_type[]=secretcpt",
];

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
    unset( $_SERVER['PATH_INFO'] ); $_SERVER['PHP_SELF'] = '/index.php';
    $w = new WP();
    $w->public_query_vars = $GLOBALS['wp']->public_query_vars;
    $w->parse_request();
    $out[] = array( 'qv' => (object) $w->query_vars, 'rule' => (string) $w->matched_rule, 'query' => (string) $w->matched_query, 'request' => (string) $w->request );
}
echo "\n", json_encode( $out );
"#;

const PHP_LINKS: &str = r#"
$o = array();
foreach ( array( 30, 31, 32, 33, 34, 35 ) as $id ) {
    $o[ 'perm_' . $id ] = get_permalink( $id );
    $o[ 'perm_leave_' . $id ] = get_permalink( $id, true );
    $o[ 'post_perm_sample_' . $id ] = get_post_permalink( $id, false, true );
    $o[ 'pcfeed_' . $id ] = get_post_comments_feed_link( $id );
    $o[ 'shortlink_' . $id ] = wp_get_shortlink( $id );
}
foreach ( array( 'book', 'guide', 'memo', 'secretcpt' ) as $pt ) {
    $o[ 'pta_' . $pt ] = get_post_type_archive_link( $pt );
    $o[ 'pta_feed_' . $pt ] = get_post_type_archive_feed_link( $pt );
    $o[ 'pta_feed_atom_' . $pt ] = get_post_type_archive_feed_link( $pt, 'atom' );
}
foreach ( array( array( 10, 'genre' ), array( 11, 'genre' ), array( 12, 'shelf' ), array( 13, 'internal' ) ) as $t ) {
    $l = get_term_link( $t[0], $t[1] );
    $o[ 'term_' . $t[0] ] = is_wp_error( $l ) ? false : $l;
    $o[ 'term_feed_' . $t[0] ] = get_term_feed_link( $t[0], $t[1] );
    $o[ 'term_feed_atom_' . $t[0] ] = get_term_feed_link( $t[0], $t[1], 'atom' );
}
$o['extra_ps'] = array();
foreach ( $GLOBALS['wp_rewrite']->extra_permastructs as $k => $p ) { $o['extra_ps'][] = $k . '=' . $p['struct'] . '|' . $p['ep_mask'] . '|' . (int) $p['with_front'] . (int) $p['paged'] . (int) $p['feed'] . (int) $p['forcomments'] . (int) $p['walk_dirs'] . (int) $p['endpoints']; }
$o['qvs'] = $GLOBALS['wp']->public_query_vars;
foreach ( array( '/books/dune/', '/guide/handbook/chapter-1/', '/memos/note/', '/?book=dune', '/?guide=handbook/chapter-1', '/archives/30', '/books/dune/cover/', '/hidden/hush/' ) as $u ) {
    $o[ 'url_to_postid ' . $u ] = url_to_postid( home_url( $u ) );
}
echo "\n", json_encode( $o );
"#;

fn rust_links(ctx: &rf_core::Ctx) -> Value {
    let o = |v: Option<String>| v.map(Value::String).unwrap_or(Value::Bool(false));
    let mut m = rf_core::Map::new();
    for id in [30u64, 31, 32, 33, 34, 35] {
        m.insert(format!("perm_{id}"), o(links::get_permalink(ctx, PostArg::Id(id), false)));
        m.insert(format!("perm_leave_{id}"), o(links::get_permalink(ctx, PostArg::Id(id), true)));
        m.insert(format!("post_perm_sample_{id}"), o(links::get_post_permalink(ctx, PostArg::Id(id), false, true)));
        m.insert(format!("pcfeed_{id}"), json!(links::get_post_comments_feed_link(ctx, id, "")));
        m.insert(format!("shortlink_{id}"), json!(links::wp_get_shortlink(ctx, id, "post", true)));
    }
    for pt in ["book", "guide", "memo", "secretcpt"] {
        m.insert(format!("pta_{pt}"), o(links::get_post_type_archive_link(ctx, pt)));
        m.insert(format!("pta_feed_{pt}"), o(links::get_post_type_archive_feed_link(ctx, pt, "")));
        m.insert(format!("pta_feed_atom_{pt}"), o(links::get_post_type_archive_feed_link(ctx, pt, "atom")));
    }
    for (id, tax) in [(10u64, "genre"), (11, "genre"), (12, "shelf"), (13, "internal")] {
        m.insert(format!("term_{id}"), o(links::get_term_link(ctx, TermArg::Id(id), tax)));
        m.insert(format!("term_feed_{id}"), o(links::get_term_feed_link(ctx, TermArg::Id(id), tax, "")));
        m.insert(format!("term_feed_atom_{id}"), o(links::get_term_feed_link(ctx, TermArg::Id(id), tax, "atom")));
    }
    let rw = rf_rewrite::state::wp_rewrite(ctx);
    let ps: Vec<String> = rw
        .extra_permastructs
        .iter()
        .map(|(k, p)| {
            format!(
                "{k}={}|{}|{}{}{}{}{}{}",
                p.struct_,
                p.ep_mask,
                p.with_front as u8,
                p.paged as u8,
                p.feed as u8,
                p.forcomments as u8,
                p.walk_dirs as u8,
                p.endpoints as u8
            )
        })
        .collect();
    m.insert("extra_ps".into(), json!(ps));
    m.insert("qvs".into(), json!(rf_rewrite::state::wp(ctx).public_query_vars));
    for u in ["/books/dune/", "/guide/handbook/chapter-1/", "/memos/note/", "/?book=dune", "/?guide=handbook/chapter-1", "/archives/30", "/books/dune/cover/", "/hidden/hush/"] {
        let full = rf_core::links::home_url(ctx, u);
        m.insert(format!("url_to_postid {u}"), json!(rf_rewrite::api::url_to_postid(ctx, &full).unwrap()));
    }
    Value::Object(m)
}

fn run(db: &str, structure: &str) {
    if !available() {
        return;
    }
    let app = app_for(db, structure);
    let mut failures = Vec::new();

    // 1. The full rules array.
    let ctx = ctx(&app, "/");
    let rust = rf_rewrite::state::update_wp_rewrite(&ctx, |r| {
        r.matches = "matches".into();
        r.rewrite_rules(&ctx)
    });
    let php_rules = php_json(
        db,
        &format!(
            "{PHP_REG} global $wp_rewrite; $wp_rewrite->matches = 'matches'; $r = $wp_rewrite->rewrite_rules(); echo \"\\n\", json_encode( (object) $r );"
        ),
    );
    let php_pairs: Vec<(String, String)> = php_rules
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
        .unwrap_or_default();
    let rust_pairs: Vec<(String, String)> = rust.into_iter().collect();
    for (i, (a, b)) in php_pairs.iter().zip(rust_pairs.iter()).enumerate() {
        if a != b {
            failures.push(format!("{structure}: rule #{i}\n  php:  {a:?}\n  rust: {b:?}"));
            break;
        }
    }
    if php_pairs.len() != rust_pairs.len() {
        failures.push(format!("{structure}: rule count php {} rust {}", php_pairs.len(), rust_pairs.len()));
    }
    eprintln!("{structure}: {} rules", php_pairs.len());

    // 2. Links, permastructs, query vars, url_to_postid.
    let php_links = php_json(db, &format!("{PHP_REG}{PHP_LINKS}"));
    let ctx = common::ctx(&app, "/");
    let rust_links = rust_links(&ctx);
    for (k, v) in php_links.as_object().unwrap() {
        let got = rust_links.get(k).cloned().unwrap_or(Value::Null);
        let same = v == &got || (v.is_null() && got == json!(false)) || (v == &json!("") && got == json!(false));
        if !same {
            failures.push(format!("{structure} [{k}]\n  php:  {v}\n  rust: {got}"));
        }
    }

    // 3. parse_request.
    let urls: Vec<String> = URLS.iter().map(|s| s.to_string()).collect();
    let code = format!(
        "{PHP_REG}{}",
        PHP_PARSE.replace("$URLS", &format!("'{}'", serde_json::to_string(&urls).unwrap().replace('\'', "\\'")))
    );
    let expected = php_json(db, &code);
    for (u, exp) in urls.iter().zip(expected.as_array().expect("array")) {
        let ctx = common::ctx(&app, u);
        rf_rewrite::wp::parse_request(&ctx, &Value::Null).expect("parse_request");
        let w = rf_rewrite::state::wp(&ctx);
        let got = json!({"qv": Value::Object(w.query_vars.clone()), "rule": w.matched_rule, "query": w.matched_query, "request": w.request});
        let (a, b) = (serde_json::to_string(exp).unwrap(), serde_json::to_string(&got).unwrap());
        if a != b {
            failures.push(format!("{structure} {u}\n  php:  {a}\n  rust: {b}"));
        }
    }
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn custom_types_plain() {
    run("rf_test_rewrite_cpt_plain", "");
}

#[test]
fn custom_types_postname() {
    run("rf_test_rewrite_cpt_postname", "/%postname%/");
}

#[test]
fn custom_types_archives() {
    run("rf_test_rewrite_cpt_archives", "/archives/%post_id%");
}

#[test]
fn custom_types_index() {
    run("rf_test_rewrite_cpt_index", "/index.php/%year%/%postname%/");
}
