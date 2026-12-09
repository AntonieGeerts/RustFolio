//! Differential tests: the RSS widget and `wp_widget_rss_output()` on fixed feeds served
//! through `pre_http_request` on both sides (PHP: SimplePie; Rust: the `fetch_feed`
//! fallback of [`rf_widgets::slots`]), no network.

mod common;
use common::*;
use rf_core::{Value, json};
use rf_widgets::widgets::rss;

const RSS2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/">
<channel>
<title>Example &amp; Co</title>
<link>https://example.com/</link>
<description>Just a feed</description>
<item>
<title>First &amp; foremost</title>
<link>https://example.com/first?a=1&amp;b=2</link>
<pubDate>Tue, 03 Mar 2026 10:00:00 +0000</pubDate>
<dc:creator>Alice</dc:creator>
<description><![CDATA[<p>Hello <b>world</b>, this is the first item.</p>]]></description>
</item>
<item>
<title>Second</title>
<link>https://example.com/second</link>
<pubDate>Wed, 04 Mar 2026 11:30:00 +0000</pubDate>
<description>Plain text summary with &lt;i&gt;escaped&lt;/i&gt; markup and quite a few words to trim maybe.</description>
</item>
<item>
<title></title>
<link>https://example.com/third</link>
<description>No title here</description>
</item>
</channel>
</rss>"#;

const ATOM: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
<title>Atom Feed</title>
<link href="https://atom.example.org/"/>
<updated>2026-01-01T00:00:00Z</updated>
<entry>
<title>Atom entry</title>
<link href="https://atom.example.org/e1"/>
<updated>2026-01-02T08:00:00Z</updated>
<author><name>Bob</name></author>
<summary>Atom summary</summary>
</entry>
</feed>"#;

fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn feeds() -> Vec<(&'static str, &'static str)> {
    vec![("https://example.com/rss2.xml", RSS2), ("https://example.com/atom.xml", ATOM), ("https://example.com/broken.xml", "<html>not a feed")]
}

/// Both sides answer feed URLs through `pre_http_request` (no network).
fn php_prelude() -> String {
    let mut map = String::from("$GLOBALS['rf_feeds'] = array(");
    for (url, xml) in feeds() {
        map.push_str(&format!("{} => {},", php_str(url), php_str(xml)));
    }
    map.push_str(");");
    map + " add_filter( 'pre_http_request', function( $pre, $args, $url ) { if ( isset( $GLOBALS['rf_feeds'][ $url ] ) ) { return array( 'headers' => array( 'content-type' => 'application/xml' ), 'body' => $GLOBALS['rf_feeds'][ $url ], 'response' => array( 'code' => 200, 'message' => 'OK' ), 'cookies' => array(), 'filename' => null ); } return $pre; }, 10, 3 );"
}

fn rust_prelude(ctx: &rf_core::Ctx) {
    rf_core::hooks::add_filter(ctx, "pre_http_request", "test_feeds", 10, |_ctx, pre, args| {
        let url = args.get(1).map(rf_core::php::to_php_string).unwrap_or_default();
        match feeds().into_iter().find(|(u, _)| *u == url) {
            Some((_, xml)) => json!({"headers": {"content-type": "application/xml"}, "body": xml, "response": {"code": 200, "message": "OK"}, "cookies": [], "filename": null}),
            None => pre,
        }
    });
}

#[test]
fn rss_widget() {
    let db = "rf_test_widgets_rss";
    let Some((app, _)) = app_seeded(db, "") else { return };
    let variants: Vec<(&str, Value)> = vec![
        ("array()", json!({})),
        ("array( 'show_summary' => 1, 'show_author' => 1, 'show_date' => 1, 'title' => 'Mine' )", json!({"show_summary": 1, "show_author": 1, "show_date": 1, "title": "Mine"})),
        ("array( 'items' => 1, 'show_date' => 1 )", json!({"items": 1, "show_date": 1})),
        ("array( 'items' => 30, 'show_summary' => 1 )", json!({"items": 30, "show_summary": 1})),
    ];
    let mut cases: Vec<Case> = vec![];
    for (url, _) in feeds() {
        for (p, r) in &variants {
            let mut inst = r.clone();
            inst["url"] = json!(url);
            cases.push(case(&format!("the_widget( 'WP_Widget_RSS', array_merge( {p}, array( 'url' => {} ) ) );", php_str(url)), move |ctx| {
                rf_widgets::api::the_widget(ctx, "WP_Widget_RSS", &inst, &json!({}));
            }));
            let r2 = r.clone();
            cases.push(case(&format!("wp_widget_rss_output( {}, {p} );", php_str(url)), move |ctx| {
                let feed = rf_widgets::slots::fetch_feed(ctx, url);
                rss::wp_widget_rss_output(ctx, &feed, &r2);
            }));
        }
    }
    let prelude = php_prelude();
    compare("rss widget (anonymous)", &app, db, "/", 0, false, &prelude, rust_prelude, &cases);
    // Admins also see fetch errors; the libxml detail of SimplePie's invalid-XML message is
    // not reproduced, so the broken feed is only compared anonymously.
    let admin_cases: Vec<Case> = cases.into_iter().filter(|(php, _)| !php.contains("broken.xml")).collect();
    compare("rss widget (admin)", &app, db, "/", 1, false, &prelude, rust_prelude, &admin_cases);
}
