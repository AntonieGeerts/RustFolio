//! Full front-end responses (status, compared headers, normalized HTML) against PHP
//! WordPress 7.1.5 for the block themes TT5 / TT4 / TT3, pretty and plain permalinks, a
//! static front page and a logged-in administrator (admin bar).
//!
//! The dynamic blocks RustFolio does not render yet (PHP `get_dynamic_block_names()` minus
//! the Rust blocks with a render callback) render as `''` on both sides, so the page shell
//! — head, body classes, enqueued assets, footer scripts, speculation rules, status and
//! headers — is compared byte for byte. `RF_FRONTEND_NO_MASK=1` disables the mask (the
//! remaining differences are then the unported blocks; see the crate docs).

mod common;
use common::*;

fn compare_all(site: &Site, urls: &[&str], cookies: &indexmap::IndexMap<String, String>) {
    for url in urls {
        compare(site, url, &Req::get(url).with_cookies(cookies));
    }
}

const ANON: fn() -> indexmap::IndexMap<String, String> = indexmap::IndexMap::new;

/// The URLs every variant is checked with (pretty permalinks).
const COMMON_PRETTY: &[&str] = &[
    "/",
    "/page/2/",
    "/page/99/",
    "/hello-world/",
    "/busy-discussion/",
    "/busy-discussion/comment-page-2/",
    "/sample-page/",
    "/about/",
    "/about/team/",
    "/tag/rust/",
    "/author/admin/",
    "/2025/",
    "/2025/07/",
    "/2025/07/01/",
    "/?s=hello",
    "/?s=zzzznomatch",
    "/nonexistent/",
    "/paginated-post/2/",
    "/protected-post/",
    "/long-read/",
    "/?attachment_id=5",
    "/landing/",
    "/robots.txt",
    "/favicon.ico",
    "/?p=1",
    "/?page_id=2",
    "/?cat=1",
    "/hello-world/embed/",
];

#[test]
fn tt5_pretty_permalinks() {
    let Some(site) = site("rf_test_frontend_tt5", TT5_PRETTY) else {
        return;
    };
    compare_all(&site, COMMON_PRETTY, &ANON());
    compare_all(
        &site,
        &[
            "/search/hello/",
            "/2025/page/2/",
            "/hello-world/comment-page-1/",
            "/blocks-text/",
            "/blocks-theme/",
            "/unicode-post/",
            "/no-title-template/",
            "/private-post/",
            "/draft-post/",
            "/?p=48&preview=true",
            "/?p=999999",
            "/admin",
            "/login",
            "/dashboard",
            "/hello-world/?replytocom=1",
            "/busy-discussion/embed/",
            "/nonexistent/embed/",
            // Trackbacks (GET: the "not a trackback" error response) through the front
            // controller and wp-trackback.php directly.
            "/hello-world/trackback/",
            "/wp-trackback.php?p=1",
            "/wp-trackback.php?p=999999",
            "/wp-trackback.php",
        ],
        &ANON(),
    );
    // Password-protected post with the post-password cookie.
    let pass = site.post_password_cookie("secret");
    compare_all(&site, &["/protected-post/", "/protected-page/"], &pass);
}

#[test]
fn tt5_logged_in_admin_bar() {
    let Some(site) = site("rf_test_frontend_admin", TT5_PRETTY) else {
        return;
    };
    let admin = site.login_cookies(1);
    compare_all(
        &site,
        &[
            "/",
            "/hello-world/",
            "/about/",
            "/protected-post/",
            "/private-post/",
            "/nonexistent/",
            "/?s=x",
            "/?p=45&preview=true",
            "/?page_id=67&preview=true",
            "/?p=48&preview=true",
            "/hello-world/embed/",
            "/busy-discussion/",
        ],
        &admin,
    );
}

#[test]
fn tt4_pretty_permalinks() {
    let v = Variant {
        theme: "twentytwentyfour",
        ..TT5_PRETTY
    };
    let Some(site) = site("rf_test_frontend_tt4", v) else {
        return;
    };
    compare_all(&site, COMMON_PRETTY, &ANON());
}

#[test]
fn tt3_pretty_permalinks() {
    let v = Variant {
        theme: "twentytwentythree",
        ..TT5_PRETTY
    };
    let Some(site) = site("rf_test_frontend_tt3", v) else {
        return;
    };
    compare_all(&site, COMMON_PRETTY, &ANON());
}

