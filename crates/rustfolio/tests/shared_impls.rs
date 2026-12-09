//! WordPress functions that several crates used to implement on their own and that now
//! have one shared implementation (or one implementation installed through a glue slot),
//! compared with the reference PHP WordPress on the same database copy.

mod common;

use common::*;
use rf_core::json;

macro_rules! need {
    ($e:expr) => {
        match $e {
            Some(v) => v,
            None => return,
        }
    };
}

/// `get_comment_link()` (rf-models, with rf-query / rf-rewrite / rf-formatting behind
/// `CommentTemplateBridges`): paged comments with pretty permalinks build
/// `/hello-world/comment-page-N/#comment-ID` links.
#[test]
fn comment_links_with_pretty_permalinks_and_paged_comments() {
    let db = "rf_test_rustfolio_comment_links";
    let app = need!(app(db));
    let setup = "update_option( 'permalink_structure', '/%postname%/' ); update_option( 'page_comments', 1 );
        update_option( 'comments_per_page', 1 ); update_option( 'default_comments_page', 'oldest' );
        foreach ( array( 'Second', 'Third' ) as $i => $c ) { wp_insert_comment( array( 'comment_post_ID' => 1,
            'comment_content' => $c, 'comment_approved' => 1, 'comment_author' => 'A' . $i,
            'comment_date' => '2026-01-0' . ( $i + 2 ) . ' 10:00:00', 'comment_date_gmt' => '2026-01-0' . ( $i + 2 ) . ' 10:00:00' ) ); }
        flush_rewrite_rules( false ); echo 'ok';";
    assert_eq!(need!(php(db, 0, setup)).trim(), "ok");
    let expected = need!(php(
        db,
        0,
        "foreach ( get_comments( array( 'post_id' => 1, 'orderby' => 'comment_ID', 'order' => 'ASC' ) ) as $c ) {
            echo get_comment_link( $c ), \"\\n\", get_comment_link( $c, array( 'page' => 2 ) ), \"\\n\"; }
            echo get_comment_pages_count( get_comments( array( 'post_id' => 1 ) ) ), \"\\n\";"
    ));
    let ctx = front_ctx(&app, "/");
    let mut rust = String::new();
    let comments = rf_models::comments::get_comments(&ctx, &json!({"post_id": 1, "orderby": "comment_ID", "order": "ASC"}))
        .expect("get_comments");
    let comments: Vec<rf_models::Comment> = match comments {
        rf_models::comments::CommentsResult::Comments(c) => c,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(comments.len(), 3);
    for c in &comments {
        rust.push_str(&rf_models::comments::template::get_comment_link(&ctx, c, &json!({})).unwrap());
        rust.push('\n');
        rust.push_str(&rf_models::comments::template::get_comment_link(&ctx, c, &json!({"page": 2})).unwrap());
        rust.push('\n');
    }
    rust.push_str(&rf_models::comments::get_comment_pages_count(&ctx, &comments, None, None).to_string());
    rust.push('\n');
    assert_same("get_comment_link (paged, pretty permalinks)", &rust, &expected);
}

/// `get_bloginfo()` theme URLs (rf-theme behind `BloginfoProviders`), the shared
/// `get_language_attributes()` for both doctypes and non-HTML `html_type`, and
/// `get_site_icon_url()`.
#[test]
fn bloginfo_language_attributes_site_icon() {
    let db = "rf_test_rustfolio_bloginfo_shared";
    let app = need!(app(db));
    let shows = ["stylesheet_url", "stylesheet_directory", "template_directory", "template_url", "language", "rss2_url", "pingback_url"];
    let code = format!(
        "foreach ( array( {} ) as $s ) {{ echo $s, '=', get_bloginfo( $s, 'display' ), \"\\n\"; }}
        echo get_language_attributes(), \"\\n\", get_language_attributes( 'xhtml' ), \"\\n\";
        echo '[', get_site_icon_url( 32 ), '][', get_site_icon_url( 512, 'http://x/fallback.png' ), \"]\\n\";",
        shows.iter().map(|s| php_str(s)).collect::<Vec<_>>().join(", ")
    );
    let mut expected = need!(php(db, 0, &code));
    let ctx = front_ctx(&app, "/");
    let mut rust = String::new();
    for s in shows {
        rust.push_str(&format!("{s}={}\n", rf_core::bloginfo::get_bloginfo(&ctx, s, "display")));
    }
    rust.push_str(&format!("{}\n{}\n", rf_core::bloginfo::get_language_attributes(&ctx, "html"), rf_core::bloginfo::get_language_attributes(&ctx, "xhtml")));
    rust.push_str(&format!(
        "[{}][{}]\n",
        rf_admin::admin_bar::get_site_icon_url(&ctx, 32),
        rf_login::site_icon::get_site_icon_url(&ctx, 512, "http://x/fallback.png")
    ));
    drop(ctx);
    // A non-HTML `html_type`: `xml:lang` (plus `lang` for the html doctype).
    expected.push_str(&need!(php(
        db,
        0,
        "update_option( 'html_type', 'application/xhtml+xml' ); echo get_language_attributes(), \"\\n\", get_language_attributes( 'xhtml' ), \"\\n\";"
    )));
    let ctx = front_ctx(&app, "/");
    rust.push_str(&format!(
        "{}\n{}\n",
        rf_login::util::get_language_attributes(&ctx),
        rf_core::bloginfo::get_language_attributes(&ctx, "xhtml")
    ));
    assert_same("bloginfo / language_attributes / site icon", &rust, &expected);
}

/// `wp_get_admin_notice()` (rf-formatting; used by rf-login, rf-admin and rf-media).
#[test]
fn admin_notice_markup() {
    let db = "rf_test_rustfolio_admin_notice";
    let app = need!(app(db));
    let cases = [
        json!({}),
        json!({"type": " error ", "dismissible": true, "id": " my-id ", "additional_classes": ["a", "b"]}),
        json!({"attributes": {"data-x": " 1<\"> ", "hidden": true, "aria-hidden": false, "role": "", "0": "inert"}, "paragraph_wrap": false}),
        json!({"attributes": ["inert", true, false], "additional_classes": {"k": "c"}, "dismissible": "yes", "type": 5}),
    ];
    let ctx = front_ctx(&app, "/");
    // The markup filter sees the wrapped message (PHP reuses `$message`).
    rf_core::hooks::add_filter(&ctx, "wp_admin_notice_markup", "test", 10, |_, v, a| {
        json!(format!("{}|{}", rf_core::php::to_php_string(&v), a.first().map(rf_core::php::to_php_string).unwrap_or_default()))
    });
    let mut rust = String::new();
    let mut code = String::from(
        "add_filter( 'wp_admin_notice_markup', function ( $m, $msg ) { return $m . '|' . $msg; }, 10, 2 );\n",
    );
    for c in &cases {
        rust.push_str(&rf_formatting::notices::wp_get_admin_notice(&ctx, "Hi & <b>bye</b>", c));
        rust.push('\n');
        code.push_str(&format!(
            "echo wp_get_admin_notice( 'Hi & <b>bye</b>', json_decode( {}, true ) ), \"\\n\";\n",
            php_str(&c.to_string())
        ));
    }
    let expected = need!(php(db, 0, &code));
    assert_same("wp_get_admin_notice", &rust, &expected);
}

/// Block bindings: `WP_Block::replace_html()` through rf-html (glue's
/// `bindings_replace_html`) for rich text (incl. comma-separated selectors and inner blocks)
/// and attribute sources.
#[test]
fn block_bindings_replace_html() {
    let db = "rf_test_rustfolio_bindings_html";
    let app = need!(app(db));
    let content = r#"<!-- wp:paragraph {"metadata":{"bindings":{"content":{"source":"test/src","args":{"v":"Bound <em>p</em> & <script>x</script>"}}}}} -->
<p class="x">Old <strong>text</strong></p>
<!-- /wp:paragraph -->

<!-- wp:heading {"metadata":{"bindings":{"content":{"source":"test/src","args":{"v":"Head"}}}}} -->
<h2 class="wp-block-heading">Old head</h2>
<!-- /wp:heading -->

<!-- wp:list -->
<ul class="wp-block-list"><!-- wp:list-item {"metadata":{"bindings":{"content":{"source":"test/src","args":{"v":"Item"}}}}} -->
<li>Old item<!-- wp:list -->
<ul class="wp-block-list"><!-- wp:list-item -->
<li>Nested</li>
<!-- /wp:list-item --></ul>
<!-- /wp:list --></li>
<!-- /wp:list-item --></ul>
<!-- /wp:list -->

<!-- wp:buttons -->
<div class="wp-block-buttons"><!-- wp:button {"metadata":{"bindings":{"text":{"source":"test/src","args":{"v":"Click"}},"url":{"source":"test/src","args":{"v":"https://example.com/?a=1&b=2"}}}}} -->
<div class="wp-block-button"><a class="wp-block-button__link wp-element-button">Old</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->

<!-- wp:image {"metadata":{"bindings":{"url":{"source":"test/src","args":{"v":"javascript:alert(1)"}},"alt":{"source":"test/src","args":{"v":"A \"quoted\" alt"}}}}} -->
<figure class="wp-block-image"><img src="old.png" alt=""/></figure>
<!-- /wp:image -->"#;
    let ctx = front_ctx(&app, "/");
    rf_blocks::bindings::register_block_bindings_source_at_request(
        &ctx,
        "test/src",
        rf_blocks::bindings::BlockBindingsSourceArgs {
            label: Some("Test".into()),
            get_value_callback: Some(std::sync::Arc::new(|_, args, _, _| args.get("v").cloned())),
            uses_context: None,
        },
    );
    let rust = rf_blocks::render::do_blocks(&ctx, content);
    let code = format!(
        "register_block_bindings_source( 'test/src', array( 'label' => 'Test', 'get_value_callback' => function ( $args ) {{ return $args['v']; }} ) );
        echo do_blocks( {} );",
        php_str(content)
    );
    let expected = need!(php(db, 0, &code));
    assert!(rust.contains("Bound <em>p</em>") && rust.contains(">Click</a>") && rust.contains("Nested"), "{rust}");
    assert_same("block bindings replace_html", &rust, &expected);
}

/// `rest_get_avatar_urls()` (rf-rest with rf-rewrite's `get_avatar_url()` behind
/// `RestBridges::avatar_url_opt`): pingbacks have no avatar, so PHP returns `false`
/// for every size, not an empty string.
#[test]
fn rest_avatar_urls_keep_false_for_pingbacks() {
    let db = "rf_test_rustfolio_rest_avatar_false";
    let app = need!(app(db));
    let id = need!(php(
        db,
        0,
        "echo wp_insert_comment( array( 'comment_post_ID' => 1, 'comment_content' => 'ping',
            'comment_approved' => 1, 'comment_type' => 'pingback', 'comment_author' => 'Site',
            'comment_author_url' => 'http://example.org/' ) ), ',', wp_insert_comment( array(
            'comment_post_ID' => 1, 'comment_content' => 'c', 'comment_approved' => 1,
            'comment_author' => 'B', 'comment_author_email' => 'b@example.org' ) );"
    ));
    let ids: Vec<u64> = id.trim().split(',').map(|s| s.parse().unwrap()).collect();
    let expected = need!(php(
        db,
        0,
        &format!(
            "foreach ( array( {} ) as $id ) {{ echo wp_json_encode( rest_get_avatar_urls( get_comment( $id ) ) ), \"\\n\"; }}",
            id.trim()
        )
    ));
    let ctx = front_ctx(&app, "/");
    let mut rust = String::new();
    for cid in ids {
        let c = rf_models::comments::get_comment(&ctx, cid).unwrap().expect("comment");
        let v = rf_rest::api::rest_get_avatar_urls(&ctx, &rf_rest::bridges::AvatarFor::Comment(Box::new(c)));
        rust.push_str(&rf_core::util::wp_json_encode(&v));
        rust.push('\n');
    }
    assert!(expected.contains("false"), "PHP output: {expected}");
    assert_same("rest_get_avatar_urls (pingback + comment)", &rust, &expected);
}

