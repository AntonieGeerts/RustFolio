//! Sitemaps against the reference WordPress: index, every provider page, both XSL
//! stylesheets, 404s, `wp_sitemaps_get_max_urls` paging, robots.txt, plain and pretty
//! permalinks.

mod common;

use common::*;

fn assert_xml(path: &str, p: &Res) {
    assert_eq!(p.status, 200, "{path}: reference status");
    assert!(
        p.body.starts_with("<?xml"),
        "{path}: reference body {:.300}",
        p.body
    );
}

#[test]
fn plain_permalink_sitemaps() {
    let Some((php, app)) = pair("rf_test_sitemaps_plain", SEED) else {
        return;
    };
    for path in [
        "/?sitemap=index",
        "/?sitemap=posts&sitemap-subtype=post&paged=1",
        "/?sitemap=posts&sitemap-subtype=page&paged=1",
        "/?sitemap=posts&sitemap-subtype=post",
        "/?sitemap=taxonomies&sitemap-subtype=category&paged=1",
        "/?sitemap=taxonomies&sitemap-subtype=post_tag&paged=1",
        "/?sitemap=users&paged=1",
        "/?sitemap-stylesheet=sitemap",
        "/?sitemap-stylesheet=index",
    ] {
        let (p, _) = compare(&php, &app, &Req::get(path));
        assert_xml(path, &p);
    }
    // 404s (the theme's 404 page follows on both sides; compare the status only).
    for path in [
        "/?sitemap=nope",
        "/?sitemap=posts&sitemap-subtype=nope",
        "/?sitemap=posts&sitemap-subtype=post&paged=9",
        "/?sitemap-stylesheet=nope",
        "/?sitemap=users&paged=2",
    ] {
        let p = php.request(&Req::get(path));
        let x = rust_request(&app, &Req::get(path));
        assert_eq!((p.status, x.status), (404, 404), "{path}");
    }
    // robots.txt sitemap line.
    compare(&php, &app, &Req::get("/?robots=1"));
}

#[test]
fn pretty_permalink_sitemaps() {
    let name = "rf_test_sitemaps_pretty";
    let Some((php, app)) = pair(name, SEED) else {
        return;
    };
    pretty_permalinks(name);
    for path in [
        "/wp-sitemap.xml",
        "/wp-sitemap-posts-post-1.xml",
        "/wp-sitemap-posts-page-1.xml",
        "/wp-sitemap-taxonomies-category-1.xml",
        "/wp-sitemap-taxonomies-post_tag-1.xml",
        "/wp-sitemap-users-1.xml",
        "/wp-sitemap.xsl",
        "/wp-sitemap-index.xsl",
    ] {
        let (p, _) = compare(&php, &app, &Req::get(path));
        assert_xml(path, &p);
    }
    // Canonical redirect of the query form to the pretty URL.
    let (p, _) = compare(
        &php,
        &app,
        &Req::get("/?sitemap=posts&sitemap-subtype=post&paged=1"),
    );
    assert_eq!(p.status, 301);
    for path in ["/wp-sitemap-nope-1.xml", "/wp-sitemap-posts-post-5.xml"] {
        let p = php.request(&Req::get(path));
        let x = rust_request(&app, &Req::get(path));
        assert_eq!((p.status, x.status), (404, 404), "{path}");
    }
}

/// `wp_sitemaps_get_max_urls()` paging (the `wp_sitemaps_max_urls` filter lowered to 2 on
/// both sides through the `X-RF-Max-Urls` test header) and `blog_public = 0` (sitemaps
/// disabled: 404, no robots line).
#[test]
fn sitemaps_paging_and_disabled() {
    let name = "rf_test_sitemaps_paging";
    let Some((php, app)) = pair(name, SEED) else {
        return;
    };
    let small = |path: &str| Req::get(path).with_header("X-RF-Max-Urls", "2");
    for path in [
        "/?sitemap=index",
        "/?sitemap=posts&sitemap-subtype=post&paged=1",
        "/?sitemap=posts&sitemap-subtype=post&paged=2",
        "/?sitemap=taxonomies&sitemap-subtype=category&paged=2",
        "/?sitemap=taxonomies&sitemap-subtype=post_tag&paged=1",
    ] {
        let (p, _) = compare(&php, &app, &small(path));
        assert_xml(path, &p);
    }
    for path in [
        "/?sitemap=posts&sitemap-subtype=post&paged=3",
        "/?sitemap=users&paged=2",
    ] {
        let p = php.request(&small(path));
        let x = rust_request(&app, &small(path));
        assert_eq!((p.status, x.status), (404, 404), "{path}");
    }
    on_both(name, "update_option( 'blog_public', '0' ); echo 'ok';");
    for path in ["/?sitemap=index", "/?sitemap-stylesheet=index"] {
        let p = php.request(&Req::get(path));
        let x = rust_request(&app, &Req::get(path));
        assert_eq!((p.status, x.status), (404, 404), "{path}");
    }
    compare(&php, &app, &Req::get("/?robots=1"));
}