#[test]
fn tt5_plain_permalinks() {
    let v = Variant {
        permalinks: "",
        ..TT5_PRETTY
    };
    let Some(site) = site("rf_test_frontend_plain", v) else {
        return;
    };
    compare_all(
        &site,
        &[
            "/",
            "/?paged=2",
            "/?p=1",
            "/?p=76",
            "/?p=76&cpage=2",
            "/?page_id=2",
            "/?page_id=61",
            "/?cat=1",
            "/?tag=rust",
            "/?author=1",
            "/?m=2025",
            "/?m=202507",
            "/?s=hello",
            "/?p=999999",
            "/?p=33&page=2",
            "/?p=46",
            "/?attachment_id=5",
            "/?p=1&embed=true",
            "/hello-world/",
            "/wp-admin/",
        ],
        &ANON(),
    );
}

#[test]
fn tt5_static_front_page() {
    let v = Variant {
        static_front: true,
        ..TT5_PRETTY
    };
    let Some(site) = site("rf_test_frontend_front", v) else {
        return;
    };
    compare_all(
        &site,
        &[
            "/",
            "/blog/",
            "/blog/page/2/",
            "/front-page/",
            "/?page_id=65",
            "/hello-world/",
            "/page/2/",
            "/?paged=2",
        ],
        &ANON(),
    );
}

#[test]
fn head_requests_and_feeds_without_a_feed_crate() {
    let Some(site) = site("rf_test_frontend_misc", TT5_PRETTY) else {
        return;
    };
    // HEAD: `exit_on_http_head` stops after template_redirect (headers, no body).
    for url in ["/", "/hello-world/", "/nonexistent/"] {
        let r = Req {
            method: "HEAD".into(),
            ..Req::get(url)
        };
        let rs = site.rust(&r);
        let ph = site.php(&r);
        assert_eq!(rs.status, ph.status, "HEAD {url}");
        let (mut rh, mut phh) = (compared_headers(&rs), compared_headers(&ph));
        rh.sort();
        phh.sort();
        assert_eq!(rh, phh, "HEAD {url}");
        assert!(rs.body.is_empty(), "HEAD {url}: body");
    }
    // Without the feed crate's `do_feed_*` actions do_feed() dies like PHP does for an
    // unknown feed type (404, "not a valid feed template").
    let rs = site.rust(&Req::get("/feed/"));
    if rs.status == 404 {
        assert!(
            rs.body.contains("This is not a valid feed template."),
            "{}",
            rs.body
        );
    } else {
        // The feed crate is wired: the whole feed must match.
        compare(&site, "/feed/", &Req::get("/feed/"));
    }
    compare(
        &site,
        "/feed/nonexistent-type/",
        &Req::get("/feed/nonexistent-type/"),
    );
}

