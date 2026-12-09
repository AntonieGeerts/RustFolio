//! Sitemap edge cases against the reference WordPress: odd query variables (missing or
//! unknown subtypes, `paged=0`, markup in the sitemap name, stylesheet + sitemap together),
//! a static front page (no home entry in the pages sitemap), post formats (an extra
//! taxonomy sitemap), protected and sticky posts, another theme, and a logged-in
//! administrator.

mod common;

use common::*;

fn seed() -> String {
    format!(
        "{}\n{}",
        SEED.trim().trim_end_matches("echo 'ok';"),
        SEED_EXTRA
    )
}

#[test]
fn sitemap_query_edge_cases() {
    let name = "rf_test_sitemaps_edge";
    let Some((php, app)) = pair(name, &seed()) else {
        return;
    };
    for path in [
        "/?sitemap=index",
        "/?sitemap=index&paged=2",
        "/?sitemap=users&paged=0",
        "/?sitemap=users&sitemap-subtype=foo",
        "/?sitemap=posts&sitemap-subtype=page",
        "/?sitemap-stylesheet=sitemap&sitemap=index",
        "/?sitemap-stylesheet=index&sitemap=posts",
        "/?sitemap=posts&sitemap-subtype=post&paged=1&foo=bar",
    ] {
        compare(&php, &app, &Req::get(path));
    }
    // 404s (theme 404 page; status only).
    for path in [
        "/?sitemap=posts",
        "/?sitemap=taxonomies",
        "/?sitemap=%3Cb%3E",
        "/?sitemap=0",
        "/?sitemap-stylesheet=0",
        "/?sitemap=taxonomies&sitemap-subtype=post_format",
        "/?sitemap=posts&sitemap-subtype=attachment",
        "/?sitemap=posts&sitemap-subtype=wp_navigation",
    ] {
        let p = php.request(&Req::get(path));
        let x = rust_request(&app, &Req::get(path));
        assert_eq!(p.status, x.status, "{path}");
    }
    // A post format makes the post_format taxonomy sitemap non-empty; a static front page
    // removes the home entry from the pages sitemap.
    on_both(
        name,
        "set_post_format( 5, 'aside' ); set_post_format( 8, 'quote' ); \
         update_option( 'show_on_front', 'page' ); update_option( 'page_on_front', 2 ); echo 'ok';",
    );
    for path in [
        "/?sitemap=index",
        "/?sitemap=taxonomies&sitemap-subtype=post_format&paged=1",
        "/?sitemap=posts&sitemap-subtype=page&paged=1",
        "/?sitemap=posts&sitemap-subtype=post&paged=1",
    ] {
        compare(&php, &app, &Req::get(path));
    }
}

#[test]
fn sitemaps_admin_and_other_theme() {
    let name = "rf_test_sitemaps_admin";
    let Some((php, app)) = pair(name, &seed()) else {
        return;
    };
    on_both(name, "switch_theme( 'twentytwentythree' ); echo 'ok';");
    pretty_permalinks(name);
    let (php_cookie, _) = admin_login(&format!("{name}_php"));
    let (rs_cookie, _) = admin_login(&format!("{name}_rs"));
    for path in [
        "/wp-sitemap.xml",
        "/wp-sitemap-posts-post-1.xml",
        "/wp-sitemap-posts-page-1.xml",
        "/wp-sitemap-users-1.xml",
        "/wp-sitemap-taxonomies-category-1.xml",
        "/wp-sitemap.xsl",
        "/?sitemap=index",
        "/robots.txt",
    ] {
        compare(&php, &app, &Req::get(path));
        let (pr, rr) = (
            Req::get(path).with_header("Cookie", &php_cookie),
            Req::get(path).with_header("Cookie", &rs_cookie),
        );
        compare_reqs(&php, &app, &pr, &rr);
    }
}