/// `WP_Comment_Query` / `WP_User_Query` read `FOUND_ROWS()` on the connection that ran the
/// `SQL_CALC_FOUND_ROWS` query: under concurrent requests (pooled connections) the totals
/// stay those of PHP (`X-WP-Total` of `/wp/v2/comments` used to flip to another query's count).
#[test]
fn found_rows_totals_under_concurrency() {
    let db = "rf_test_rustfolio_found_rows";
    let app = need!(app(db));
    let setup = "for ( $i = 0; $i < 7; $i++ ) { wp_insert_comment( array( 'comment_post_ID' => 1, 'comment_content' => 'c' . $i,
        'comment_approved' => 1, 'comment_author' => 'A' ) ); }
        for ( $i = 0; $i < 3; $i++ ) { wp_insert_user( array( 'user_login' => 'fr' . $i, 'user_pass' => 'x', 'user_email' => 'fr' . $i . '@example.org' ) ); }
        $q = new WP_Comment_Query( array( 'number' => 2, 'no_found_rows' => false, 'status' => 'approve' ) );
        $u = new WP_User_Query( array( 'number' => 1, 'count_total' => true ) );
        echo $q->found_comments, ',', $u->get_total();";
    let expected = need!(php(db, 0, setup));
    let expected = expected.trim().to_string();
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let app = app.clone();
            std::thread::spawn(move || {
                let mut seen = Vec::new();
                for i in 0..25 {
                    let ctx = front_ctx(&app, "/");
                    if (t + i) % 2 == 0 {
                        let mut q = rf_models::comments::query::CommentQuery::new();
                        q.query(&ctx, &json!({"number": 2, "no_found_rows": false, "status": "approve"})).unwrap();
                        let mut u = rf_models::users::query::UserQuery::new(&ctx, &json!({"number": 1, "count_total": true})).unwrap();
                        u.query(&ctx).unwrap();
                        seen.push(format!("{},{}", q.found_comments, u.total_users));
                    } else {
                        // Other queries interleaving on the pool.
                        let _ = ctx.db().get_var("SELECT SQL_CALC_FOUND_ROWS ID FROM wp_posts LIMIT 1", ());
                    }
                }
                seen
            })
        })
        .collect();
    for h in threads {
        for s in h.join().unwrap() {
            assert_eq!(s, expected, "found rows (comments,users)");
        }
    }
}