/// Edge cases of the request parser, the main query, canonical redirects and the template
/// hierarchy (TT5, pretty permalinks), checked with the page shell like the other tests.
#[test]
fn tt5_edge_cases() {
    let Some(site) = site("rf_test_frontend_edge", TT5_PRETTY) else {
        return;
    };
    compare_all(
        &site,
        &[
            "/hello-world",
            "/HELLO-WORLD/",
            "/page/1/",
            "/index.php",
            "/index.php/hello-world/",
            "/?s=",
            "/?s=hello&paged=2",
            "/search/filler/page/2/",
            "/category/uncategorized/",
            "/category/uncategorized/page/2/",
            "/?cat=999",
            "/tag/nonexist/",
            "/author/nobody/",
            "/?name=hello-world",
            "/?pagename=about",
            "/?pagename=nonexistent",
            "/?post_type=page",
            "/?post_type=post",
            "/hello-world/2/",
            "/hello-world/?page=5",
            "/?p=1&cpage=2",
            "/?error=404",
            "/?rest_route=/wp/v2/types/post",
            "/?replytocom=999",
            "/?m=2025&paged=2",
            "/?year=2025&monthnum=13",
            "/type/aside/",
            "/?post_format=aside",
            "/?s=%3Cscript%3E",
            "/scheduled-post/",
            "/pending-post/",
            "/trashed-post/",
            "/?p=47",
            "/sticky-post/",
            "/format-gallery/",
            "/?author_name=admin",
            "/about/team/member/",
            "/history/",
            "/blocks-dynamic/",
            "/embed-local/",
            "/classic-shortcodes/",
            "/many-terms/",
            "/?preview_id=1&preview_nonce=bad",
            "/?p=1&preview=true",
            "/2024/01/02/",
            "/?robots=1",
            "/?favicon=1",
            "/?tb=1&p=1",
            "/?p=1&embed=true",
            "/about/embed/",
            "/?page_id=60&embed=true",
            "/blocks-media/landscape/",
            "/?attachment=landscape",
            "/?post_type=wp_block",
            "/?p=57",
            "/?taxonomy=category&term=uncategorized",
            "/?orderby=title&order=asc",
            "/?posts_per_page=1",
            "/privacy-policy/",
            "/contact/",
            "/private-page/",
            "/draft-page/",
            // REST requests through the front controller (`parse_request` → rest_api_loaded()).
            "/wp-json/wp/v2/posts/1",
            "/wp-json/wp/v2/posts/999",
            "/wp-json/wp/v2/types/post",
            "/?rest_route=/wp/v2/types/post",
            "/?rest_route[]=x",
            "/index.php/wp-json/wp/v2/types/post",
            "/wp-json/wp/v2/posts?per_page=1&_fields=id",
            "/wp-jsonx/",
            // `wp_using_themes()` false: no template_redirect (no canonical redirect, no admin
            // bar init), robots / favicon / feeds / trackbacks only, otherwise an empty page.
            "/?rf_no_themes=1",
            "/hello-world?rf_no_themes=1",
            "/robots.txt?rf_no_themes=1",
            "/hello-world/trackback/?rf_no_themes=1",
            "/feed/nonexistent-type/?rf_no_themes=1",
        ],
        &ANON(),
    );
    // Other request methods: POST runs the same front controller; HEAD of robots.txt stops
    // after template_redirect like any HEAD request.
    for url in ["/", "/hello-world/", "/nonexistent/", "/?s=post"] {
        let r = Req {
            method: "POST".into(),
            body: "foo=bar&s=ignored".into(),
            ..Req::get(url)
        };
        compare(&site, &format!("POST {url}"), &r);
    }
    let r = Req {
        method: "HEAD".into(),
        ..Req::get("/robots.txt")
    };
    let (rs, ph) = (site.rust(&r), site.php(&r));
    assert_eq!(
        (rs.status, rs.body.is_empty()),
        (ph.status, ph.body.is_empty()),
        "HEAD /robots.txt"
    );
}

/// Trackback pings (POST) through the front controller (`is_trackback()` →
/// wp-trackback.php) and wp-trackback.php directly: pings closed, then open (same responses,
/// same stored comments, the duplicate check on the second ping).
#[test]
fn trackback_pings() {
    let Some(site) = site("rf_test_frontend_tb", TT5_PRETTY) else {
        return;
    };
    let body = "title=Ping+title&url=http%3A%2F%2Fexample.com%2Fping&excerpt=Some+excerpt&blog_name=Example+Blog";
    // Each side pings its own post (the pings are stored in the shared database).
    let pairs = [
        (
            22,
            23,
            "/filler-post-05/trackback/",
            "/filler-post-06/trackback/",
        ),
        (24, 25, "/wp-trackback.php?p=24", "/wp-trackback.php?p=25"),
    ];
    let ping = |rounds: usize| {
        for (rid, pid, rust_url, php_url) in pairs {
            for round in 0..rounds {
                let req = |url: &str| Req {
                    method: "POST".into(),
                    body: body.into(),
                    ..Req::get(url)
                };
                // Both sides ping from 127.0.0.1: move the stored pings back in time so that the
                // other side's flood check (15 s per IP) does not see them.
                let backdate = || {
                    wp_php(
                        &site.db,
                        "global $wpdb; $wpdb->query( \"UPDATE $wpdb->comments SET comment_date_gmt = DATE_SUB( comment_date_gmt, INTERVAL 1 HOUR )\" );",
                    );
                };
                let rs = site.rust(&req(rust_url));
                backdate();
                let ph = site.php(&req(php_url));
                backdate();
                assert_eq!(rs.status, ph.status, "{rust_url} #{round}: status");
                assert_same(&format!("tb {rust_url} {round}"), &rs.body, &ph.body);
                let fix = |v: &str| {
                    v.replace(&format!("p={rid}>"), &format!("p={pid}>"))
                        .replace(&format!("posts/{rid}>"), &format!("posts/{pid}>"))
                };
                let mut rh: Vec<(String, String)> = compared_headers(&rs)
                    .into_iter()
                    .map(|(n, v)| (n, fix(&v)))
                    .collect();
                let mut phh = compared_headers(&ph);
                rh.sort();
                phh.sort();
                assert_eq!(rh, phh, "{rust_url} #{round}: headers");
            }
        }
    };
    ping(1);
    wp_php(
        &site.db,
        "global $wpdb; foreach ( array( 22, 23, 24, 25 ) as $id ) { $wpdb->update( $wpdb->posts, array( 'ping_status' => 'open' ), array( 'ID' => $id ) ); }",
    );
    ping(2);
    let rows = wp_php(
        &site.db,
        "foreach ( array( 22, 23, 24, 25 ) as $id ) { foreach ( get_comments( array( 'post_id' => $id, 'status' => 'all', 'order' => 'ASC' ) ) as $c ) { echo $id % 2, '|', $c->comment_author, '|', $c->comment_author_url, '|', str_replace( \"\\n\", ' ', $c->comment_content ), '|', $c->comment_type, '|', $c->comment_approved, '|', $c->comment_agent, \"\\n\"; } }",
    );
    let lines: Vec<&str> = rows.lines().collect();
    // The front-controller pings are stored (one per post, the second ping is a duplicate);
    // the direct wp-trackback.php?p=N pings end with "I really need an ID" on both sides.
    assert_eq!(lines.len(), 2, "stored pings: {rows}");
    let strip = |l: &str| {
        l.split_once('|')
            .map(|(_, r)| r.to_string())
            .unwrap_or_default()
    };
    assert_eq!(strip(lines[0]), strip(lines[1]), "front-controller pings");
}

