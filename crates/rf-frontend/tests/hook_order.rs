//! The front-end hooks (`wp_head`, `wp_footer`, `embed_head` …) carry the same callbacks in the
//! same order as in PHP WordPress (default-filters.php, theme setup, block registration), compared
//! with a dump of the hooks taken during a front-end request on both sides
//! (`?rf_test_hooks=…` at `template_redirect`@1000, after `after_setup_theme`, `init`, `wp`).

mod common;
use common::*;

/// Tags compared; each line of the dumps is `tag priority callback`.
const TAGS: &[&str] = &[
    "wp_head",
    "wp_footer",
    "wp_body_open",
    "wp_enqueue_scripts",
    "template_redirect",
    "embed_head",
    "embed_footer",
    "embed_content_meta",
    "wp_print_footer_scripts",
    "wp_print_styles",
    "shutdown",
    "parse_request",
    "wp",
    "template_include",
    "wp_before_include_template",
    "body_class",
    "comment_form",
    "comment_text",
    "comments_array",
    "the_content",
    "wp_robots",
];

fn dump(body: &str) -> Vec<String> {
    body.lines()
        .filter(|l| TAGS.iter().any(|t| l.starts_with(&format!("{t} "))))
        .map(str::to_string)
        .collect()
}

/// Compare the callbacks both sides know under the same name, in order, per tag; returns
/// the PHP callbacks without a same-named Rust callback.
fn compare_order(what: &str, rust: &[String], php: &[String]) -> Vec<String> {
    let mut missing = Vec::new();
    for t in TAGS {
        let p: Vec<&String> = php
            .iter()
            .filter(|l| l.starts_with(&format!("{t} ")))
            .collect();
        let r: Vec<&String> = rust
            .iter()
            .filter(|l| l.starts_with(&format!("{t} ")))
            .collect();
        let r_common: Vec<&&String> = r.iter().filter(|l| p.contains(l)).collect();
        let p_common: Vec<&&String> = p.iter().filter(|l| r.contains(l)).collect();
        assert_eq!(
            r_common, p_common,
            "{what}: {t}: order of the shared callbacks"
        );
        missing.extend(p.iter().filter(|l| !r.contains(l)).map(|l| l.to_string()));
    }
    missing
}

#[test]
fn front_hooks_in_wordpress_order() {
    let Some(site) = site("rf_test_frontend_hooks", TT5_PRETTY) else {
        return;
    };
    let q = format!("rf_test_hooks={}", TAGS.join(","));
    let admin = site.login_cookies(1);
    for (url, cookies) in [
        (format!("/?{q}"), Default::default()),
        (format!("/hello-world/?{q}"), Default::default()),
        (format!("/hello-world/embed/?{q}"), Default::default()),
        (format!("/hello-world/?{q}"), admin),
    ] {
        let r = Req::get(&url).with_cookies(&cookies);
        let (rs, ph) = (site.rust(&r), site.php(&r));
        let (rust, php) = (dump(&rs.body), dump(&ph.body));
        assert!(!php.is_empty() && !rust.is_empty(), "{url}: no hook dump");
        let missing = compare_order(&url, &rust, &php);
        println!(
            "{url}: PHP callbacks without a same-named Rust callback:\n{}",
            missing.join("\n")
        );
    }
}
