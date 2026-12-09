//! Every feed type against the reference WordPress, with plain and pretty permalinks:
//! body (byte for byte), status, Content-Type, Last-Modified, ETag, and 304 handling.

mod common;

use common::*;

const PLAIN: &[&str] = &[
    "/?feed=rss2",
    "/?feed=atom",
    "/?feed=rdf",
    "/?feed=rss",
    "/?feed=feed",
    "/?feed=comments-rss2",
    "/?feed=comments-atom",
    "/?feed=rss2&withcomments=1",
    "/?p=1&feed=rss2",
    "/?p=1&feed=atom",
    "/?p=5&feed=rss2",
    "/?p=5&feed=atom",
    "/?p=6&feed=rss2",
    "/?page_id=2&feed=rss2",
    "/?cat=1&feed=rss2",
    "/?category_name=news&feed=atom",
    "/?cat=4&feed=rdf",
    "/?tag=foo&feed=rss2",
    "/?tag=foo&feed=atom",
    "/?author=1&feed=rss2",
    "/?author=2&feed=atom",
    "/?s=post&feed=rss2",
    "/?s=post&feed=atom",
    "/?s=comment&feed=comments-rss2",
    "/?s=nothing-matches&feed=rss2",
    "/?m=2024&feed=rss2",
    "/?post_type=page&feed=rss2",
    "/?feed=rss2&paged=2",
];

/// The reference answered with a feed (or a canonical redirect), so the comparison is
/// meaningful.
#[track_caller]
fn assert_feed(path: &str, p: &Res) {
    let ok = (matches!(p.status, 200 | 404) && p.body.starts_with("<?xml")) || p.status == 301;
    assert!(
        ok,
        "{path}: unexpected reference response {} {:.300}",
        p.status, p.body
    );
}

#[test]
fn plain_permalink_feeds() {
    let Some((php, app)) = pair("rf_test_feeds_plain", SEED) else {
        return;
    };
    for path in PLAIN {
        let (p, _) = compare(&php, &app, &Req::get(path));
        assert_feed(path, &p);
        // Follow canonical redirects (e.g. `?p=1&feed=rss2` → `?feed=rss2&p=1`).
        if p.status == 301 {
            let target = p
                .header("location")
                .unwrap()
                .replacen(&format!("http://{HOST}"), "", 1);
            let (p, _) = compare(&php, &app, &Req::get(&target));
            assert_feed(&target, &p);
        }
    }
    // Unknown feed: wp_die() 404.
    let p = php.request(&Req::get("/?feed=nope"));
    let x = rust_request(&app, &Req::get("/?feed=nope"));
    assert_eq!((p.status, x.status), (404, 404));
    assert_same("/?feed=nope", &p.body, &x.body);
}

#[test]
fn feed_options_and_conditional_get() {
    let name = "rf_test_feeds_opts";
    let Some((php, app)) = pair(name, SEED) else {
        return;
    };
    // Excerpt-only feeds, fewer items, a site icon-less blog description with entities.
    on_both(
        name,
        "update_option( 'rss_use_excerpt', 1 ); update_option( 'posts_per_rss', 2 ); \
         update_option( 'blogdescription', 'Tag & <line> \"q\"' ); update_option( 'blogname', 'Blog & Co' ); echo 'ok';",
    );
    for path in [
        "/?feed=rss2",
        "/?feed=atom",
        "/?feed=rdf",
        "/?feed=rss",
        "/?feed=comments-rss2",
        "/?feed=comments-atom",
        "/?p=5&feed=rss2",
    ] {
        compare(&php, &app, &Req::get(path));
    }
    // 304 Not Modified (If-None-Match + If-Modified-Since, then each alone).
    let first = php.request(&Req::get("/?feed=rss2"));
    let etag = first.header("etag").expect("etag").to_string();
    let lm = first
        .header("last-modified")
        .expect("last-modified")
        .to_string();
    for r in [
        Req::get("/?feed=rss2")
            .with_header("If-None-Match", &etag)
            .with_header("If-Modified-Since", &lm),
        Req::get("/?feed=rss2").with_header("If-None-Match", &etag),
        Req::get("/?feed=rss2").with_header("If-Modified-Since", &lm),
        Req::get("/?feed=rss2").with_header("If-None-Match", "\"other\""),
    ] {
        let p = php.request(&r);
        let x = rust_request(&app, &r);
        assert_eq!(p.status, x.status, "{:?}", r.headers);
        if p.status == 304 {
            assert!(x.body.is_empty(), "304 with a body");
        } else {
            assert_same("conditional GET", &p.body, &x.body);
        }
    }
}

#[test]
fn pretty_permalink_feeds() {
    let name = "rf_test_feeds_pretty";
    let Some((php, app)) = pair(name, SEED) else {
        return;
    };
    pretty_permalinks(name);
    for path in [
        "/feed/",
        "/feed/atom/",
        "/feed/rdf/",
        "/feed/rss/",
        "/comments/feed/",
        "/comments/feed/atom/",
        "/hello-world/feed/",
        "/hello-world/feed/atom/",
        "/second-quoted-post/feed/",
        "/category/uncategorized/feed/",
        "/category/news/feed/atom/",
        "/category/news/sub/feed/",
        "/tag/foo/feed/",
        "/author/admin/feed/",
        "/author/editor1/feed/atom/",
        "/search/post/feed/rss2/",
        "/2024/feed/",
        "/sample-page/feed/",
        "/feed/?paged=2",
        "/?feed=rss2",
    ] {
        let (p, _) = compare(&php, &app, &Req::get(path));
        assert_feed(path, &p);
    }
}
