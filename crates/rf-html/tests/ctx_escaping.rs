//! `set_attribute_ctx()` / `esc_url_ctx()` / `wp_kses_uri_attributes_ctx()`: the filters
//! WordPress applies inside `WP_HTML_Tag_Processor::set_attribute()` (`clean_url`,
//! `wp_kses_uri_attributes`) and in `esc_html()` / `esc_attr()`. Expected output from
//! wp-php; skipped when the oracle is unavailable.

use rf_core::{AppBuilder, Config, Ctx, Request, json};
use rf_html::esc::{esc_attr_ctx, esc_html_ctx, esc_url_ctx, set_url_escaper_ctx, wp_kses_uri_attributes_ctx};
use rf_html::{HtmlProcessor, TagProcessor};

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

fn wp_php(code: &str) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        return None;
    }
    let out = std::process::Command::new(WP_PHP).arg(code).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

const HTML: &str = "<a class=x><img><div>";

const PHP_FILTERS: &str = "add_filter('clean_url', function($u, $o, $c) { return $u . '#c'; }, 10, 3); add_filter('wp_kses_uri_attributes', function($a) { $a[] = 'data-src'; return $a; }); add_filter('esc_html', function($s, $t) { return '[' . $s . ']'; }, 10, 2); add_filter('attribute_escape', function($s, $t) { return '{' . $s . '}'; }, 10, 2);";

fn php_case() -> String {
    format!(
        "{PHP_FILTERS} $p = new WP_HTML_Tag_Processor('{HTML}'); $p->next_tag(); var_export($p->set_attribute('href', 'javascript:alert(1)')); $p->set_attribute('title', 'a\"b<'); $p->next_tag(); $p->set_attribute('data-src', 'http://x/a b'); $p->set_attribute('src', 'http://x/?a=1&b=2'); $p->set_attribute('data-x', 'http://y/'); $p->next_tag(); $p->set_attribute('cite', 'example.com/q'); echo \"\\n\", $p->get_updated_html(), \"\\n\", esc_url('http://x/?a=1&b=2'), \"\\n\", esc_html('a<b'), \"\\n\", esc_attr('a\"b'), \"\\n\", json_encode(wp_kses_uri_attributes());"
    )
}

fn add_rust_filters(ctx: &Ctx) {
    rf_core::hooks::add_filter(ctx, "clean_url", "t", 10, |_, v, _| json!(format!("{}#c", v.as_str().unwrap())));
    rf_core::hooks::add_filter(ctx, "wp_kses_uri_attributes", "t", 10, |_, mut v, _| {
        v.as_array_mut().unwrap().push(json!("data-src"));
        v
    });
    rf_core::hooks::add_filter(ctx, "esc_html", "t", 10, |_, v, _| json!(format!("[{}]", v.as_str().unwrap())));
    rf_core::hooks::add_filter(ctx, "attribute_escape", "t", 10, |_, v, _| json!(format!("{{{}}}", v.as_str().unwrap())));
}

fn run_rust(ctx: &Ctx) -> String {
    let mut p = TagProcessor::new(HTML);
    p.next_tag(());
    let ok = p.set_attribute_ctx(ctx, "href", "javascript:alert(1)");
    p.set_attribute_ctx(ctx, "title", "a\"b<");
    p.next_tag(());
    p.set_attribute_ctx(ctx, "data-src", "http://x/a b");
    p.set_attribute_ctx(ctx, "src", "http://x/?a=1&b=2");
    p.set_attribute_ctx(ctx, "data-x", "http://y/");
    p.next_tag(());
    p.set_attribute_ctx(ctx, "cite", "example.com/q");
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        if ok { "true" } else { "false" },
        p.get_updated_html(),
        esc_url_ctx(ctx, "http://x/?a=1&b=2"),
        esc_html_ctx(ctx, "a<b"),
        esc_attr_ctx(ctx, "a\"b"),
        serde_json::to_string(&wp_kses_uri_attributes_ctx(ctx)).unwrap()
    )
}

#[test]
fn set_attribute_ctx_applies_filters_like_php() {
    let Some(php) = wp_php(&php_case()) else {
        eprintln!("wp-php unavailable; skipping");
        return;
    };
    // Fallback path (no escaper installed): context-free esc_url + clean_url.
    let ctx = Ctx::new(rf_core::testing::offline_app(), Request::get("/"));
    add_rust_filters(&ctx);
    assert_eq!(run_rust(&ctx), php);

    // Installed app escaper: used for URI attributes and esc_url_ctx().
    let mut b = AppBuilder::new(Config::parse_wp_config("$table_prefix = 'wp_';", rf_core::testing::web_root()), None);
    set_url_escaper_ctx(&mut b, |ctx, url| {
        let e = rf_html::esc::esc_url(url);
        if e.is_empty() { e } else { rf_core::hooks::apply_filters_str(ctx, "clean_url", e, &[]) }
    });
    let ctx = Ctx::new(b.build(), Request::get("/"));
    add_rust_filters(&ctx);
    assert_eq!(run_rust(&ctx), php);

    // Without filters, set_attribute_ctx() == set_attribute().
    let ctx = Ctx::new(rf_core::testing::offline_app(), Request::get("/"));
    let mut a = HtmlProcessor::create_fragment("<a href=x>").unwrap();
    let mut c = HtmlProcessor::create_fragment("<a href=x>").unwrap();
    a.next_tag(());
    c.next_tag(());
    a.set_attribute("href", "http://x/?a=1&b=2");
    c.set_attribute_ctx(&ctx, "href", "http://x/?a=1&b=2");
    assert_eq!(a.get_updated_html(), c.get_updated_html());
}
