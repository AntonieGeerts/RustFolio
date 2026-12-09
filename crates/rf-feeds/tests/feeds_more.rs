//! Edge cases of the feeds against the reference WordPress: sticky posts, closed comments,
//! empty titles / content, shortcodes and scripts in content, `<!--nextpage-->`, a custom
//! `<!--more-->` text, author / comment author URLs, anonymous comment authors, a site icon
//! (`atom_site_icon` / `rss2_site_icon`), an XHTML `html_type`, an administrator's view
//! (private posts and their comments), another theme (Twenty Twenty-Four) and odd search
//! queries. Bodies are compared byte for byte, unmodified.

mod common;

use common::*;

fn seed() -> String {
    format!(
        "{}\n{}",
        SEED.trim().trim_end_matches("echo 'ok';"),
        SEED_EXTRA
    )
}

const PATHS: &[&str] = &[
    "/?feed=rss2",
    "/?feed=atom",
    "/?feed=rdf",
    "/?feed=rss",
    "/?feed=comments-rss2",
    "/?feed=comments-atom",
    "/?feed=rss2&paged=2",
    "/?feed=atom&paged=2",
    "/?feed=comments-rss2&paged=2",
    // Single post comment feeds: closed comments + an anonymous comment, a sticky post, a
    // paginated post, a protected post (comments hidden behind the password form).
    "/?p=11&feed=rss2",
    "/?p=11&feed=atom",
    "/?p=10&feed=atom",
    "/?p=13&feed=rss2",
    "/?p=12&feed=rss2",
    "/?attachment_id=15&feed=rss2",
    "/?p=6&feed=atom",
    "/?p=6&feed=rss2",
    // Archives.
    "/?m=202406&feed=atom",
    "/?year=2024&monthnum=3&feed=rdf",
    "/?author_name=editor1&feed=atom",
    "/?tag=foo&feed=rdf",
    "/?tag=unicode-tag&feed=atom",
    "/?cat=999&feed=rss2",
    "/?post_type=post&feed=atom",
    // Search feeds with characters that need escaping.
    "/?s=%22quote%22+%26+%3Cb%3E&feed=rss2",
    "/?s=%22quote%22+%26+%3Cb%3E&feed=comments-atom",
    "/?s=%22quote%22+%26+%3Cb%3E&feed=comments-rss2",
    "/?s=text&feed=atom",
];

#[track_caller]
fn compare_follow(php: &PhpServer, app: &std::sync::Arc<rf_core::App>, r: &Req) {
    let (p, _) = compare(php, app, r);
    // A redirect to an attachment's file URL is not followed: the test router sends missing
    // files to index.php like Apache with pretty-permalink rules, which plain permalinks
    // do not have.
    if p.status == 301 && !p.header("location").unwrap_or("").contains("/wp-content/") {
        let target = p
            .header("location")
            .unwrap()
            .replacen(&format!("http://{HOST}"), "", 1);
        let mut t = Req::get(&target);
        t.headers = r.headers.clone();
        compare(php, app, &t);
    }
}

#[test]
fn feed_edge_cases() {
    let name = "rf_test_feeds_edge";
    let Some((php, app)) = pair(name, &seed()) else {
        return;
    };
    // Every path once anonymously.
    for path in PATHS {
        compare_follow(&php, &app, &Req::get(path));
    }
    // A site icon and an XHTML html_type change the channel head and every item.
    on_both(
        name,
        "update_option( 'site_icon', get_page_by_path( 'icon', OBJECT, 'attachment' )->ID ); \
         update_option( 'html_type', 'application/xhtml+xml' ); echo 'ok';",
    );
    for path in [
        "/?feed=rss2",
        "/?feed=atom",
        "/?feed=rdf",
        "/?feed=rss",
        "/?feed=comments-rss2",
        "/?feed=comments-atom",
        "/?p=5&feed=atom",
    ] {
        compare_follow(&php, &app, &Req::get(path));
    }
    // The reference really took the branches compared above.
    let body = |path: &str| php.request(&Req::get(path)).body;
    assert!(body("/?feed=rss2").contains(
        "<image>\n\t<url>http://127.0.0.1:8081/wp-content/uploads/2024/01/icon-32x32.png</url>"
    ));
    assert!(
        body("/?feed=atom").contains(
            "<icon>http://127.0.0.1:8081/wp-content/uploads/2024/01/icon-32x32.png</icon>"
        )
    );
    assert!(body("/?feed=atom").contains("<title type=\"xhtml\">"));
    assert!(body("/?feed=atom").contains("<uri>https://ed.example/a?b=1&"));
    assert!(body("/?feed=rss2&p=11").contains("By: Anonymous"));
}