/// A theme that does not exist: anonymous visitors get the empty response of a missing
/// template, administrators (`switch_themes`) the theme-errors wp_die().
#[test]
fn missing_theme() {
    let v = Variant {
        theme: "nonexistent",
        ..TT5_PRETTY
    };
    let Some(site) = site("rf_test_frontend_notheme", v) else {
        return;
    };
    compare_all(
        &site,
        &["/", "/hello-world/", "/nonexistent/", "/robots.txt"],
        &ANON(),
    );
    let admin = site.login_cookies(1);
    compare_all(&site, &["/", "/hello-world/"], &admin);
}

/// Post previews with an autosave (`_show_post_preview()` / `_set_preview()` and the preview
/// filters for the post format and the featured image) for an administrator, with a valid
/// and an invalid preview nonce.
#[test]
fn tt5_autosave_previews() {
    let Some(site) = site("rf_test_frontend_preview", TT5_PRETTY) else {
        return;
    };
    wp_php(
        &site.db,
        "foreach ( array( 1, 48 ) as $id ) { $p = get_post( $id, ARRAY_A ); $p['post_title'] = 'Autosaved title ' . $id; $p['post_content'] = '<!-- wp:paragraph --><p>Autosaved content</p><!-- /wp:paragraph -->'; $p['post_excerpt'] = 'Autosaved excerpt'; _wp_put_post_revision( $p, true ); }",
    );
    let admin = site.login_cookies(1);
    let mut req = rf_core::Request::get("/");
    req.cookies = admin.clone();
    let c = rf_core::Ctx::new(site.app.clone(), req);
    rustfolio::bootstrap::bootstrap(&c, "index.php").expect("bootstrap");
    assert_eq!(c.current_user_id(), 1);
    let n1 = rf_auth::nonces::wp_create_nonce(&c, "post_preview_1");
    let n48 = rf_auth::nonces::wp_create_nonce(&c, "post_preview_48");
    for url in [
        format!("/hello-world/?preview_id=1&preview_nonce={n1}&preview=true"),
        format!("/?p=48&preview=true&preview_id=48&preview_nonce={n48}"),
        // (`post_format=` changes the `single-format-*` body class in PHP only: rf-models'
        // get_post_format() does not go through get_the_terms(); see functions.rs.)
        format!("/hello-world/?preview_id=1&preview_nonce={n1}&preview=true&_thumbnail_id=6"),
        format!("/?p=48&preview=true&preview_id=48&preview_nonce={n48}&post_format=standard"),
        format!("/hello-world/?preview_id=1&preview_nonce={n48}&preview=true"),
        // (An embed preview differs: rf-media's embed template reads the title / excerpt by
        // post ID instead of from the filtered global post.)
    ] {
        let (rs, _) = compare(&site, &url, &Req::get(&url).with_cookies(&admin));
        assert!(
            url.contains(&format!("preview_id=1&preview_nonce={n48}")) || rs.status == 200,
            "{url}: {}",
            rs.status
        );
    }
}
