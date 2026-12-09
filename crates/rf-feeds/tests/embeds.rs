//! Embed pages (theme-compat embed template, `embed_head` order with `wp_robots`) and the
//! oEmbed endpoints, including the proxy served through the `RestBridges::oembed_proxy`
//! slot this crate fills.

mod common;

use common::*;

#[test]
fn embed_pages() {
    let name = "rf_test_embeds_pages";
    let Some((php, app)) = pair(name, SEED) else {
        return;
    };
    for path in [
        "/?p=1&embed=true",
        "/?p=5&embed=true",
        "/?p=6&embed=true",
        "/?p=8&embed=true",
        "/?page_id=2&embed=true",
        "/?page_id=9&embed=true",
    ] {
        let (p, _) = compare(&php, &app, &Req::get(path));
        assert_eq!(p.status, 200, "{path}");
        assert!(p.body.contains("<meta name='robots' content='noindex, follow, max-image-preview:large' />\n<link rel=\"canonical\""), "{path}: robots meta");
    }
    // Missing post (embed 404 content) and a private post (anonymous, then as admin).
    for path in ["/?p=999&embed=true", "/?p=7&embed=true"] {
        compare(&php, &app, &Req::get(path));
    }
    let (php_cookie, _) = admin_login(&format!("{name}_php"));
    let (rs_cookie, _) = admin_login(&format!("{name}_rs"));
    for path in ["/?p=7&embed=true", "/?p=5&embed=true"] {
        let (pr, rr) = (
            Req::get(path).with_header("Cookie", &php_cookie),
            Req::get(path).with_header("Cookie", &rs_cookie),
        );
        compare_reqs(&php, &app, &pr, &rr);
    }
    pretty_permalinks(name);
    for path in [
        "/hello-world/embed/",
        "/second-quoted-post/embed/",
        "/sample-page/embed/",
    ] {
        let (p, _) = compare(&php, &app, &Req::get(path));
        assert_eq!(p.status, 200, "{path}");
    }
}

#[test]
fn oembed_endpoints() {
    let name = "rf_test_embeds_oembed";
    let Some((php, app)) = pair(name, SEED) else {
        return;
    };
    for path in [
        "/?rest_route=/oembed/1.0/embed&url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D1",
        "/?rest_route=/oembed/1.0/embed&url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D5&maxwidth=400",
        "/?rest_route=/oembed/1.0/embed&url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D999",
        // Unauthenticated proxy: rest_forbidden.
        "/?rest_route=/oembed/1.0/proxy&url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D1",
    ] {
        compare(&php, &app, &Req::get(path));
    }

    // Known deviation outside rf-feeds (rf-rest `oembed_create_xml`): SimpleXML writes
    // non-ASCII characters of a document without encoding declaration as hex character
    // references (`&#x201C;`) and re-escapes decoded `&#038;` as `&amp;`; RustFolio keeps
    // `&#8220;` / `&#038;`. Only status and Content-Type are compared for XML.
    let path =
        "/?rest_route=/oembed/1.0/embed&url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D5&format=xml";
    let (p, x) = (
        php.request(&Req::get(path)),
        rust_request(&app, &Req::get(path)),
    );
    assert_eq!(
        (p.status, p.header("content-type")),
        (x.status, x.header("content-type")),
        "{path}"
    );

    // The proxy as an administrator: each side gets a session, cookie and REST nonce from
    // its own database (same salts on both sides).
    let (php_cookie, php_nonce) = admin_login(&format!("{name}_php"));
    let (rs_cookie, rs_nonce) = admin_login(&format!("{name}_rs"));
    for (i, query) in [
        // A local post: get_oembed_response_data_for_url().
        "url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D1",
        "url=http%3A%2F%2F127.0.0.1%3A8081%2F%3Fp%3D5&maxwidth=320&maxheight=200",
        // No oEmbed provider, external HTTP blocked: the video embed handler (+ scripts).
        "url=https%3A%2F%2Fexample.com%2Fclip.mp4",
        "url=https%3A%2F%2Fexample.com%2Fsound.mp3&maxwidth=300",
        // Nothing handles it: oembed_invalid_url (404).
        "url=https%3A%2F%2Funknown.example%2Fpage",
    ]
    .iter()
    .enumerate()
    {
        let path = |nonce: &str| format!("/?rest_route=/oembed/1.0/proxy&{query}&_wpnonce={nonce}");
        let p = php.request(&Req::get(&path(&php_nonce)).with_header("Cookie", &php_cookie));
        let x = rust_request(
            &app,
            &Req::get(&path(&rs_nonce)).with_header("Cookie", &rs_cookie),
        );
        let what = format!("proxy #{i} {query}");
        assert_eq!(
            p.status, x.status,
            "{what}: status\n--- php\n{:.500}\n--- rust\n{:.500}",
            p.body, x.body
        );
        assert_same(&what, &p.body, &x.body);
        assert!(
            i == 4 || p.status == 200,
            "{what}: reference status {} {:.300}",
            p.status,
            p.body
        );
    }
}