#[test]
fn feeds_logged_in_admin() {
    let name = "rf_test_feeds_admin";
    let Some((php, app)) = pair(name, &seed()) else {
        return;
    };
    let (php_cookie, _) = admin_login(&format!("{name}_php"));
    let (rs_cookie, _) = admin_login(&format!("{name}_rs"));
    for path in [
        "/?feed=rss2",
        "/?feed=atom",
        "/?feed=comments-rss2",
        "/?feed=comments-atom",
        "/?p=7&feed=rss2",
        "/?p=6&feed=rss2",
        "/?author=1&feed=rdf",
    ] {
        let (pr, rr) = (
            Req::get(path).with_header("Cookie", &php_cookie),
            Req::get(path).with_header("Cookie", &rs_cookie),
        );
        let (p, _) = compare_reqs(&php, &app, &pr, &rr);
        if p.status == 301 {
            let target = p
                .header("location")
                .unwrap()
                .replacen(&format!("http://{HOST}"), "", 1);
            let (pr, rr) = (
                Req::get(&target).with_header("Cookie", &php_cookie),
                Req::get(&target).with_header("Cookie", &rs_cookie),
            );
            compare_reqs(&php, &app, &pr, &rr);
        }
    }
    let p = php.request(&Req::get("/?feed=rss2").with_header("Cookie", &php_cookie));
    assert!(
        p.body.contains("<title>Private: Private one</title>"),
        "admin sees private posts"
    );
    // Unknown feed: wp_die() 404 (XML handler). Status and body only: PHP's
    // `_xml_wp_die_handler()` → `nocache_headers()` also removes the `Last-Modified` header
    // `WP::send_headers()` already sent; RustFolio keeps it (rf-auth, see the crate report).
    let (pr, rr) = (
        Req::get("/?feed=nope").with_header("Cookie", &php_cookie),
        Req::get("/?feed=nope").with_header("Cookie", &rs_cookie),
    );
    let (p, x) = (php.request(&pr), rust_request(&app, &rr));
    assert_eq!((p.status, x.status), (404, 404));
    assert_same("admin /?feed=nope", &p.body, &x.body);
}

#[test]
fn feeds_other_theme_and_pretty() {
    let name = "rf_test_feeds_theme";
    let Some((php, app)) = pair(name, &seed()) else {
        return;
    };
    on_both(
        name,
        "switch_theme( 'twentytwentyfour' ); update_option( 'posts_per_rss', 3 ); echo 'ok';",
    );
    pretty_permalinks(name);
    for path in [
        "/feed/",
        "/feed/atom/",
        "/comments/feed/",
        "/comments/feed/atom/",
        "/feed/?paged=2",
        "/closed-comments/feed/",
        "/paged-post/feed/atom/",
        "/author/editor1/feed/rdf/",
        "/tag/foo/feed/rss/",
        "/search/%22quote%22/feed/atom/",
        "/2024/06/feed/",
        "/category/news/sub/feed/atom/",
        // Old-style feed URLs (canonical redirects).
        "/?feed=rss2",
        "/?p=5&feed=atom",
        "/wp-rss2.php",
        "/wp-atom.php",
        "/wp-commentsrss2.php",
        "/wp-feed.php",
        "/wp-rdf.php",
        "/wp-rss.php",
    ] {
        compare_follow(&php, &app, &Req::get(path));
    }
}
